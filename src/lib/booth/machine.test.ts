import { describe, expect, it } from "vitest";
import {
  buildMachineConfig,
  initialState,
  reduce,
  type BoothEvent,
  type BoothState,
  type Effect,
  type MachineConfig,
} from "./machine";

const cfg: MachineConfig = {
  countdownSeconds: 3,
  shots: 3,
  slots: 3,
  delayBetweenShotsMs: 1500,
  maxRetakes: 1,
  inactivityMs: 30_000,
  thanksMs: 8_000,
  thanksQrMs: 25_000,
  copies: 1,
  experience: "strip",
  videoSeconds: 10,
  printShowMs: 45_000,
  sessionVideo: false,
};

type Step = [BoothState, Effect[]];
const run = (s: BoothState, e: BoothEvent): Step => reduce(s, e);
const apply = (s: BoothState, ...events: BoothEvent[]): BoothState => events.reduce((acc, e) => reduce(acc, e)[0], s);
const T = 1000;

function toCountdownDone(s: BoothState, now = T): BoothState {
  // 3 ticks -> capturing
  return apply(s, { type: "countdownTick", now }, { type: "countdownTick", now }, { type: "countdownTick", now });
}

function capturedAll(config: MachineConfig = cfg): BoothState {
  let s = initialState(config);
  s = apply(s, { type: "start", now: T });
  for (let i = 0; i < config.shots; i++) {
    s = toCountdownDone(s);
    s = apply(s, { type: "captureDone", session: s.session, captureId: 100 + i, now: T });
  }
  return s;
}

describe("buildMachineConfig", () => {
  it("never plans fewer shots than layout slots", () => {
    const c = buildMachineConfig(
      { countdownSeconds: 3, shotsPerSession: 2, delayBetweenShotsMs: 1000, maxRetakes: 1, inactivityTimeoutSeconds: 60, copies: 2 },
      3,
    );
    expect(c.shots).toBe(3);
    expect(c.slots).toBe(3);
    expect(c.inactivityMs).toBe(60_000);
    expect(c.copies).toBe(2);
  });
  it("keeps extra shots for the selection step", () => {
    const c = buildMachineConfig(
      { countdownSeconds: 3, shotsPerSession: 6, delayBetweenShotsMs: 1000, maxRetakes: 1, inactivityTimeoutSeconds: 60, copies: 1 },
      3,
    );
    expect(c.shots).toBe(6);
  });
});

describe("start and countdown", () => {
  it("starts from idle with the configured countdown and a new session", () => {
    const [s, fx] = run(initialState(cfg), { type: "start", now: T });
    expect(s.phase).toBe("countdown");
    expect(s.countdownLeft).toBe(3);
    expect(s.session).toBe(1);
    expect(fx).toEqual([{ type: "startCountdown", leadMs: 0 }]);
  });

  it("ignores a second start (double tap)", () => {
    const [s1] = run(initialState(cfg), { type: "start", now: T });
    const [s2, fx] = run(s1, { type: "start", now: T + 10 });
    expect(s2).toBe(s1);
    expect(fx).toEqual([]);
  });

  it("does not start while the camera is unavailable", () => {
    let s = apply(initialState(cfg), { type: "cameraStatus", ok: false, now: T });
    const [s2, fx] = run(s, { type: "start", now: T });
    expect(s2.phase).toBe("idle");
    expect(fx).toEqual([]);
    s = apply(s, { type: "cameraStatus", ok: true, now: T });
    expect(run(s, { type: "start", now: T })[0].phase).toBe("countdown");
  });

  it("counts down 3,2,1 then requests a capture for shot 0", () => {
    let s = apply(initialState(cfg), { type: "start", now: T });
    s = apply(s, { type: "countdownTick", now: T });
    expect(s.countdownLeft).toBe(2);
    s = apply(s, { type: "countdownTick", now: T });
    expect(s.countdownLeft).toBe(1);
    const [s3, fx] = run(s, { type: "countdownTick", now: T });
    expect(s3.phase).toBe("capturing");
    expect(fx).toEqual([{ type: "capture", shot: 0, session: 1 }]);
  });

  it("ignores stray countdown ticks outside of the countdown", () => {
    const idle = initialState(cfg);
    expect(run(idle, { type: "countdownTick", now: T })[0]).toBe(idle);
  });
});

