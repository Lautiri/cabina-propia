import { describe, expect, it } from "vitest";
import {
  buildMirrorConfig,
  initialMirrorState,
  reduceMirror,
  type MirrorConfig,
  type MirrorEffect,
  type MirrorEvent,
  type MirrorState,
} from "./machine";
import { deriveMirrorSessionEvents } from "./sessions";
import { DEFAULT_SCRIPT, type MirrorScript } from "./script";

const SCRIPT: MirrorScript = {
  version: 1,
  intro: [{ kind: "text", textKey: "mirrorGreeting", durationMs: 1000, sound: "chime" }],
  perShot: [
    { kind: "pose", durationMs: 800, sound: "whoosh" },
    { kind: "countdown", from: 2, tickMs: 500, sound: "tick" },
    { kind: "capture", sound: "shutter" },
  ],
  poses: ["mirrorPose1", "mirrorPose2"],
};

function config(over: Partial<Parameters<typeof buildMirrorConfig>[0]> = {}, patch: Partial<MirrorConfig> = {}): MirrorConfig {
  return { ...buildMirrorConfig({ script: SCRIPT, shotsPerSession: 2, slots: 2, posePrompts: true, cooldownSeconds: 10, print: true, copies: 2, ...over }), ...patch };
}

type DistOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;
type Ev = DistOmit<MirrorEvent, "now">;
const last = <T,>(xs: T[]): T | undefined => xs[xs.length - 1];

/** Applies events in order, stamping a growing clock; returns the final state and every effect emitted. */
function run(start: MirrorState, ...events: Ev[]): { s: MirrorState; fx: MirrorEffect[]; now: number } {
  let s = start;
  let now = start.phaseSince;
  const fx: MirrorEffect[] = [];
  for (const e of events) {
    now += 1;
    const [next, effects] = reduceMirror(s, { ...e, now } as MirrorEvent);
    s = next;
    fx.push(...effects);
  }
  return { s, fx, now };
}

const timer = (s: MirrorState): Ev => ({ type: "timer", id: s.timerId });
const lastTimerMs = (fx: MirrorEffect[]) => [...fx].reverse().find((f) => f.type === "setTimer");

/** Plays the whole script of a 2-shot session up to (and including) the second capture request. */
function toSecondCapture(s0: MirrorState) {
  let s = s0;
  const fx: MirrorEffect[] = [];
  const step = (e: Ev) => {
    const r = run(s, e);
    s = r.s;
    fx.push(...r.fx);
  };
  step({ type: "trigger" });
  // text, pose, 2, 1 -> capture
  for (let i = 0; i < 4; i++) step(timer(s));
  expect(s.phase).toBe("capturing");
  step({ type: "captureDone", session: s.session, captureId: 11 });
  for (let i = 0; i < 2; i++) step(timer(s)); // pose, 2 -> now showing 1
  expect(s.phase).toBe("script");
  step(timer(s));
  expect(s.phase).toBe("capturing");
  return { s, fx };
}

const attract = (c = config()) => initialMirrorState(c, 1_000);

describe("attract and trigger", () => {
  it("starts waiting for a guest", () => {
    expect(attract().phase).toBe("attract");
  });

  it("a trigger starts the script at the first step with its sound and timer", () => {
    const { s, fx } = run(attract(), { type: "trigger" });
    expect(s.phase).toBe("script");
    expect(s.session).toBe(1);
    expect(s.config.plan[s.stepIndex].kind).toBe("text");
    expect(fx).toEqual([
      { type: "sound", cue: "chime" },
      { type: "setTimer", id: s.timerId, ms: 1000 },
    ]);
  });

  it("ignores a trigger when the camera is down", () => {
    const { s, fx } = run(attract(), { type: "cameraStatus", ok: false }, { type: "trigger" });
    expect(s.phase).toBe("attract");
    expect(fx).toEqual([]);
  });

  it("recovers when the camera returns", () => {
    const { s } = run(attract(), { type: "cameraStatus", ok: false }, { type: "cameraStatus", ok: true }, { type: "trigger" });
    expect(s.phase).toBe("script");
  });

  it("ignores a trigger when the plan is empty", () => {
    const empty = config({}, { plan: [] });
    expect(run(initialMirrorState(empty), { type: "trigger" }).s.phase).toBe("attract");
  });

  it("a double trigger mid-session changes nothing", () => {
    const first = run(attract(), { type: "trigger" });
    const second = run(first.s, { type: "trigger" }, { type: "trigger" });
    expect(second.s).toEqual(first.s);
    expect(second.fx).toEqual([]);
  });
});

