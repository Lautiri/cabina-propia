// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { makeT } from "../../lib/booth/i18n";
import { emptyForm, formToInput, type EventRecord } from "../../lib/booth/events";
import { defaultTemplate, type TemplateDoc } from "../../lib/booth/template";

const api = vi.hoisted(() => ({
  getEventTemplate: vi.fn(),
  saveEventTemplate: vi.fn(),
  resetEventTemplate: vi.fn(),
  importTemplateImage: vi.fn(),
  getTemplateAsset: vi.fn(),
  getEventOverlay: vi.fn(),
  renderEventTemplatePreview: vi.fn(),
}));
vi.mock("../../lib/booth/templateApi", () => api);

import { DesignEditor } from "./DesignEditor";

const t = makeT("es");
const event: EventRecord = {
  ...formToInput({ ...emptyForm("10X15-1"), name: "Feliz 2027" }),
  id: 7,
  status: "active",
  designRemoteId: "d1",
  designOverlayPath: "x.png",
  driveFolderId: null,
  driveFolderUrl: null,
  theme: null,
  hasData: false,
  createdAt: "",
  updatedAt: "",
};

beforeEach(() => {
  api.getEventTemplate.mockReset().mockResolvedValue({ doc: defaultTemplate(), saved: false });
  api.saveEventTemplate.mockReset().mockImplementation(async (_id: number, doc: TemplateDoc) => structuredClone(doc));
  api.resetEventTemplate.mockReset().mockResolvedValue(undefined);
  api.importTemplateImage.mockReset().mockResolvedValue({ assetId: "a1", width: 1000, height: 500 });
  api.getTemplateAsset.mockReset().mockResolvedValue("data:image/png;base64,AA==");
  api.getEventOverlay.mockReset().mockResolvedValue("data:image/png;base64,BB==");
  api.renderEventTemplatePreview.mockReset().mockResolvedValue(new Blob(["x"], { type: "image/jpeg" }));
  URL.createObjectURL = vi.fn(() => "blob:preview");
  URL.revokeObjectURL = vi.fn();
});
afterEach(cleanup);

async function open() {
  const onClose = vi.fn();
  const onSaved = vi.fn();
  const view = render(<DesignEditor t={t} event={event} onClose={onClose} onSaved={onSaved} />);
  await screen.findByRole("button", { name: t("edSave") });
  return { ...view, onClose, onSaved };
}

const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const click = (name: string) => fireEvent.click(button(name));
const stageLayer = (id: string) => document.querySelector(`[data-layer="${id}"]`) as HTMLElement;
const panel = () => within(screen.getByRole("region", { name: t("edLayers") }));
const select = (label: string) => fireEvent.click(panel().getByRole("button", { name: label }));
const photoLabel = (n: number) => t("edPhotoBox", { n });

async function saved() {
  click(t("edSave"));
  await waitFor(() => expect(api.saveEventTemplate).toHaveBeenCalled());
  return api.saveEventTemplate.mock.calls.slice(-1)[0][1] as TemplateDoc;
}
const layerOf = (doc: TemplateDoc, id: string) => doc.layers.find((l) => l.id === id)!;

function drag(el: Element, dx: number, dy: number, release = true) {
  fireEvent.pointerDown(el, { pointerId: 1, button: 0, clientX: 100, clientY: 100 });
  fireEvent.pointerMove(el, { pointerId: 1, clientX: 100 + dx, clientY: 100 + dy });
  if (release) fireEvent.pointerUp(el, { pointerId: 1, clientX: 100 + dx, clientY: 100 + dy });
}

