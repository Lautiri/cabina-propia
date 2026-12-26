import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import { defaultTemplate } from "./template";
import * as api from "./templateApi";

describe("template commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue(null));

  const doc = defaultTemplate();
  const bytes = new Uint8Array([1, 2]);

  it.each([
    ["get_event_template", () => api.getEventTemplate(3), { eventId: 3 }],
    ["save_event_template", () => api.saveEventTemplate(3, doc), { eventId: 3, doc }],
    ["reset_event_template", () => api.resetEventTemplate(3), { eventId: 3 }],
    ["get_template_asset", () => api.getTemplateAsset("ab"), { assetId: "ab" }],
    ["get_event_overlay", () => api.getEventOverlay(3), { eventId: 3 }],
    ["effective_photo_count", () => api.effectivePhotoCount(null, "10X15-1"), { eventId: null, layoutId: "10X15-1" }],
  ])("%s passes its arguments", async (command, call, args) => {
    await call();
    expect(invoke).toHaveBeenCalledWith(command, args);
  });

  it("sends the image as a raw body with the metadata in headers", async () => {
    await api.importTemplateImage(3, "Foto de Ñandú 100%.png", bytes);
    expect(invoke).toHaveBeenCalledWith("import_template_image", bytes, {
      headers: { "x-event-id": "3", "x-file-name": "Foto%20de%20%C3%91and%C3%BA%20100%25.png" },
    });
  });

  it.each([
    ["a number array", [255, 216]],
    ["an ArrayBuffer", new Uint8Array([255, 216]).buffer],
  ])("turns %s preview into a JPEG blob", async (_name, payload) => {
    invoke.mockResolvedValue(payload);
    const blob = await api.renderEventTemplatePreview(3, doc);
    expect([blob.type, blob.size]).toEqual(["image/jpeg", 2]);
    expect(invoke).toHaveBeenCalledWith("render_event_template_preview", { eventId: 3, doc });
  });
});
