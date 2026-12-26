import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, FakeChannel } = vi.hoisted(() => {
  class FakeChannel {
    onmessage: ((data: ArrayBuffer) => void) | undefined;
  }
  return { invoke: vi.fn(), FakeChannel };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: FakeChannel }));

import {
  captureBurst,
  capturePhoto,
  getSetting,
  listCameras,
  setSetting,
  startPreview,
} from "./camera";

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(undefined);
});

describe("camera api", () => {
  it("lists cameras", async () => {
    invoke.mockResolvedValueOnce([{ id: "0", name: "C920" }]);
    expect(await listCameras()).toEqual([{ id: "0", name: "C920" }]);
    expect(invoke).toHaveBeenCalledWith("list_cameras");
  });

  it("captures a photo for a device", async () => {
    invoke.mockResolvedValueOnce({ id: 1, path: "a.jpg" });
    await capturePhoto({ deviceId: "0", eventId: 3 });
    expect(invoke).toHaveBeenCalledWith("capture_still", { deviceId: "0", eventId: 3 });
  });

  it("binds a guest photo to its session", async () => {
    invoke.mockResolvedValueOnce({ id: 1, path: "a.jpg" });
    await capturePhoto({ deviceId: "0", sessionId: 7 });
    expect(invoke).toHaveBeenCalledWith("capture_still", { deviceId: "0", sessionId: 7 });
  });

  it("captures a burst", async () => {
    await captureBurst({ count: 4, intervalMs: 800, deviceId: "0" });
    expect(invoke).toHaveBeenCalledWith("capture_burst", {
      count: 4,
      intervalMs: 800,
      deviceId: "0",
      eventId: undefined,
    });
  });

  it("reads and writes settings", async () => {
    invoke.mockResolvedValueOnce(true);
    expect(await getSetting<boolean>("preview.mirror")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("get_setting", { key: "preview.mirror" });
    await setSetting("preview.mirror", false);
    expect(invoke).toHaveBeenCalledWith("set_setting", { key: "preview.mirror", value: false });
  });
});

describe("startPreview", () => {
  it("passes options and a frame channel to the backend", async () => {
    await startPreview({ deviceId: "0", mirror: true }, async () => {});
    const [cmd, args] = invoke.mock.calls[0];
    expect(cmd).toBe("start_preview");
    expect(args.deviceId).toBe("0");
    expect(args.mirror).toBe(true);
    expect(args.onFrame).toBeInstanceOf(FakeChannel);
  });

  it("acks a frame only after the UI rendered it", async () => {
    const order: string[] = [];
    let release!: () => void;
    const rendered = new Promise<void>((r) => (release = r));
    await startPreview({ deviceId: "0" }, async (bytes) => {
      order.push(`render:${bytes.byteLength}`);
      await rendered;
      order.push("rendered");
    });
    const channel = invoke.mock.calls[0][1].onFrame as InstanceType<typeof FakeChannel>;
    invoke.mockClear();
    channel.onmessage!(new ArrayBuffer(8));
    await Promise.resolve();
    expect(invoke).not.toHaveBeenCalledWith("preview_ack");
    release();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("preview_ack"));
    expect(order).toEqual(["render:8", "rendered"]);
  });

  it("acks even when rendering fails so the stream does not stall", async () => {
    await startPreview({ deviceId: "0" }, async () => {
      throw new Error("decode failed");
    });
    const channel = invoke.mock.calls[0][1].onFrame as InstanceType<typeof FakeChannel>;
    invoke.mockClear();
    channel.onmessage!(new ArrayBuffer(1));
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("preview_ack"));
  });

  it("returns a stop function that stops its own preview and ignores late frames", async () => {
    const onFrame = vi.fn(async () => {});
    invoke.mockResolvedValueOnce(7);
    const stop = await startPreview({ deviceId: "0" }, onFrame);
    const channel = invoke.mock.calls[0][1].onFrame as InstanceType<typeof FakeChannel>;
    await stop();
    expect(invoke).toHaveBeenCalledWith("stop_preview", { previewId: 7 });
    channel.onmessage!(new ArrayBuffer(1));
    expect(onFrame).not.toHaveBeenCalled();
  });
});

describe("recent captures", () => {
  it("asks for the latest captures", async () => {
    invoke.mockResolvedValueOnce([{ id: 2 }]);
    const { listRecentCaptures } = await import("./camera");
    expect(await listRecentCaptures(3)).toEqual([{ id: 2 }]);
    expect(invoke).toHaveBeenCalledWith("list_recent_captures", { limit: 3 });
  });
});
