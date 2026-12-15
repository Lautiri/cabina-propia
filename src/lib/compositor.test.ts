import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { composeStrip, listLayouts, previewUrl } from "./compositor";

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(undefined);
});

describe("compositor api", () => {
  it("lists layouts", async () => {
    invoke.mockResolvedValueOnce([{ id: "10X15-1" }]);
    expect(await listLayouts()).toEqual([{ id: "10X15-1" }]);
    expect(invoke).toHaveBeenCalledWith("list_layouts");
  });

  it("sends the compose request wrapped under `request`", async () => {
    const request = { layoutId: "10X15-1", captureIds: [1, 2, 3], texts: [{ slot: "phone", text: "1" }] };
    await composeStrip(request);
    expect(invoke).toHaveBeenCalledWith("compose_strip", { request });
  });

  it("builds a JPEG object URL from preview bytes", async () => {
    const create = vi.fn().mockReturnValue("blob:x");
    vi.stubGlobal("URL", { createObjectURL: create });
    expect(previewUrl({ preview: [0xff, 0xd8] })).toBe("blob:x");
    const blob = create.mock.calls[0][0] as Blob;
    expect(blob.type).toBe("image/jpeg");
    expect(blob.size).toBe(2);
    vi.unstubAllGlobals();
  });
});