describe("capturing", () => {
  it("schedules the next shot after the configured delay", () => {
    let s = toCountdownDone(apply(initialState(cfg), { type: "start", now: T }));
    const [s2, fx] = run(s, { type: "captureDone", session: s.session, captureId: 11, now: T });
    expect(s2.phase).toBe("countdown");
    expect(s2.shotIndex).toBe(1);
    expect(s2.countdownLeft).toBe(3);
    expect(s2.captureIds).toEqual([11]);
    expect(fx).toEqual([{ type: "startCountdown", leadMs: 1500 }]);
  });

  it("goes to reviewing after the last shot", () => {
    const s = capturedAll();
    expect(s.phase).toBe("reviewing");
    expect(s.captureIds).toEqual([100, 101, 102]);
  });

  it("ignores capture results from an old session", () => {
    let s = toCountdownDone(apply(initialState(cfg), { type: "start", now: T }));
    const stale = s.session;
    s = apply(s, { type: "reset", now: T });
    s = apply(s, { type: "start", now: T });
    s = toCountdownDone(s);
    const [s2] = run(s, { type: "captureDone", session: stale, captureId: 1, now: T });
    expect(s2).toBe(s);
  });

  it("ignores a duplicated capture result", () => {
    const s = toCountdownDone(apply(initialState(cfg), { type: "start", now: T }));
    const once = apply(s, { type: "captureDone", session: s.session, captureId: 1, now: T });
    const twice = apply(once, { type: "captureDone", session: s.session, captureId: 1, now: T });
    expect(twice.captureIds).toEqual([1]);
  });

  it("shows a camera error when the capture fails and can retry the same shot", () => {
    const s = toCountdownDone(apply(initialState(cfg), { type: "start", now: T }));
    const [e, fx] = run(s, { type: "captureFailed", session: s.session, now: T });
    expect(e.phase).toBe("error");
    expect(e.error).toBe("camera");
    expect(fx).toEqual([{ type: "cancelTimers" }]);
    const [r, rfx] = run(e, { type: "retry", now: T });
    expect(r.phase).toBe("countdown");
    expect(r.shotIndex).toBe(0);
    expect(rfx).toEqual([{ type: "startCountdown", leadMs: 0 }]);
  });

  it("camera lost mid-session shows the camera error", () => {
    const s = apply(initialState(cfg), { type: "start", now: T });
    const [e] = run(s, { type: "cameraStatus", ok: false, now: T });
    expect(e.phase).toBe("error");
    expect(e.error).toBe("camera");
  });
});

describe("reviewing and retakes", () => {
  it("retake restarts all shots and consumes one retake", () => {
    const s = capturedAll();
    const [r, fx] = run(s, { type: "retake", now: T });
    expect(r.phase).toBe("countdown");
    expect(r.captureIds).toEqual([]);
    expect(r.shotIndex).toBe(0);
    expect(r.retakesUsed).toBe(1);
    expect(fx).toEqual([{ type: "startCountdown", leadMs: 0 }]);
  });

  it("refuses retakes beyond the configured maximum", () => {
    let s = apply(capturedAll(), { type: "retake", now: T });
    for (let i = 0; i < 3; i++) {
      s = toCountdownDone(s);
      s = apply(s, { type: "captureDone", session: s.session, captureId: 200 + i, now: T });
    }
    expect(s.phase).toBe("reviewing");
    const [s2, fx] = run(s, { type: "retake", now: T });
    expect(s2).toBe(s);
    expect(fx).toEqual([]);
  });

  it("zero max retakes means no retakes at all", () => {
    const s = capturedAll({ ...cfg, maxRetakes: 0 });
    expect(run(s, { type: "retake", now: T })[0]).toBe(s);
  });

  it("accept composes directly when shots equal slots", () => {
    const [s, fx] = run(capturedAll(), { type: "accept", now: T });
    expect(s.phase).toBe("composing");
    expect(fx).toEqual([{ type: "compose", captureIds: [100, 101, 102], session: s.session }]);
  });

  it("double accept does not compose twice", () => {
    const [s1] = run(capturedAll(), { type: "accept", now: T });
    const [s2, fx] = run(s1, { type: "accept", now: T });
    expect(s2).toBe(s1);
    expect(fx).toEqual([]);
  });
});