describe("script playback", () => {
  it("walks the plan with a timer per step and requests the photo at the capture step", () => {
    const { s, fx } = toSecondCapture(attract());
    expect(s.captureIds).toEqual([11]);
    expect(fx.filter((f) => f.type === "capture")).toEqual([
      { type: "capture", shot: 0, session: 1 },
      { type: "capture", shot: 1, session: 1 },
    ]);
    expect(fx.filter((f) => f.type === "sound").map((f) => (f as { cue: string }).cue)).toEqual([
      "chime", "whoosh", "tick", "tick", "shutter", "whoosh", "tick", "tick", "shutter",
    ]);
  });

  it("a stale timer id never moves the machine", () => {
    const a = run(attract(), { type: "trigger" });
    const stale = a.s.timerId - 1;
    const b = run(a.s, { type: "timer", id: stale });
    expect(b.s).toEqual(a.s);
    expect(b.fx).toEqual([]);
  });

  it("hides pose prompts when the setting is off", () => {
    const c = config({ posePrompts: false });
    expect(c.plan.some((p) => p.kind === "pose")).toBe(false);
    expect(c.plan.filter((p) => p.kind === "capture")).toHaveLength(2);
  });

  it("uses the default script end to end", () => {
    const c = buildMirrorConfig({ script: DEFAULT_SCRIPT, shotsPerSession: 3, slots: 3, posePrompts: true, cooldownSeconds: 0, print: false, copies: 1 });
    expect(c.plan.filter((p) => p.kind === "capture")).toHaveLength(3);
  });

  it("at least `slots` shots are taken even when the setting asks for fewer", () => {
    expect(config({ shotsPerSession: 1, slots: 3 }).shots).toBe(3);
  });
});

describe("capture", () => {
  it("ignores capture results of an old session or the wrong phase", () => {
    const { s } = toSecondCapture(attract());
    expect(run(s, { type: "captureDone", session: s.session - 1, captureId: 99 }).s).toEqual(s);
    expect(run(attract(), { type: "captureDone", session: 0, captureId: 1 }).s.phase).toBe("attract");
  });

  it("a failed capture shows a camera error and later returns to attract", () => {
    const { s } = toSecondCapture(attract());
    const failed = run(s, { type: "captureFailed", session: s.session });
    expect(failed.s.phase).toBe("error");
    expect(failed.s.error).toBe("camera");
    const back = run(failed.s, timer(failed.s));
    expect(back.s.phase).toBe("attract");
    expect(back.s.captureIds).toEqual([]);
  });

  it("camera loss during the script or the shot ends the session with an error", () => {
    const mid = run(attract(), { type: "trigger" });
    expect(run(mid.s, { type: "cameraStatus", ok: false }).s).toMatchObject({ phase: "error", error: "camera", cameraOk: false });
    const { s } = toSecondCapture(attract());
    expect(run(s, { type: "cameraStatus", ok: false }).s.phase).toBe("error");
  });

  it("a trigger during the error screen is ignored", () => {
    const { s } = toSecondCapture(attract());
    const err = run(s, { type: "captureFailed", session: s.session });
    expect(run(err.s, { type: "trigger" }).s).toEqual(err.s);
  });

  it("camera loss in the attract screen only blocks new sessions", () => {
    const { s } = run(attract(), { type: "cameraStatus", ok: false });
    expect(s).toMatchObject({ phase: "attract", cameraOk: false });
  });
});

function toComposing() {
  const { s } = toSecondCapture(attract());
  return run(s, { type: "captureDone", session: s.session, captureId: 12 });
}