describe("DesignEditor", () => {
  it("shows loading, then the layers top to bottom with the design locked", async () => {
    render(<DesignEditor t={t} event={event} onClose={() => undefined} onSaved={() => undefined} />);
    expect(screen.getByText(t("loading"))).toBeTruthy();
    await screen.findByRole("button", { name: t("edSave") });
    const rows = panel().getAllByRole("listitem").map((li) => li.querySelector("button")!.textContent);
    expect(rows).toEqual([t("edDesignLayer"), photoLabel(3), photoLabel(2), photoLabel(1), t("edBackground")]);
    expect(stageLayer("design").style.pointerEvents).toBe("none");
    expect(stageLayer("photo-1").style.pointerEvents).not.toBe("none");
  });

  it("offers a retry when the template cannot be loaded", async () => {
    api.getEventTemplate.mockRejectedValueOnce("disk error");
    render(<DesignEditor t={t} event={event} onClose={() => undefined} onSaved={() => undefined} />);
    expect((await screen.findByRole("alert")).textContent).toContain("disk error");
    click(t("errRetry"));
    await screen.findByRole("button", { name: t("edSave") });
  });

  it("keeps working without the design overlay and lets the operator retry it", async () => {
    api.getEventOverlay.mockRejectedValueOnce("nope");
    await open();
    expect(screen.getByText(t("edOverlayError"))).toBeTruthy();
    click(t("errRetry"));
    await waitFor(() => expect(stageLayer("design").querySelector("img")).toBeTruthy());
  });

  it("says when the computer is offline", async () => {
    await open();
    fireEvent(window, new Event("offline"));
    expect(screen.getByText(t("edOffline"))).toBeTruthy();
    fireEvent(window, new Event("online"));
    expect(screen.queryByText(t("edOffline"))).toBeNull();
  });

  it("drags a layer without touching the document until the pointer is released", async () => {
    await open();
    const el = stageLayer("photo-1");
    drag(el, 20, 10, false);
    expect(el.style.transform).toContain("translate(85px, 95px)");
    expect(button(t("edUndo")).disabled).toBe(true);
    fireEvent.pointerUp(el, { pointerId: 1, clientX: 120, clientY: 110 });
    expect(button(t("edUndo")).disabled).toBe(false);
    expect(layerOf(await saved(), "photo-1")).toMatchObject({ x: 85, y: 95 });
  });

  it("ignores a second finger while a layer is being dragged", async () => {
    await open();
    drag(stageLayer("photo-1"), 20, 0, false);
    fireEvent.pointerDown(stageLayer("photo-2"), { pointerId: 2, button: 0, clientX: 0, clientY: 0 });
    expect(screen.getByRole("heading", { name: photoLabel(1) })).toBeTruthy();
  });

  it("treats a tap as a selection only", async () => {
    await open();
    drag(stageLayer("photo-2"), 1, 0);
    expect(button(t("edUndo")).disabled).toBe(true);
    expect(screen.getByRole("heading", { name: photoLabel(2) })).toBeTruthy();
  });

  it("resizes from a corner handle", async () => {
    await open();
    select(photoLabel(1));
    drag(screen.getByTestId("handle-se"), 10, 10);
    expect(layerOf(await saved(), "photo-1")).toMatchObject({ x: 45, y: 75, w: 561, h: 426 });
  });

  it("adds, edits and removes a text", async () => {
    await open();
    click(t("edAddText"));
    fireEvent.change(screen.getByLabelText(t("edTextValue")), { target: { value: "Ana y Leo" } });
    click("Jakarta");
    click(t("edColorSwatch", { color: "#ffb800" }));
    const text = (await saved()).layers.slice(-1)[0]!;
    expect(text).toMatchObject({ type: "text", text: "Ana y Leo", font: "jakarta", color: "#ffb800" });
    click(t("edDelete"));
    expect(panel().queryByRole("button", { name: "Ana y Leo" })).toBeNull();
  });

  it("nudges with the arrows, deletes and undoes from the keyboard", async () => {
    await open();
    select(photoLabel(1));
    fireEvent.keyDown(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "ArrowRight", repeat: true });
    fireEvent.keyUp(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "ArrowDown", shiftKey: true });
    expect(layerOf(await saved(), "photo-1")).toMatchObject({ x: 47, y: 85 });
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(stageLayer("photo-1").style.transform).toContain("translate(47px, 75px)");
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(stageLayer("photo-1").style.transform).toContain("translate(45px, 75px)");
    fireEvent.keyDown(window, { key: "Z", metaKey: true, shiftKey: true });
    expect(stageLayer("photo-1").style.transform).toContain("translate(47px, 75px)");
    fireEvent.keyDown(window, { key: "Delete" });
    expect(stageLayer("photo-1")).toBeNull();
  });

  it("does not move or delete a locked layer, and leaves typing alone", async () => {
    await open();
    select(t("edDesignLayer"));
    fireEvent.keyDown(window, { key: "Delete" });
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(button(t("edUndo")).disabled).toBe(true);
    expect(button(t("edDelete")).disabled).toBe(true);
    click(t("edAddText"));
    fireEvent.keyDown(screen.getByLabelText(t("edTextValue")), { key: "Backspace" });
    expect(panel().getAllByRole("listitem")).toHaveLength(6);
  });

  it("hides, locks and reorders from the panels", async () => {
    await open();
    click(t("edHide", { name: photoLabel(3) }));
    click(t("edLock", { name: photoLabel(2) }));
    select(photoLabel(3));
    click(t("edBackward"));
    const doc = await saved();
    expect(layerOf(doc, "photo-3").visible).toBe(false);
    expect(layerOf(doc, "photo-2").locked).toBe(true);
    expect(doc.layers.map((l) => l.id).slice(1, 4)).toEqual(["photo-1", "photo-3", "photo-2"]);
  });

  it("centers, resizes, rotates and fades from the properties panel", async () => {
    await open();
    select(photoLabel(1));
    click(t("edAlignCenter"));
    fireEvent.change(screen.getByRole("slider", { name: t("edRotation") }), { target: { value: "15" } });
    fireEvent.change(screen.getByRole("slider", { name: t("edOpacity") }), { target: { value: "50" } });
    expect(layerOf(await saved(), "photo-1")).toMatchObject({ x: 29.5, y: 697, rotation: 15, opacity: 0.5 });
  });

  it("sets the background color", async () => {
    await open();
    click(t("edBackgroundSwatch", { color: "#16241c" }));
    expect(layerOf(await saved(), "background")).toMatchObject({ color: "#16241c" });
  });

  it("imports a picked image scaled to fit", async () => {
    await open();
    const file = new File([new Uint8Array([1, 2, 3])], "logo.png", { type: "image/png" });
    fireEvent.change(screen.getByLabelText(t("edImageFile")), { target: { files: [file] } });
    await screen.findAllByText("logo.png");
    expect(api.importTemplateImage).toHaveBeenCalledWith(7, "logo.png", new Uint8Array([1, 2, 3]));
    expect((await saved()).layers.slice(-1)[0]).toMatchObject({ type: "image", assetId: "a1", w: 320, h: 160 });
  });

  it("imports a dropped image where it was dropped, and rejects other files", async () => {
    await open();
    const stage = screen.getByTestId("stage");
    fireEvent.drop(stage, { dataTransfer: { files: [new File(["x"], "a.txt", { type: "text/plain" })] } });
    expect((await screen.findByRole("alert")).textContent).toContain(t("edErrImageType"));
    expect(api.importTemplateImage).not.toHaveBeenCalled();
    fireEvent.drop(stage, { dataTransfer: { files: [new File(["x"], "a.jpg", { type: "image/jpeg" })] } });
    await screen.findAllByText("a.jpg");
  });

  it("blocks saving an invalid design with a clear message", async () => {
    await open();
    for (const n of [1, 2, 3]) click(t("edHide", { name: photoLabel(n) }));
    click(t("edSave"));
    expect((await screen.findByRole("alert")).textContent).toContain(t("edErrNoPhoto"));
    expect(api.saveEventTemplate).not.toHaveBeenCalled();
  });

  it("saves, reports it, and shows backend errors", async () => {
    const { onSaved } = await open();
    api.saveEventTemplate.mockRejectedValueOnce("database locked");
    click(t("edAddText"));
    click(t("edSave"));
    expect((await screen.findByRole("alert")).textContent).toContain("database locked");
    click(t("edSave"));
    await screen.findByText(t("edSaved"));
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("keeps the edits when the parent re-renders with a new translator", async () => {
    const view = await open();
    click(t("edAddText"));
    view.rerender(<DesignEditor t={makeT("es")} event={{ ...event }} onClose={view.onClose} onSaved={view.onSaved} />);
    await screen.findByRole("button", { name: t("edSave") });
    expect(panel().getAllByRole("listitem")).toHaveLength(6);
    expect(api.getEventTemplate).toHaveBeenCalledTimes(1);
  });

  it("closes right away when clean", async () => {
    const { onClose } = await open();
    click(t("edBack"));
    expect(onClose).toHaveBeenCalled();
  });

  it("asks inside the UI before leaving with unsaved changes", async () => {
    const { onClose } = await open();
    click(t("edAddText"));
    click(t("edBack"));
    expect(screen.getByRole("dialog").textContent).toContain(t("edUnsavedTitle"));
    click(t("edKeepEditing"));
    expect(screen.queryByRole("dialog")).toBeNull();
    click(t("edBack"));
    click(t("edSaveAndLeave"));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(api.saveEventTemplate).toHaveBeenCalled();
  });

  it("returns to the original after a confirmation", async () => {
    const { onSaved } = await open();
    click(t("edAddText"));
    click(t("edReset"));
    expect(api.resetEventTemplate).not.toHaveBeenCalled();
    click(t("edResetConfirm"));
    await waitFor(() => expect(api.resetEventTemplate).toHaveBeenCalledWith(7));
    await waitFor(() => expect(panel().getAllByRole("listitem")).toHaveLength(5));
    expect(button(t("edUndo")).disabled).toBe(true);
    // The booth re-reads the photo count after a reset too.
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("shows the printed preview and releases it on close", async () => {
    await open();
    click(t("edPreview"));
    const img = await screen.findByRole("img", { name: t("edPreviewTitle") });
    expect(img.getAttribute("src")).toBe("blob:preview");
    click(t("edClose"));
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:preview");
  });
});