describe("selection", () => {
  const more: MachineConfig = { ...cfg, shots: 5 };

  it("goes to selecting when there are more shots than slots", () => {
    const [s] = run(capturedAll(more), { type: "accept", now: T });
    expect(s.phase).toBe("selecting");
    expect(s.selected).toEqual([]);
  });

  it("toggles captures, caps at the slot count and keeps selection order", () => {
    let s = apply(capturedAll(more), { type: "accept", now: T });
    s = apply(s, { type: "toggle", captureId: 103, now: T }, { type: "toggle", captureId: 100, now: T }, { type: "toggle", captureId: 102, now: T });
    expect(s.selected).toEqual([103, 100, 102]);
    s = apply(s, { type: "toggle", captureId: 101, now: T });
    expect(s.selected).toEqual([103, 100, 102]);
    s = apply(s, { type: "toggle", captureId: 100, now: T });
    expect(s.selected).toEqual([103, 102]);
  });

  it("ignores toggles of unknown captures", () => {
    const s = apply(capturedAll(more), { type: "accept", now: T });
    expect(apply(s, { type: "toggle", captureId: 999, now: T }).selected).toEqual([]);
  });

  it("only confirms with exactly the slot count selected", () => {
    let s = apply(capturedAll(more), { type: "accept", now: T }, { type: "toggle", captureId: 100, now: T });
    const [s1, fx1] = run(s, { type: "confirmSelection", now: T });
    expect(s1).toBe(s);
    expect(fx1).toEqual([]);
    s = apply(s, { type: "toggle", captureId: 101, now: T }, { type: "toggle", captureId: 104, now: T });
    const [s2, fx2] = run(s, { type: "confirmSelection", now: T });
    expect(s2.phase).toBe("composing");
    expect(fx2).toEqual([{ type: "compose", captureIds: [100, 101, 104], session: s.session }]);
  });
});

describe("composing and printing", () => {
  const composing = () => apply(capturedAll(), { type: "accept", now: T });

  it("prints the composition with configured copies", () => {
    const s = composing();
    const [p, fx] = run(s, { type: "composeDone", session: s.session, compositionId: 7, now: T });
    expect(p.phase).toBe("printing");
    expect(p.compositionId).toBe(7);
    expect(fx).toEqual([{ type: "print", compositionId: 7, copies: 1, session: s.session }]);
  });

  it("compose failure shows an error without printing", () => {
    const s = composing();
    const [e, fx] = run(s, { type: "composeFailed", session: s.session, now: T });
    expect(e.phase).toBe("error");
    expect(e.error).toBe("compose");
    expect(fx.some((f) => f.type === "print")).toBe(false);
  });

  const shown = (result: Partial<BoothEvent> = { ok: true } as Partial<BoothEvent>) => {
    let s = composing();
    s = apply(s, { type: "composeDone", session: s.session, compositionId: 7, now: T });
    return apply(s, { type: "printResult", session: s.session, now: 2000, ...result } as BoothEvent);
  };

  it("a successful print leaves the show running", () => {
    expect(shown()).toMatchObject({ phase: "printing", printWarning: null });
  });

  it("paper out keeps the show and the composition and warns", () => {
    expect(shown({ ok: false, reason: "paperOut" } as Partial<BoothEvent>)).toMatchObject({
      phase: "printing",
      printWarning: "paperOut",
      compositionId: 7,
    });
  });

  it("other print failures keep the show with a generic warning", () => {
    expect(shown({ ok: false, reason: "other" } as Partial<BoothEvent>)).toMatchObject({ phase: "printing", printWarning: "other" });
  });
});