describe("compose, reveal, print", () => {
  it("composes the first `slots` photos right after the last capture", () => {
    const { s, fx } = toComposing();
    expect(s.phase).toBe("composing");
    expect(last(fx)).toEqual({ type: "compose", captureIds: [11, 12], session: s.session });
  });

  it("drops the extra shots when the layout has fewer slots", () => {
    const c = config({ shotsPerSession: 2, slots: 1 });
    expect(c.shots).toBe(2);
    let s = initialMirrorState(c, 0);
    s = run(s, { type: "trigger" }).s;
    while (s.phase === "script") s = run(s, timer(s)).s;
    s = run(s, { type: "captureDone", session: s.session, captureId: 1 }).s;
    while (s.phase === "script") s = run(s, timer(s)).s;
    const r = run(s, { type: "captureDone", session: s.session, captureId: 2 });
    expect(last(r.fx)).toEqual({ type: "compose", captureIds: [1], session: s.session });
  });

  it("compose done reveals the strip, prints and plays the success cue", () => {
    const c = toComposing();
    const r = run(c.s, { type: "composeDone", session: c.s.session, compositionId: 77 });
    expect(r.s).toMatchObject({ phase: "reveal", compositionId: 77 });
    expect(r.fx).toContainEqual({ type: "print", compositionId: 77, copies: 2, session: c.s.session });
    expect(r.fx).toContainEqual({ type: "sound", cue: "success" });
    expect(lastTimerMs(r.fx)).toMatchObject({ ms: r.s.config.revealMs });
  });

  it("does not print when printing is off", () => {
    let s = initialMirrorState(config({ print: false }), 0);
    s = run(s, { type: "trigger" }).s;
    while (s.phase === "script") s = run(s, timer(s)).s;
    s = run(s, { type: "captureDone", session: s.session, captureId: 1 }).s;
    while (s.phase === "script") s = run(s, timer(s)).s;
    s = run(s, { type: "captureDone", session: s.session, captureId: 2 }).s;
    const r = run(s, { type: "composeDone", session: s.session, compositionId: 5 });
    expect(r.fx.some((f) => f.type === "print")).toBe(false);
  });

  it("a compose failure shows the error and recovers by itself", () => {
    const c = toComposing();
    const err = run(c.s, { type: "composeFailed", session: c.s.session });
    expect(err.s).toMatchObject({ phase: "error", error: "compose" });
    expect(run(err.s, timer(err.s)).s.phase).toBe("attract");
  });

  it("a stale compose result is ignored", () => {
    const c = toComposing();
    expect(run(c.s, { type: "composeDone", session: c.s.session - 1, compositionId: 1 }).s).toEqual(c.s);
    expect(run(c.s, { type: "composeFailed", session: c.s.session + 4 }).s).toEqual(c.s);
  });
});

function toReveal() {
  const c = toComposing();
  return run(c.s, { type: "composeDone", session: c.s.session, compositionId: 77 });
}

describe("printer problems", () => {
  it("a print error during the reveal becomes a warning on the thanks screen without stopping the flow", () => {
    const r = toReveal();
    const err = run(r.s, { type: "printResult", session: r.s.session, ok: false, reason: "paperOut" });
    expect(err.s.phase).toBe("reveal");
    const thanks = run(err.s, timer(err.s));
    expect(thanks.s).toMatchObject({ phase: "thanks", printWarning: "paperOut" });
  });

  it("a late print error while thanking still lands, and a good result clears it", () => {
    const r = toReveal();
    const thanks = run(r.s, timer(r.s));
    const warned = run(thanks.s, { type: "printResult", session: thanks.s.session, ok: false, reason: "other" });
    expect(warned.s.printWarning).toBe("other");
    expect(run(warned.s, { type: "printResult", session: warned.s.session, ok: true }).s.printWarning).toBeNull();
  });

  it("print results of another session or phase are ignored", () => {
    const r = toReveal();
    expect(run(r.s, { type: "printResult", session: r.s.session - 1, ok: false, reason: "other" }).s).toEqual(r.s);
    const idle = attract();
    expect(run(idle, { type: "printResult", session: 0, ok: false, reason: "other" }).s).toEqual(idle);
  });
});

