/**
 * Guest "take your photo home" QR as a pure reducer. The Rust worker pushes the share link as soon as the
 * upload finishes; until then the guest sees a waiting message, and an offline/timeout fallback after that.
 */

/** How long the guest waits for the QR before the "ask the operator" message appears. */
export const QR_TIMEOUT_MS = 12_000;

export type QrState =
  /** No upload for this guest (feature not set up): show nothing. */
  | { status: "off" }
  | { status: "pending"; compositionId: number; since: number }
  | { status: "ready"; compositionId: number; shareUrl: string; qrSvg: string; coversSession?: boolean }
  /** Timed out, failed or offline: the photo uploads later; the operator can hand over the link. */
  | { status: "offline"; compositionId: number };

export const initialQr: QrState = { status: "off" };

/** What holds the final screen: any code still pending or on screen, photos or video. */
export function combinedShare(qr: QrState, videoQr: QrState): QrState["status"] {
  const holds = (s: QrState) => s.status === "pending" || s.status === "ready";
  return !holds(qr) && holds(videoQr) ? videoQr.status : qr.status;
}

export type UploadStatusState = "queued" | "uploading" | "completing" | "done" | "failed" | "cancelled";

/** Answer of `get_share_status`; `null` means no upload exists for the composition. */
export interface ShareStatusDto {
  state: UploadStatusState;
  shareUrl: string | null;
  qrSvg: string | null;
  /** True when the platform links every file of the session: `qrSvg` then covers photos and video. */
  coversSession?: boolean;
}

export type QrEvent =
  | { type: "thanksEntered"; compositionId: number; now: number }
  | { type: "status"; compositionId: number; now: number; status: ShareStatusDto | null }
  | { type: "share"; compositionId: number; shareUrl: string; qrSvg: string; coversSession?: boolean }
  | { type: "connectivity"; online: boolean }
  | { type: "tick"; now: number }
  | { type: "reset" };

const covers = (coversSession: boolean | undefined) => (coversSession ? { coversSession: true } : {});

export function reduceQr(s: QrState, e: QrEvent): QrState {
  switch (e.type) {
    case "reset":
      return initialQr;

    case "thanksEntered":
      return { status: "pending", compositionId: e.compositionId, since: e.now };

    case "share":
      if (s.status === "off" || s.status === "ready" || s.compositionId !== e.compositionId) return s;
      return { status: "ready", compositionId: e.compositionId, shareUrl: e.shareUrl, qrSvg: e.qrSvg, ...covers(e.coversSession) };

    case "status": {
      if (s.status === "off" || s.status === "ready" || s.compositionId !== e.compositionId) return s;
      const st = e.status;
      if (st === null) return initialQr;
      if (st.state === "done" && st.shareUrl && st.qrSvg) {
        return { status: "ready", compositionId: e.compositionId, shareUrl: st.shareUrl, qrSvg: st.qrSvg, ...covers(st.coversSession) };
      }
      if (st.state === "failed" || st.state === "cancelled") return { status: "offline", compositionId: e.compositionId };
      return s;
    }

    case "connectivity":
      return !e.online && s.status === "pending" ? { status: "offline", compositionId: s.compositionId } : s;

    case "tick":
      return s.status === "pending" && e.now - s.since >= QR_TIMEOUT_MS ? { status: "offline", compositionId: s.compositionId } : s;
  }
}