describe("thanks with a share QR", () => {
  // Strips end on the print show (see show.test.ts); the thanks screen now closes clip sessions.
  const thanks = () => {
    const started = apply(initialState({ ...cfg, experience: "video" }), { type: "start", now: T });
    let s = started;
    while (s.phase === "countdown") s = apply(s, { type: "countdownTick", now: T });
    const clip = { jobId: 1, mediaId: 2, kind: "video" as const, width: 4, height: 3, uploadId: 3 };
    s = apply(s, { type: "clipDone", session: s.session, clip, now: T });
    return apply(s, { type: "accept", now: 2000 });
  };

  it("returns to idle after the thanks duration", () => {
    expect(apply(thanks(), { type: "tick", now: 2000 + 7_999 }).phase).toBe("thanks");
    expect(apply(thanks(), { type: "tick", now: 2000 + 8_000 }).phase).toBe("idle");
  });

  it("keeps thanks up longer while the QR is pending or ready so the guest can scan it", () => {
    for (const share of ["pending", "ready"] as const) {
      const s = apply(thanks(), { type: "shareState", share, now: 2100 });
      expect(apply(s, { type: "tick", now: 2000 + 8_000 }).phase, share).toBe("thanks");
      expect(apply(s, { type: "tick", now: 2000 + 24_999 }).phase, share).toBe("thanks");
      expect(apply(s, { type: "tick", now: 2000 + 25_000 }).phase, share).toBe("idle");
    }
  });

  it("offline or off uses the normal duration", () => {
    for (const share of ["off", "offline"] as const) {
      const s = apply(thanks(), { type: "shareState", share, now: 2100 });
      expect(apply(s, { type: "tick", now: 2000 + 8_000 }).phase, share).toBe("idle");
    }
  });

  it("ignores the share state outside thanks and starts clean for the next guest", () => {
    const idle = initialState(cfg);
    expect(apply(idle, { type: "shareState", share: "ready", now: T }).share).toBe("off");
    const s = apply(thanks(), { type: "shareState", share: "ready", now: 2100 });
    const next = apply(s, { type: "reset", now: 3000 });
    expect(next.share).toBe("off");
  });

  it("thanks config defaults to a longer QR duration", () => {
    const c = buildMachineConfig(
      { countdownSeconds: 3, shotsPerSession: 3, delayBetweenShotsMs: 1000, maxRetakes: 1, inactivityTimeoutSeconds: 60, copies: 1 },
      3,
    );
    expect(c.thanksQrMs).toBeGreaterThan(c.thanksMs);
  });
});

describe("session video acceptance", () => {
  const video = { ...cfg, sessionVideo: true };

  it("accepts the take only once the strip exists", () => {
    const [composing, before] = run(capturedAll(video), { type: "accept", now: T });
    expect(before.map((f) => f.type)).toEqual(["compose"]);
    const [, fx] = run(composing, { type: "composeDone", session: composing.session, compositionId: 7, now: T });
    expect(fx).toContainEqual({ type: "acceptSessionVideo" });
  });

  it("never accepts an abandoned or failed take", () => {
    const [composing] = run(capturedAll(video), { type: "accept", now: T });
    const [, fx] = run(composing, { type: "composeFailed", session: composing.session, now: T });
    expect(fx.some((f) => f.type === "acceptSessionVideo")).toBe(false);
    expect(run(capturedAll(video), { type: "reset", now: T })[1]).toContainEqual({ type: "cancelSessionVideo" });
  });
});