describe("thanks, QR and cooldown", () => {
  it("thanks lasts thanksMs without a QR, then the cooldown starts", () => {
    const r = toReveal();
    const thanks = run(r.s, timer(r.s));
    expect(lastTimerMs(thanks.fx)).toMatchObject({ ms: r.s.config.thanksMs });
    const [cool, fx] = reduceMirror(thanks.s, { type: "timer", id: thanks.s.timerId, now: thanks.s.phaseSince + r.s.config.thanksMs });
    expect(cool.phase).toBe("cooldown");
    expect(lastTimerMs(fx)).toMatchObject({ ms: 10_000 });
  });

  it("holds thanks longer while the upload is pending so the guest can scan the QR", () => {
    const r = toReveal();
    const thanks = run(r.s, timer(r.s));
    const pending = run(thanks.s, { type: "shareState", share: "pending" });
    const early = reduceMirror(pending.s, { type: "timer", id: pending.s.timerId, now: pending.s.phaseSince + pending.s.config.thanksMs });
    expect(early[0].phase).toBe("thanks");
    expect(early[1]).toEqual([{ type: "setTimer", id: early[0].timerId, ms: pending.s.config.thanksQrMs - pending.s.config.thanksMs }]);
    const late = reduceMirror(early[0], { type: "timer", id: early[0].timerId, now: pending.s.phaseSince + pending.s.config.thanksQrMs });
    expect(late[0].phase).toBe("cooldown");
  });

  it("when the QR upload goes offline the normal thanks time applies again", () => {
    const r = toReveal();
    const thanks = run(r.s, timer(r.s));
    const offline = run(thanks.s, { type: "shareState", share: "pending" }, { type: "shareState", share: "offline" });
    const [next] = reduceMirror(offline.s, { type: "timer", id: offline.s.timerId, now: offline.s.phaseSince + offline.s.config.thanksMs });
    expect(next.phase).toBe("cooldown");
  });

  it("share updates outside the thanks screen are ignored", () => {
    const a = attract();
    expect(run(a, { type: "shareState", share: "ready" }).s).toEqual(a);
  });

  it("triggers are ignored during the whole cooldown and work again right after it", () => {
    const r = toReveal();
    const thanks = run(r.s, timer(r.s));
    const [cool] = reduceMirror(thanks.s, { type: "timer", id: thanks.s.timerId, now: thanks.s.phaseSince + thanks.s.config.thanksMs });
    expect(cool.phase).toBe("cooldown");
    expect(run(cool, { type: "trigger" }, { type: "trigger" }).s).toEqual(cool);
    const done = run(cool, timer(cool));
    expect(done.s.phase).toBe("attract");
    expect(run(done.s, { type: "trigger" }).s.phase).toBe("script");
  });

  it("a zero cooldown goes straight back to attract", () => {
    const c = config({}, { cooldownMs: 0 });
    let s = initialMirrorState(c, 0);
    s = run(s, { type: "trigger" }).s;
    while (s.phase === "script") s = run(s, timer(s)).s;
    s = run(s, { type: "captureDone", session: s.session, captureId: 1 }).s;
    while (s.phase === "script") s = run(s, timer(s)).s;
    s = run(s, { type: "captureDone", session: s.session, captureId: 2 }).s;
    s = run(s, { type: "composeDone", session: s.session, compositionId: 5 }).s;
    s = run(s, timer(s)).s;
    expect(s.phase).toBe("thanks");
    const [after] = reduceMirror(s, { type: "timer", id: s.timerId, now: s.phaseSince + s.config.thanksMs });
    expect(after.phase).toBe("attract");
  });

  it("a new session starts clean after a full one", () => {
    const r = toReveal();
    const thanks = run(r.s, timer(r.s));
    const [cool] = reduceMirror(thanks.s, { type: "timer", id: thanks.s.timerId, now: thanks.s.phaseSince + thanks.s.config.thanksMs });
    const att = run(cool, timer(cool)).s;
    const second = run(att, { type: "trigger" }).s;
    expect(second).toMatchObject({ session: 2, captureIds: [], compositionId: null, printWarning: null, share: "off" });
  });
});

