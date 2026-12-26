import { describe, expect, it } from "vitest";
import { buildMachineConfig, initialState, reduce, showDurationMs, type BoothEvent, type BoothState, type Effect } from "./machine";
import { deriveSessionEvents } from "./sessions";

const base = { countdownSeconds: 1, shotsPerSession: 2, delayBetweenShotsMs: 0, maxRetakes: 1, inactivityTimeoutSeconds: 10, copies: 1 };
const config = buildMachineConfig({ ...base, printShowSeconds: 45, sessionVideo: true }, 2);

type Ev = BoothEvent extends infer E ? (E extends BoothEvent ? Omit<E, "now"> & { now?: number } : never) : never;

function run(state: BoothState, ...events: Ev[]): [BoothState, Effect[]] {
  let s = state;
  const all: Effect[] = [];
  for (const e of events) {
    const [next, fx] = reduce(s, { now: 0, ...e } as BoothEvent);
    s = next;
    all.push(...fx);
  }
  return [s, all];
}
const types = (fx: Effect[]) => fx.map((f) => f.type);

const shooting = () => run(initialState(config), { type: "start" });
const reviewing = () =>
  run(
    shooting()[0],
    { type: "countdownTick" },
    { type: "captureDone", session: 1, captureId: 1 },
    { type: "countdownTick" },
    { type: "captureDone", session: 1, captureId: 2 },
  );
const printing = () => run(reviewing()[0], { type: "accept" }, { type: "composeDone", session: 1, compositionId: 7, now: 1000 });

describe("print show", () => {
  it("starts as soon as the strip is composed, printing behind it", () => {
    const [s, fx] = printing();
    expect(s.phase).toBe("printing");
    expect(s.phaseSince).toBe(1000);
    expect(fx).toContainEqual({ type: "print", compositionId: 7, copies: 1, session: 1 });
  });

  it("defaults to 45 seconds", () => {
    expect(buildMachineConfig(base, 2).printShowMs).toBe(45_000);
  });

  it("keeps the show and its clock when the print result arrives, keeping warnings", () => {
    const [s] = run(printing()[0], { type: "printResult", session: 1, ok: false, reason: "paperOut", now: 9000 });
    expect(s).toMatchObject({ phase: "printing", printWarning: "paperOut", phaseSince: 1000 });
  });

  it("is not cut by the inactivity timeout and returns to waiting after the configured time", () => {
    const [still] = run(printing()[0], { type: "tick", now: 45_999 });
    expect(still.phase).toBe("printing");
    const [idle] = run(still, { type: "tick", now: 46_000 });
    expect(idle.phase).toBe("idle");
  });

  it("can be left early with the done button, and only from the show", () => {
    expect(run(printing()[0], { type: "done" })[0].phase).toBe("idle");
    expect(run(reviewing()[0], { type: "done" })[0].phase).toBe("reviewing");
  });

  it("tracks the share state while on screen", () => {
    expect(run(printing()[0], { type: "shareState", share: "pending" })[0].share).toBe("pending");
  });

  it("completes the session once when the show starts and never marks it abandoned", () => {
    const [composing] = run(reviewing()[0], { type: "accept" });
    const [show] = run(composing, { type: "composeDone", session: 1, compositionId: 7 });
    expect(deriveSessionEvents(composing, show)).toMatchObject([{ type: "finish", payload: { outcome: "completed", printedCopies: 1 } }]);
    expect(deriveSessionEvents(show, run(show, { type: "done" })[0])).toEqual([]);
    expect(deriveSessionEvents(show, run(show, { type: "reset" })[0])).toEqual([]);
  });
});