describe("inactivity and reset", () => {
  it("returns to idle from reviewing after the inactivity timeout and clears the session", () => {
    const s = capturedAll();
    expect(apply(s, { type: "tick", now: T + 29_999 }).phase).toBe("reviewing");
    const [i, fx] = run(s, { type: "tick", now: T + 30_000 });
    expect(i.phase).toBe("idle");
    expect(i.captureIds).toEqual([]);
    expect(fx).toEqual([{ type: "cancelTimers" }]);
  });

  it("guest activity postpones the timeout", () => {
    let s = capturedAll();
    s = apply(s, { type: "touch", now: T + 20_000 });
    expect(apply(s, { type: "tick", now: T + 40_000 }).phase).toBe("reviewing");
    expect(apply(s, { type: "tick", now: T + 50_000 }).phase).toBe("idle");
  });

  it("does not time out while the machine is busy (capturing, composing, printing)", () => {
    const capturing = toCountdownDone(apply(initialState(cfg), { type: "start", now: T }));
    expect(apply(capturing, { type: "tick", now: T + 999_999 }).phase).toBe("capturing");
    const composing = apply(capturedAll(), { type: "accept", now: T });
    expect(apply(composing, { type: "tick", now: T + 999_999 }).phase).toBe("composing");
  });

  it("times out an error screen back to idle", () => {
    const s = toCountdownDone(apply(initialState(cfg), { type: "start", now: T }));
    const e = apply(s, { type: "captureFailed", session: s.session, now: T });
    expect(apply(e, { type: "tick", now: T + 30_000 }).phase).toBe("idle");
  });

  it("reset escapes from anywhere, cancels timers and invalidates in-flight work", () => {
    const s = apply(capturedAll(), { type: "accept", now: T });
    const [i, fx] = run(s, { type: "reset", now: T });
    expect(i.phase).toBe("idle");
    expect(fx).toEqual([{ type: "cancelTimers" }]);
    expect(i.session).toBeGreaterThan(s.session);
    // late compose result from the old session is ignored
    expect(run(i, { type: "composeDone", session: s.session, compositionId: 1, now: T })[0]).toBe(i);
  });

  it("a new session after reset starts clean but keeps the camera status", () => {
    let s = apply(initialState(cfg), { type: "cameraStatus", ok: false, now: T }, { type: "reset", now: T });
    expect(s.cameraOk).toBe(false);
    s = apply(s, { type: "cameraStatus", ok: true, now: T }, { type: "start", now: T });
    expect(s.retakesUsed).toBe(0);
    expect(s.captureIds).toEqual([]);
  });

  it("applies new config only while idle", () => {
    const next = { ...cfg, countdownSeconds: 5 };
    expect(apply(initialState(cfg), { type: "configChanged", config: next, now: T }).config.countdownSeconds).toBe(5);
    const busy = apply(initialState(cfg), { type: "start", now: T });
    expect(apply(busy, { type: "configChanged", config: next, now: T }).config.countdownSeconds).toBe(3);
  });
});

