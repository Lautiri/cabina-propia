import { Channel, invoke } from "@tauri-apps/api/core";

export interface CameraDevice {
  id: string;
  name: string;
}

export interface CaptureRecord {
  id: number;
  event_id: number | null;
  path: string;
  width: number;
  height: number;
  kind: "still" | "burst";
}

export const listCameras = () => invoke<CameraDevice[]>("list_cameras");

/** `sessionId` binds a guest photo to the session that asked for it. */
export const capturePhoto = (opts: { deviceId?: string; eventId?: number; sessionId?: number | null } = {}) =>
  invoke<CaptureRecord>("capture_still", { deviceId: opts.deviceId, eventId: opts.eventId, sessionId: opts.sessionId ?? undefined });

export const captureBurst = (opts: {
  count: number;
  intervalMs: number;
  deviceId?: string;
  eventId?: number;
}) =>
  invoke<CaptureRecord[]>("capture_burst", {
    count: opts.count,
    intervalMs: opts.intervalMs,
    deviceId: opts.deviceId,
    eventId: opts.eventId,
  });

export const getSetting = <T>(key: string) => invoke<T | null>("get_setting", { key });

export const setSetting = (key: string, value: unknown) =>
  invoke<void>("set_setting", { key, value });

export interface PreviewOptions {
  deviceId: string;
  width?: number;
  height?: number;
  fps?: number;
  /** Omit to use the persisted `preview.mirror` setting. */
  mirror?: boolean;
}

/**
 * Starts the native preview. Frames arrive as raw JPEG bytes over a Tauri
 * channel; each one is acked after `onFrame` settles so the backend can drop
 * frames when the UI is slow. Resolves to a function that stops this preview
 * and never one that replaced it.
 */
export async function startPreview(
  options: PreviewOptions,
  onFrame: (jpeg: ArrayBuffer) => Promise<void> | void,
): Promise<() => Promise<void>> {
  let active = true;
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (bytes) => {
    if (!active) return;
    void (async () => {
      try {
        await onFrame(bytes);
      } catch {
        // A bad frame must not stall the stream: fall through to the ack.
      }
      if (active) await invoke("preview_ack");
    })();
  };
  const previewId = await invoke<number>("start_preview", { ...options, onFrame: channel });
  return async () => {
    active = false;
    await invoke("stop_preview", { previewId });
  };
}

/** Most recent captures first. */
export const listRecentCaptures = (limit: number) => invoke<CaptureRecord[]>("list_recent_captures", { limit });