describe("operator reset and config", () => {
  it("reset returns to attract from any phase, cancels the timer and invalidates in-flight work", () => {
    const { s } = toSecondCapture(attract());
    const r = run(s, { type: "reset" });
    expect(r.s.phase).toBe("attract");
    expect(r.s.session).toBe(s.session + 1);
    expect(r.fx).toEqual([{ type: "clearTimer" }]);
    expect(run(r.s, { type: "captureDone", session: s.session, captureId: 5 }).s).toEqual(r.s);
    expect(run(r.s, timer(s)).s).toEqual(r.s);
  });

  it("config changes apply only while waiting, and the camera flag survives a reset", () => {
    const next = config({ cooldownSeconds: 1 });
    expect(run(attract(), { type: "configChanged", config: next }).s.config).toBe(next);
    const busy = run(attract(), { type: "trigger" }).s;
    expect(run(busy, { type: "configChanged", config: next }).s.config).toBe(busy.config);
    const down = run(attract(), { type: "cameraStatus", ok: false }).s;
    expect(run(down, { type: "reset" }).s.cameraOk).toBe(false);
  });
});

describe("session video acceptance", () => {
  it("accepts the take once the strip is composed, not before", () => {
    const c = config({ sessionVideo: true });
    const { s } = toSecondCapture(attract(c));
    const composing = run(s, { type: "captureDone", session: s.session, captureId: 12 });
    expect(composing.fx.some((f) => f.type === "acceptSessionVideo")).toBe(false);
    const done = run(composing.s, { type: "composeDone", session: s.session, compositionId: 1 });
    expect(done.fx).toContainEqual({ type: "acceptSessionVideo" });
  });
});

describe("session events for the stats", () => {
  const events = (from: MirrorState, to: MirrorState) => deriveMirrorSessionEvents(from, to);

  it("start on trigger", () => {
    const a = attract();
    const b = run(a, { type: "trigger" }).s;
    expect(events(a, b)).toEqual([{ type: "start", session: 1 }]);
  });

  it("start when the script goes straight to the first capture", () => {
    const bare = config({ script: { ...SCRIPT, intro: [], perShot: [{ kind: "capture", sound: "shutter" }] }, posePrompts: false });
    const a = attract(bare);
    const b = run(a, { type: "trigger" }).s;
    expect(b.phase).toBe("capturing");
    expect(events(a, b)).toEqual([{ type: "start", session: 1 }]);
  });

  it("completed when thanks is reached, counting printed copies only if printing is on", () => {
    const r = toReveal();
    const thanks = run(r.s, timer(r.s)).s;
    expect(events(r.s, thanks)).toEqual([
      { type: "finish", session: 1, payload: { outcome: "completed", errorKind: null, shotsTaken: 2, retakes: 0, printedCopies: 2 } },
    ]);
    expect(events(thanks, run(thanks, { type: "shareState", share: "ready" }).s)).toEqual([]);
  });

  it("abandoned on reset mid-session, error when it ended on the error screen", () => {
    const { s } = toSecondCapture(attract());
    const reset = run(s, { type: "reset" }).s;
    expect(events(s, reset)).toEqual([
      { type: "finish", session: 1, payload: { outcome: "abandoned", errorKind: null, shotsTaken: 1, retakes: 0, printedCopies: 0 } },
    ]);
    const err = run(s, { type: "captureFailed", session: s.session }).s;
    const back = run(err, timer(err)).s;
    expect(events(err, back)[0]).toMatchObject({ type: "finish", payload: { outcome: "error", errorKind: "camera" } });
  });

  it("nothing for the cooldown and for waiting", () => {
    const a = attract();
    expect(events(a, a)).toEqual([]);
    const r = toReveal();
    const thanks = run(r.s, timer(r.s)).s;
    const [cool] = reduceMirror(thanks, { type: "timer", id: thanks.timerId, now: thanks.phaseSince + thanks.config.thanksMs });
    expect(events(thanks, cool)).toEqual([]);
    expect(events(cool, run(cool, timer(cool)).s)).toEqual([]);
  });
});