describe("clip experiences", () => {
  const clip = { jobId: 5, mediaId: 9, kind: "video" as const, width: 960, height: 540, uploadId: 3 };
  const videoCfg: MachineConfig = { ...cfg, experience: "video", videoSeconds: 12 };

  function recording(config: MachineConfig = videoCfg): BoothState {
    return toCountdownDone(apply(initialState(config), { type: "start", now: T }));
  }

  it("buildMachineConfig carries the experience and defaults to the strip", () => {
    const base = { countdownSeconds: 3, shotsPerSession: 3, delayBetweenShotsMs: 0, maxRetakes: 1, inactivityTimeoutSeconds: 60, copies: 1 };
    expect(buildMachineConfig(base, 3)).toMatchObject({ experience: "strip", videoSeconds: 10 });
    expect(buildMachineConfig({ ...base, experience: "gif", videoSeconds: 20 }, 3)).toMatchObject({ experience: "gif", videoSeconds: 20 });
  });

  it("the strip experience still captures photos at the end of the countdown", () => {
    const [, fx] = run(apply(initialState(cfg), { type: "start", now: T }, { type: "countdownTick", now: T }, { type: "countdownTick", now: T }), { type: "countdownTick", now: T });
    expect(fx).toEqual([{ type: "capture", shot: 0, session: 1 }]);
  });

  it("the countdown ends in a recording instead of a photo", () => {
    let s = apply(initialState(videoCfg), { type: "start", now: T }, { type: "countdownTick", now: T }, { type: "countdownTick", now: T });
    const [r, fx] = run(s, { type: "countdownTick", now: T });
    expect(r.phase).toBe("recording");
    expect(r.clipProgress).toBe(0);
    expect(fx).toEqual([{ type: "recordClip", kind: "video", seconds: 12, session: 1 }]);
    s = r;
    expect(s.captureIds).toEqual([]);
  });

  it.each([
    ["gif", "gif"],
    ["boomerang", "boomerang"],
  ] as const)("a %s experience records a %s", (experience, kind) => {
    const s = apply(initialState({ ...cfg, experience }), { type: "start", now: T }, { type: "countdownTick", now: T }, { type: "countdownTick", now: T });
    const [, fx] = run(s, { type: "countdownTick", now: T });
    expect(fx).toEqual([{ type: "recordClip", kind, seconds: 10, session: 1 }]);
  });

  it("progress drives the ring, then the processing phase", () => {
    let s = recording();
    s = apply(s, { type: "clipProgress", session: s.session, phase: "recording", percent: 40, now: T });
    expect([s.phase, s.clipProgress]).toEqual(["recording", 40]);
    s = apply(s, { type: "clipProgress", session: s.session, phase: "processing", percent: 10, now: T + 5 });
    expect([s.phase, s.clipProgress]).toEqual(["processing", 10]);
    s = apply(s, { type: "clipProgress", session: s.session, phase: "recording", percent: 99, now: T + 6 });
    expect([s.phase, s.clipProgress]).toEqual(["processing", 10]); // late push of the earlier phase
  });

  it("identical progress is not a new state (no re-render)", () => {
    const s = apply(recording(), { type: "clipProgress", session: 1, phase: "recording", percent: 40, now: T });
    expect(reduce(s, { type: "clipProgress", session: 1, phase: "recording", percent: 40, now: T })[0]).toBe(s);
  });

  it("a finished clip is shown for review, then accepted into the thanks screen without printing", () => {
    let s = recording();
    s = apply(s, { type: "clipDone", session: s.session, clip, now: T });
    expect(s.phase).toBe("clipReview");
    expect(s.clip).toEqual(clip);
    const [t, fx] = run(s, { type: "accept", now: T + 1 });
    expect(t.phase).toBe("thanks");
    expect(t.clip).toEqual(clip);
    expect(t.compositionId).toBeNull();
    expect(fx).toEqual([]);
  });

  it("a clip can be retaken while retakes remain, then it goes back to a countdown", () => {
    let s = apply(recording(), { type: "clipDone", session: 1, clip, now: T });
    s = apply(s, { type: "retake", now: T + 1 });
    expect([s.phase, s.retakesUsed, s.clip]).toEqual(["countdown", 1, null]);
    s = apply(toCountdownDone(s), { type: "clipDone", session: s.session, clip, now: T });
    expect(apply(s, { type: "retake", now: T }).phase).toBe("clipReview"); // no retakes left
  });

  it("a failed clip shows the clip error and retry restarts the countdown", () => {
    const s = apply(recording(), { type: "clipFailed", session: 1, now: T });
    expect([s.phase, s.error]).toEqual(["error", "clip"]);
    const [r, fx] = run(s, { type: "retry", now: T });
    expect(r.phase).toBe("countdown");
    expect(fx).toEqual([{ type: "startCountdown", leadMs: 0 }]);
  });

  it("results of an older session are ignored", () => {
    const s = recording();
    for (const e of [
      { type: "clipDone", session: 0, clip, now: T },
      { type: "clipFailed", session: 0, now: T },
      { type: "clipProgress", session: 0, phase: "processing", percent: 5, now: T },
    ] as BoothEvent[]) {
      expect(reduce(s, e)[0]).toBe(s);
    }
    const idle = apply(s, { type: "reset", now: T });
    expect(reduce(idle, { type: "clipDone", session: s.session, clip, now: T })[0]).toBe(idle);
  });

  it("a reset mid-recording cancels the timers (and with them the clip job)", () => {
    const [idle, fx] = run(recording(), { type: "reset", now: T });
    expect(idle.phase).toBe("idle");
    expect(fx).toEqual([{ type: "cancelTimers" }]);
  });

  it("losing the camera while recording is a camera error", () => {
    const s = apply(recording(), { type: "cameraStatus", ok: false, now: T });
    expect([s.phase, s.error]).toEqual(["error", "camera"]);
  });

  it("inactivity during the review returns to idle", () => {
    const s = apply(recording(), { type: "clipDone", session: 1, clip, now: T });
    expect(apply(s, { type: "tick", now: T + 30_000 }).phase).toBe("idle");
  });

  it("the share QR holds the thanks screen longer for clips too", () => {
    let s = apply(recording(), { type: "clipDone", session: 1, clip, now: T }, { type: "accept", now: T });
    s = apply(s, { type: "shareState", share: "ready", now: T });
    expect(apply(s, { type: "tick", now: T + 10_000 }).phase).toBe("thanks");
    expect(apply(s, { type: "tick", now: T + 25_000 }).phase).toBe("idle");
  });
});