describe("show when nothing prints", () => {
  const refused = (reason: "limit" | "noPrinter") => run(printing()[0], { type: "printResult", session: 1, ok: false, reason, now: 2000 })[0];

  it("lasts the farewell, or the QR farewell while a code is pending or ready", () => {
    for (const reason of ["limit", "noPrinter"] as const) {
      const s = refused(reason);
      expect(run(s, { type: "tick", now: 1000 + config.thanksMs - 1 })[0].phase).toBe("printing");
      expect(run(s, { type: "tick", now: 1000 + config.thanksMs })[0].phase).toBe("idle");
      const [held] = run(s, { type: "shareState", share: "pending" });
      expect(run(held, { type: "tick", now: 1000 + config.thanksQrMs - 1 })[0].phase).toBe("printing");
      expect(run(held, { type: "tick", now: 1000 + config.thanksQrMs })[0].phase).toBe("idle");
    }
  });

  it("sends no print job for zero copies", () => {
    const none = buildMachineConfig({ ...base, copies: 0, sessionVideo: true }, 2);
    const composing = { ...run(reviewing()[0], { type: "accept" })[0], config: none };
    const [s, fx] = run(composing, { type: "composeDone", session: 1, compositionId: 7 });
    expect(types(fx)).toEqual(["acceptSessionVideo"]);
    expect(showDurationMs(s)).toBe(none.thanksMs);
  });
});

describe("session video", () => {
  it("starts with the first countdown and finishes after the last shot", () => {
    expect(types(shooting()[1])).toEqual(["startSessionVideo", "startCountdown"]);
    const fx = reviewing()[1];
    expect(types(fx).filter((t) => t === "startSessionVideo")).toEqual([]);
    expect(types(fx).filter((t) => t === "finishSessionVideo")).toHaveLength(1);
    expect(types(fx).indexOf("finishSessionVideo")).toBeGreaterThan(types(fx).lastIndexOf("capture"));
  });

  it("does nothing when disabled or for clip experiences", () => {
    for (const patch of [{ sessionVideo: false }, { sessionVideo: true, experience: "video" as const }]) {
      const c = buildMachineConfig({ ...base, ...patch }, 2);
      expect(types(run(initialState(c), { type: "start" })[1])).toEqual(["startCountdown"]);
    }
  });

  it("is cancelled when the guest leaves before the strip exists", () => {
    for (const s of [shooting()[0], reviewing()[0]]) {
      expect(types(run(s, { type: "reset" })[1])).toContain("cancelSessionVideo");
    }
  });

  it("is kept when the show ends or is reset", () => {
    for (const e of [{ type: "reset" }, { type: "done" }] as const) {
      expect(types(run(printing()[0], e)[1])).not.toContain("cancelSessionVideo");
    }
  });

  it("is cancelled on a camera error and restarted on retry", () => {
    const [err, fx] = run(shooting()[0], { type: "cameraStatus", ok: false });
    expect(types(fx)).toContain("cancelSessionVideo");
    expect(types(run(err, { type: "retry" })[1])).toContain("startSessionVideo");
  });

  it("survives a compose error that is retried", () => {
    const [composing] = run(reviewing()[0], { type: "accept" });
    const [, fx] = run(composing, { type: "composeFailed", session: 1 }, { type: "retry" });
    expect(types(fx)).not.toContain("cancelSessionVideo");
    expect(types(fx)).not.toContain("startSessionVideo");
  });

  it("starts again on a retake and forgets the previous video", () => {
    const [ready] = run(reviewing()[0], { type: "videoReady", session: 1, clip: CLIP });
    const [again, fx] = run(ready, { type: "retake" });
    expect(again.sessionClip).toBeNull();
    expect(types(fx)).toContain("startSessionVideo");
  });

  it("records the chip state and the finished clip of the current session only", () => {
    const [on] = run(shooting()[0], { type: "videoRecording", session: 1, on: true });
    expect(on.videoRecording).toBe(true);
    expect(run(on, { type: "videoRecording", session: 9, on: false })[0]).toBe(on);
    expect(run(printing()[0], { type: "videoReady", session: 1, clip: CLIP })[0].sessionClip).toEqual(CLIP);
    expect(run(printing()[0], { type: "videoReady", session: 0, clip: CLIP })[0].sessionClip).toBeNull();
    expect(reviewing()[0].videoRecording).toBe(false);
  });
});

const CLIP = { jobId: 3, mediaId: 4, kind: "video" as const, width: 1280, height: 720, uploadId: 5 };