describe("clip experiences", () => {
  const clip = { jobId: 5, mediaId: 9, kind: "gif" as const, width: 480, height: 270, uploadId: 4 };
  const clipConfig = (experience: "video" | "gif" | "boomerang" = "gif") => config({ experience, videoSeconds: 7 });

  /** Plays the script until the plan asks for the (first) capture. */
  function toRecording(experience: "video" | "gif" | "boomerang" = "gif") {
    let s = run(attract(clipConfig(experience)), { type: "trigger" }).s;
    const fx: MirrorEffect[] = [];
    for (let i = 0; i < 4; i++) {
      const r = run(s, timer(s));
      s = r.s;
      fx.push(...r.fx);
    }
    return { s, fx };
  }

  it("the strip config is unchanged by default", () => {
    expect(config()).toMatchObject({ experience: "strip", videoSeconds: 10 });
  });

  it("the end of the countdown records one clip instead of a photo", () => {
    const { s, fx } = toRecording("video");
    expect(s.phase).toBe("recording");
    expect(fx).toContainEqual({ type: "recordClip", kind: "video", seconds: 7, session: 1 });
    expect(fx.some((f) => f.type === "capture")).toBe(false);
  });

  it("progress moves recording to processing and ignores stale phases", () => {
    let { s } = toRecording();
    s = run(s, { type: "clipProgress", session: s.session, phase: "recording", percent: 30 }).s;
    expect([s.phase, s.clipProgress]).toEqual(["recording", 30]);
    s = run(s, { type: "clipProgress", session: s.session, phase: "processing", percent: 5 }).s;
    expect([s.phase, s.clipProgress]).toEqual(["processing", 5]);
    expect(run(s, { type: "clipProgress", session: s.session, phase: "recording", percent: 90 }).s).toEqual(s);
  });

  it("a finished clip is revealed, skips printing, and then thanks the guest", () => {
    const { s: rec } = toRecording();
    const { s, fx } = run(rec, { type: "clipDone", session: rec.session, clip });
    expect(s.phase).toBe("reveal");
    expect(s.clip).toEqual(clip);
    expect(fx.some((f) => f.type === "print" || f.type === "compose")).toBe(false);
    expect(fx).toContainEqual({ type: "sound", cue: "success" });
    expect(run(s, timer(s)).s.phase).toBe("thanks");
  });

  it("a failed clip shows the error and then returns to attract", () => {
    const { s: rec } = toRecording();
    const failed = run(rec, { type: "clipFailed", session: rec.session });
    expect([failed.s.phase, failed.s.error]).toEqual(["error", "clip"]);
    expect(run(failed.s, timer(failed.s)).s.phase).toBe("attract");
  });

  it("results of an older session are dropped", () => {
    const { s } = toRecording();
    expect(run(s, { type: "clipDone", session: s.session - 1, clip }).s).toEqual(s);
    expect(run(s, { type: "clipFailed", session: s.session - 1 }).s).toEqual(s);
  });

  it("a reset mid-recording clears the timer so the runner can stop the job", () => {
    const { s } = toRecording();
    const r = run(s, { type: "reset" });
    expect(r.s.phase).toBe("attract");
    expect(r.fx).toContainEqual({ type: "clearTimer" });
  });

  it("session stats: a delivered clip completes with one shot and no prints; leaving mid-encode abandons", () => {
    const { s: rec } = toRecording();
    const reveal = run(rec, { type: "clipDone", session: rec.session, clip }).s;
    const thanks = run(reveal, timer(reveal)).s;
    expect(deriveMirrorSessionEvents(reveal, thanks)).toEqual([
      { type: "finish", session: 1, payload: { outcome: "completed", errorKind: null, shotsTaken: 1, retakes: 0, printedCopies: 0 } },
    ]);
    const processing = run(rec, { type: "clipProgress", session: rec.session, phase: "processing", percent: 1 }).s;
    const gone = run(processing, { type: "reset" }).s;
    expect(deriveMirrorSessionEvents(processing, gone)).toMatchObject([{ type: "finish", payload: { outcome: "abandoned" } }]);
  });
});