describe("advance (the operator's space bar)", () => {
  const more: MachineConfig = { ...cfg, shots: 5 };
  const adv = { type: "advance", now: T } as const;

  it("starts a session from idle, unless the camera is unavailable", () => {
    expect(run(initialState(cfg), adv)).toEqual(run(initialState(cfg), { type: "start", now: T }));
    const noCamera = apply(initialState(cfg), { type: "cameraStatus", ok: false, now: T });
    expect(run(noCamera, adv)[0].phase).toBe("idle");
  });

  it("accepts the photos under review", () => {
    expect(run(capturedAll(), adv)).toEqual(run(capturedAll(), { type: "accept", now: T }));
  });

  it("completes the selection with the first photos left and composes", () => {
    const s = apply(capturedAll(more), { type: "accept", now: T });
    expect(run(s, adv)[1]).toEqual([{ type: "compose", captureIds: [100, 101, 102], session: 1 }]);
    const picked = apply(s, { type: "toggle", captureId: 103, now: T });
    expect(run(picked, adv)[1]).toEqual([{ type: "compose", captureIds: [103, 100, 101], session: 1 }]);
  });

  it("retries after an error", () => {
    const s = toCountdownDone(apply(initialState(cfg), { type: "start", now: T }));
    const failed = apply(s, { type: "captureFailed", session: s.session, now: T });
    expect(run(failed, adv)[0].phase).toBe("countdown");
  });

  it("does nothing while the booth works or shows the result", () => {
    const counting = apply(initialState(cfg), { type: "start", now: T });
    const composing = apply(capturedAll(), { type: "accept", now: T });
    const printing = apply(composing, { type: "composeDone", session: composing.session, compositionId: 9, now: T });
    expect(printing.phase).toBe("printing");
    for (const s of [counting, toCountdownDone(counting), composing, printing]) expect(run(s, adv)).toEqual([s, []]);
  });
});
