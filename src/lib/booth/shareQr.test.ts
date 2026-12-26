import { describe, expect, it } from "vitest";
import { combinedShare, initialQr, QR_TIMEOUT_MS, reduceQr, type QrState } from "./shareQr";

const T0 = 1_000;
const ready = { compositionId: 7, shareUrl: "https://s.test/x", qrSvg: "<svg/>" };

function run(events: Parameters<typeof reduceQr>[1][], from: QrState = initialQr): QrState {
  return events.reduce(reduceQr, from);
}

describe("thanks-screen QR state", () => {
  it("starts off, so guests of booths without uploads see nothing extra", () => {
    expect(initialQr).toEqual({ status: "off" });
  });

  it("entering thanks starts waiting for the link", () => {
    expect(run([{ type: "thanksEntered", compositionId: 7, now: T0 }])).toEqual({ status: "pending", compositionId: 7, since: T0 });
  });

  it("shows the QR as soon as the push arrives", () => {
    const s = run([{ type: "thanksEntered", compositionId: 7, now: T0 }, { type: "share", ...ready }]);
    expect(s).toEqual({ status: "ready", ...ready });
  });

  it("an already finished upload (query result) goes straight to ready", () => {
    const s = run([
      { type: "thanksEntered", compositionId: 7, now: T0 },
      { type: "status", compositionId: 7, now: T0, status: { state: "done", shareUrl: ready.shareUrl, qrSvg: ready.qrSvg } },
    ]);
    expect(s.status).toBe("ready");
  });

  it("no upload for this composition means no QR block at all", () => {
    const s = run([{ type: "thanksEntered", compositionId: 7, now: T0 }, { type: "status", compositionId: 7, now: T0, status: null }]);
    expect(s).toEqual({ status: "off" });
  });

  it("a queued/uploading status keeps waiting without restarting the clock", () => {
    const s = run([
      { type: "thanksEntered", compositionId: 7, now: T0 },
      { type: "status", compositionId: 7, now: T0 + 500, status: { state: "uploading", shareUrl: null, qrSvg: null } },
    ]);
    expect(s).toEqual({ status: "pending", compositionId: 7, since: T0 });
  });

  it("a failed upload falls back to the operator message immediately", () => {
    const s = run([
      { type: "thanksEntered", compositionId: 7, now: T0 },
      { type: "status", compositionId: 7, now: T0, status: { state: "failed", shareUrl: null, qrSvg: null } },
    ]);
    expect(s).toEqual({ status: "offline", compositionId: 7 });
  });

  it("times out to the offline message, but the QR still wins if the link arrives later", () => {
    let s = run([{ type: "thanksEntered", compositionId: 7, now: T0 }, { type: "tick", now: T0 + QR_TIMEOUT_MS - 1 }]);
    expect(s.status).toBe("pending");
    s = reduceQr(s, { type: "tick", now: T0 + QR_TIMEOUT_MS });
    expect(s).toEqual({ status: "offline", compositionId: 7 });
    s = reduceQr(s, { type: "share", ...ready });
    expect(s.status).toBe("ready");
  });

  it("losing connectivity while waiting shows the fallback right away", () => {
    const s = run([{ type: "thanksEntered", compositionId: 7, now: T0 }, { type: "connectivity", online: false }]);
    expect(s).toEqual({ status: "offline", compositionId: 7 });
  });

  it("coming back online does not hide the fallback until the link exists", () => {
    const s = run([{ type: "thanksEntered", compositionId: 7, now: T0 }, { type: "connectivity", online: false }, { type: "connectivity", online: true }]);
    expect(s.status).toBe("offline");
  });

  it("ignores links and statuses of another guest's composition", () => {
    const base = run([{ type: "thanksEntered", compositionId: 7, now: T0 }]);
    expect(reduceQr(base, { type: "share", ...ready, compositionId: 6 })).toEqual(base);
    expect(reduceQr(base, { type: "status", compositionId: 6, now: T0, status: null })).toEqual(base);
  });

  it("ignores pushes while no guest is on the thanks screen", () => {
    expect(reduceQr(initialQr, { type: "share", ...ready })).toEqual(initialQr);
    expect(reduceQr(initialQr, { type: "tick", now: T0 })).toEqual(initialQr);
  });

  it("a ready QR is stable until reset", () => {
    const s = run([{ type: "thanksEntered", compositionId: 7, now: T0 }, { type: "share", ...ready }, { type: "tick", now: T0 + 10 * QR_TIMEOUT_MS }, { type: "connectivity", online: false }]);
    expect(s.status).toBe("ready");
    expect(reduceQr(s, { type: "reset" })).toEqual(initialQr);
  });

  it("a new guest starts clean", () => {
    const s = run([{ type: "thanksEntered", compositionId: 7, now: T0 }, { type: "share", ...ready }, { type: "reset" }, { type: "thanksEntered", compositionId: 8, now: T0 + 50 }]);
    expect(s).toEqual({ status: "pending", compositionId: 8, since: T0 + 50 });
  });
});

describe("session share link", () => {
  const entered = reduceQr(initialQr, { type: "thanksEntered", compositionId: 1, now: 0 });
  const share = { type: "share", compositionId: 1, shareUrl: "u", qrSvg: "<svg/>" } as const;

  it("flags a code that covers the whole session, from a push or a read", () => {
    expect(reduceQr(entered, { ...share, coversSession: true })).toMatchObject({ status: "ready", coversSession: true });
    const status = { state: "done", shareUrl: "u", qrSvg: "<svg/>", coversSession: true } as const;
    expect(reduceQr(entered, { type: "status", compositionId: 1, now: 1, status })).toMatchObject({ coversSession: true });
  });

  it("is a photos-only code otherwise", () => {
    expect(reduceQr(entered, { ...share, coversSession: false })).not.toHaveProperty("coversSession");
  });
});

describe("combinedShare", () => {
  const pending: QrState = { status: "pending", compositionId: 1, since: T0 };
  const offline: QrState = { status: "offline", compositionId: 1 };

  it("holds the screen for the video code when the photo code holds nothing", () => {
    expect(combinedShare(initialQr, pending)).toBe("pending");
    expect(combinedShare(offline, pending)).toBe("pending");
  });

  it("otherwise follows the photo code", () => {
    expect(combinedShare(pending, offline)).toBe("pending");
    expect(combinedShare(offline, initialQr)).toBe("offline");
  });
});
