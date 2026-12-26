// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { parseEffectiveSettings } from "../../lib/booth/events";
import { makeT } from "../../lib/booth/i18n";
import type { GalleryItem } from "../../lib/manual/gallery";

const api = vi.hoisted(() => ({
  manualShoot: vi.fn(),
  recompose: vi.fn(),
  listGallery: vi.fn(async () => ({ items: [], next: null })),
  listAlternatives: vi.fn(async () => [{ id: 9, path: "9.jpg", createdAt: "" }]),
  listVersions: vi.fn(async () => []),
  listAudit: vi.fn(async () => []),
}));
const count = vi.hoisted(() => vi.fn());
vi.mock("../../lib/manual/api", () => ({ ...api, UNDO_WINDOW_MS: 1000 }));
vi.mock("../../lib/booth/templateApi", () => ({ effectivePhotoCount: count }));
vi.mock("../../lib/compositor", () => ({
  listLayouts: async () => [
    { id: "three", name: "Three", photo_count: 3, width: 1, height: 1 },
    { id: "four", name: "Four", photo_count: 4, width: 1, height: 1 },
  ],
}));
vi.mock("../LivePreview", () => ({ default: () => null }));
vi.mock("./AuditPanel", () => ({ default: () => null }));
vi.mock("./Thumb", () => ({ default: () => null }));

import ManualConsole from "./ManualConsole";
import RecomposePanel from "./RecomposePanel";

const t = makeT("es");
const layouts = [
  { id: "three", name: "Three", photo_count: 3, width: 1, height: 1 },
  { id: "four", name: "Four", photo_count: 4, width: 1, height: 1 },
];
const item = { id: 1, eventId: 5, layoutId: "three" } as GalleryItem;
const slotButtons = () => screen.queryAllByRole("button", { name: /^Foto \d/ });

beforeAll(() => {
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
});
beforeEach(() => {
  api.manualShoot.mockReset().mockResolvedValue({ compositionId: 1, print: { status: "skipped" } });
  api.recompose.mockReset().mockResolvedValue({ id: 2 });
  count.mockReset();
});
afterEach(cleanup);

describe("manual console photo count", () => {
  const open = async (deviceId = "cam") => {
    const flow = parseEffectiveSettings({ eventId: 7, layoutId: "three", });
    render(<ManualConsole t={t} flow={flow} deviceId={deviceId} onClose={() => undefined} />);
    const shoot = await screen.findByRole("button", { name: `${t("manualShoot")} (Space)` });
    await screen.findByRole("option", { name: "Four" });
    fireEvent.change(screen.getByLabelText(t("manualCountdown")), { target: { value: "0" } });
    fireEvent.click(shoot);
    await waitFor(() => expect(api.manualShoot).toHaveBeenCalled());
  };

  it("shoots as many photos as the active event prints", async () => {
    count.mockResolvedValue(5);
    await open();
    expect(count).toHaveBeenCalledWith(7, "three");
    expect(api.manualShoot.mock.calls[0][0]).toMatchObject({ shots: 5 });
  });

  it("shoots the layout count when the count cannot be read", async () => {
    count.mockRejectedValue("db locked");
    await open();
    expect(api.manualShoot.mock.calls[0][0]).toMatchObject({ shots: 3 });
  });
});

describe("recompose slot list", () => {
  const open = () => render(<RecomposePanel t={t} item={item} layouts={layouts} deviceId={undefined} onClose={() => undefined} onDone={() => undefined} />);

  it("lists the photos printed by the event of the strip, per layout", async () => {
    count.mockImplementation(async (_event: number, layoutId: string) => (layoutId === "three" ? 5 : 2));
    open();
    await waitFor(() => expect(slotButtons()).toHaveLength(5));
    expect(count).toHaveBeenCalledWith(5, "three");
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "four" } });
    await waitFor(() => expect(slotButtons()).toHaveLength(2));
  });

  it("falls back to the layout count", async () => {
    count.mockRejectedValue("db locked");
    open();
    await waitFor(() => expect(count).toHaveBeenCalled());
    expect(slotButtons()).toHaveLength(3);
  });

  it("drops swaps of slots the new layout does not have", async () => {
    count.mockImplementation(async (_event: number, layoutId: string) => (layoutId === "three" ? 3 : 1));
    open();
    await waitFor(() => expect(slotButtons()).toHaveLength(3));
    fireEvent.click(slotButtons()[2]);
    fireEvent.click(await screen.findByRole("button", { name: "" }));
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "four" } });
    await waitFor(() => expect(slotButtons()).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: t("manualRecomposeApply") }));
    await waitFor(() => expect(api.recompose).toHaveBeenCalledWith(1, { layoutId: "four", swaps: [], grading: undefined }));
  });
});
