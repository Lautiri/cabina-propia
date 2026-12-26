import { describe, expect, it } from "vitest";
import { buildMirrorConfig, initialMirrorState, mirrorPrints, mirrorShowMs, reduceMirror, type MirrorEffect, type MirrorEvent, type MirrorState } from "./machine";
import { DEFAULT_SCRIPT } from "./script";

const input = { script: DEFAULT_SCRIPT, shotsPerSession: 1, slots: 1, posePrompts: false, cooldownSeconds: 2, print: true, copies: 1 };
const config = buildMirrorConfig({ ...input, printShowSeconds: 45, sessionVideo: true });

function step(s: MirrorState, e: Record<string, unknown>): [MirrorState, MirrorEffect[]] {
  return reduceMirror(s, { now: 0, ...e } as MirrorEvent);
}

/** Runs timers and captures until `until` is reached, collecting effects. */
function drive(until: MirrorState["phase"], cfg = config): [MirrorState, MirrorEffect[]] {
  let [s, all] = step(initialMirrorState(cfg), { type: "trigger" });
  while (s.phase !== until) {
    const e =
      s.phase === "capturing"
        ? { type: "captureDone", session: s.session, captureId: 1 }
        : s.phase === "composing"
          ? { type: "composeDone", session: s.session, compositionId: 9 }
          : { type: "timer", id: s.timerId };
    const [next, fx] = step(s, e);
    s = next;
    all = [...all, ...fx];
  }
  return [s, all];
}
const types = (fx: MirrorEffect[]) => fx.map((f) => f.type);

describe("mirror print show", () => {
  it("stays on the show for the configured time, then cools down", () => {
    const [s, fx] = drive("thanks");
    expect(fx.filter((f) => f.type === "setTimer").pop()).toMatchObject({ ms: 45_000 });
    expect(step(s, { type: "timer", id: s.timerId, now: 45_000 })[0].phase).toBe("cooldown");
  });

  it("can be left early with the done button", () => {
    expect(step(drive("thanks")[0], { type: "done" })[0].phase).toBe("cooldown");
    expect(step(drive("reveal")[0], { type: "done" })[0].phase).toBe("reveal");
  });

  it("keeps the short farewell without printing", () => {
    const [, fx] = drive("thanks", buildMirrorConfig({ ...input, print: false, printShowSeconds: 45 }));
    expect(fx.filter((f) => f.type === "setTimer").pop()).toMatchObject({ ms: 6000 });
  });
});

describe("mirror show when nothing prints", () => {
  const silent = buildMirrorConfig({ ...input, print: false, printShowSeconds: 45, sessionVideo: true });
  const lastMs = (fx: MirrorEffect[]) => fx.filter((f) => f.type === "setTimer").pop();

  it("waits the QR farewell while a code is pending or ready, never the print time", () => {
    const [s] = drive("thanks", silent);
    expect(mirrorShowMs(s)).toBe(silent.thanksMs);
    expect(mirrorShowMs(step(s, { type: "shareState", share: "ready" })[0])).toBe(silent.thanksQrMs);
  });

  it("drops to the farewell when the printer refuses after the show began", () => {
    for (const reason of ["limit", "noPrinter"]) {
      const [s] = drive("thanks");
      const [next, fx] = step(s, { type: "printResult", session: s.session, ok: false, reason, now: 1000 });
      expect(lastMs(fx)).toMatchObject({ ms: config.thanksMs - 1000 });
      expect(mirrorPrints(next)).toBe(false);
    }
  });

  it("keeps the print time for a queued job that will print later", () => {
    const [s] = drive("thanks");
    const [next, fx] = step(s, { type: "printResult", session: s.session, ok: false, reason: "paperOut" });
    expect(fx).toEqual([]);
    expect(mirrorShowMs(next)).toBe(45_000);
  });

  it("prints nothing for zero copies", () => {
    const [s, fx] = drive("thanks", buildMirrorConfig({ ...input, copies: 0, printShowSeconds: 45 }));
    expect(types(fx)).not.toContain("print");
    expect(mirrorShowMs(s)).toBe(s.config.thanksMs);
  });
});

describe("mirror countdown setting", () => {
  const counted = (countdownSeconds: number) => buildMirrorConfig({ ...input, countdownSeconds }).plan.filter((s) => s.kind === "count").length;

  it("drives the countdown of the default script", () => {
    expect(counted(7)).toBe(7);
  });

  it("applies a change made between sessions to the next one", () => {
    const [waiting] = step(initialMirrorState(config), { type: "configChanged", config: buildMirrorConfig({ ...input, countdownSeconds: 1 }) });
    expect(waiting.config.plan.filter((s) => s.kind === "count")).toHaveLength(1);
  });
});

describe("mirror session video", () => {
  it("starts once with the first countdown and finishes after the last shot", () => {
    const [, fx] = drive("composing");
    expect(types(fx).filter((t) => t === "startSessionVideo")).toHaveLength(1);
    expect(types(fx).indexOf("finishSessionVideo")).toBeGreaterThan(types(fx).indexOf("capture"));
  });

  it("is cancelled by a reset or a camera error before the strip exists", () => {
    const [s] = drive("capturing");
    expect(types(step(s, { type: "reset" })[1])).toContain("cancelSessionVideo");
    expect(types(step(s, { type: "cameraStatus", ok: false })[1])).toContain("cancelSessionVideo");
  });

  it("is kept after the strip exists", () => {
    expect(types(step(drive("thanks")[0], { type: "reset" })[1])).not.toContain("cancelSessionVideo");
  });

  it("stores the recording flag and the clip", () => {
    const [s] = drive("capturing");
    expect(step(s, { type: "videoRecording", session: s.session, on: true })[0].videoRecording).toBe(true);
    const clip = { jobId: 1, mediaId: 2, kind: "video", width: 1, height: 1, uploadId: null };
    expect(step(drive("thanks")[0], { type: "videoReady", session: 1, clip })[0].sessionClip).toEqual(clip);
  });
});
