import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { defaultTemplate } from "../booth/template";
import { getOverlay, getTemplate, getTemplateAsset, importImage, renderPreview, resetTemplate, saveTemplate } from "./api";

beforeEach(() => invoke.mockReset());

describe("editor api", () => {
  it("calls the template commands with camelCase args", async () => {
    const doc = defaultTemplate();
    invoke.mockResolvedValue({ doc, saved: true });
    await getTemplate(7);
    expect(invoke).toHaveBeenLastCalledWith("get_event_template", { eventId: 7 });
    await saveTemplate(7, doc);
    expect(invoke).toHaveBeenLastCalledWith("save_event_template", { eventId: 7, doc });
    await resetTemplate(7);
    expect(invoke).toHaveBeenLastCalledWith("reset_event_template", { eventId: 7 });
    await getTemplateAsset("a1");
    expect(invoke).toHaveBeenLastCalledWith("get_template_asset", { assetId: "a1" });
    await getOverlay(7);
    expect(invoke).toHaveBeenLastCalledWith("get_event_overlay", { eventId: 7 });
    const bytes = new Uint8Array([1, 2]);
    await importImage(7, "logo.png", bytes);
    expect(invoke).toHaveBeenLastCalledWith("import_template_image", { eventId: 7, name: "logo.png", bytes });
  });

  it.each([
    ["a number array", [255, 216]],
    ["an ArrayBuffer", new Uint8Array([255, 216]).buffer],
  ])("turns %s preview into a JPEG blob", async (_name, payload) => {
    invoke.mockResolvedValueOnce(payload);
    const blob = await renderPreview(7, defaultTemplate());
    expect(invoke).toHaveBeenCalledWith("render_event_template_preview", { eventId: 7, doc: defaultTemplate() });
    expect([blob.type, blob.size]).toEqual(["image/jpeg", 2]);
  });
});
