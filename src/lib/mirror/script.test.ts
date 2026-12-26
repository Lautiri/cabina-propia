import { describe, expect, it } from "vitest";
import { dictionaries } from "../booth/i18n";
import { buildPlan, DEFAULT_SCRIPT, MAX_STEPS, parseScriptJson, validateScript, type MirrorScript } from "./script";

const known = (k: string) => k in dictionaries.es;
const any = (_key: string) => true;
const paths = (s: unknown, isKnown = any) => validateScript(s, isKnown).map((i) => i.path);
const withShot = (extra: object[]): MirrorScript => ({ ...DEFAULT_SCRIPT, perShot: [...(extra as MirrorScript["perShot"]), { kind: "capture" }] });

describe("validateScript", () => {
  it("accepts the default script with the real dictionary (every key exists in es and en)", () => {
    expect(validateScript(DEFAULT_SCRIPT, known)).toEqual([]);
    expect(validateScript(DEFAULT_SCRIPT, (k) => k in dictionaries.en)).toEqual([]);
  });

  it("rejects non-objects and unknown versions", () => {
    expect(paths(null)).toEqual([""]);
    expect(paths([])).toEqual([""]);
    expect(paths({ ...DEFAULT_SCRIPT, version: 2 })).toEqual(["version"]);
  });

  it("rejects text keys that are not in the dictionary", () => {
    const s = { ...DEFAULT_SCRIPT, intro: [{ kind: "text", textKey: "nope", durationMs: 1000 }], poses: ["mirrorPose1", "ghost"] };
    expect(paths(s, known)).toEqual(["intro[0].textKey", "poses[1]"]);
  });

  it("requires exactly one enabled capture step per shot", () => {
    expect(paths({ ...DEFAULT_SCRIPT, perShot: [{ kind: "pose", durationMs: 1000 }] })).toEqual(["perShot"]);
    expect(paths({ ...DEFAULT_SCRIPT, perShot: [{ kind: "capture" }, { kind: "capture" }] })).toEqual(["perShot"]);
    expect(paths({ ...DEFAULT_SCRIPT, perShot: [{ kind: "capture", enabled: false }] })).toEqual(["perShot"]);
    expect(paths({ ...DEFAULT_SCRIPT, perShot: [{ kind: "capture", enabled: false }, { kind: "capture" }] })).toEqual([]);
  });

  it("keeps capture and pose steps out of the intro", () => {
    expect(paths({ ...DEFAULT_SCRIPT, intro: [{ kind: "capture" }, { kind: "pose", durationMs: 1000 }] })).toEqual(["intro[0]", "intro[1]"]);
  });

  it("bounds durations, countdown ranges and step counts", () => {
    expect(paths(withShot([{ kind: "text", textKey: "mirrorGreeting", durationMs: 50 }]))).toEqual(["perShot[0].durationMs"]);
    expect(paths(withShot([{ kind: "text", textKey: "mirrorGreeting", durationMs: 999_999 }]))).toEqual(["perShot[0].durationMs"]);
    expect(paths(withShot([{ kind: "countdown", from: 0, tickMs: 10 }]))).toEqual(["perShot[0].from", "perShot[0].tickMs"]);
    expect(paths(withShot([{ kind: "countdown", from: 3.5, tickMs: 1000 }]))).toEqual(["perShot[0].from"]);
    const many = Array.from({ length: MAX_STEPS + 1 }, () => ({ kind: "text", textKey: "mirrorGreeting", durationMs: 500 }));
    expect(paths({ ...DEFAULT_SCRIPT, intro: many })).toEqual(["intro"]);
  });

  it("rejects unknown sounds, step kinds and bad flags", () => {
    expect(paths(withShot([{ kind: "text", textKey: "mirrorGreeting", durationMs: 500, sound: "boom" }]))).toEqual(["perShot[0].sound"]);
    expect(paths(withShot([{ kind: "dance" }]))).toEqual(["perShot[0].kind"]);
    expect(paths(withShot([{ kind: "pose", durationMs: 500, enabled: "no" }]))).toEqual(["perShot[0].enabled"]);
    expect(paths({ ...DEFAULT_SCRIPT, intro: ["x"] })).toEqual(["intro[0]"]);
  });

  it("limits and type-checks the pose list", () => {
    expect(paths({ ...DEFAULT_SCRIPT, poses: Array.from({ length: 13 }, () => "mirrorPose1") })).toEqual(["poses"]);
    expect(paths({ ...DEFAULT_SCRIPT, poses: "mirrorPose1" })).toEqual(["poses"]);
    expect(paths({ ...DEFAULT_SCRIPT, poses: [5] })).toEqual(["poses[0]"]);
    expect(paths({ ...DEFAULT_SCRIPT, intro: undefined })).toEqual(["intro"]);
  });
});

describe("countdown length", () => {
  const counts = (script: MirrorScript, countdownSeconds: number) =>
    buildPlan(script, { shots: 1, posePrompts: false, countdownSeconds })
      .filter((s) => s.kind === "count")
      .map((s) => s.n);

  it("follows the countdown setting when the step has no from, as in the default script", () => {
    expect(validateScript(DEFAULT_SCRIPT, known)).toEqual([]);
    expect(counts(DEFAULT_SCRIPT, 5)).toEqual([5, 4, 3, 2, 1]);
  });

  it("keeps an explicit from", () => {
    expect(counts(withShot([{ kind: "countdown", from: 2, tickMs: 500 }]), 5)).toEqual([2, 1]);
  });

  it("counts nothing for a setting of 0 and still takes the photo", () => {
    const plan = buildPlan(DEFAULT_SCRIPT, { shots: 1, posePrompts: false, countdownSeconds: 0 });
    expect(plan.map((s) => s.kind)).toEqual(["text", "capture"]);
  });
});

describe("parseScriptJson", () => {
  it("parses a valid script", () => {
    const r = parseScriptJson(JSON.stringify(DEFAULT_SCRIPT), known);
    expect(r.ok).toBe(true);
  });

  it("reports broken JSON instead of throwing", () => {
    const r = parseScriptJson("{ nope", known);
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.issues[0].message).toMatch(/not valid JSON/);
  });

  it("returns the validation issues of well-formed but wrong JSON", () => {
    const r = parseScriptJson(JSON.stringify({ ...DEFAULT_SCRIPT, perShot: [] }), known);
    expect(r.ok).toBe(false);
  });
});

describe("buildPlan", () => {
  it("expands the intro once and the per-shot steps for every shot, with the countdown unrolled", () => {
    const plan = buildPlan(DEFAULT_SCRIPT, { shots: 2, posePrompts: true });
    expect(plan.map((s) => s.kind)).toEqual([
      "text",
      ...["pose", "count", "count", "count", "capture"],
      ...["pose", "count", "count", "count", "capture"],
    ]);
    expect(plan.filter((s) => s.kind === "count").map((s) => s.n)).toEqual([3, 2, 1, 3, 2, 1]);
    expect(plan.filter((s) => s.kind === "capture").map((s) => s.shot)).toEqual([0, 1]);
    expect(plan[0].shot).toBe(-1);
  });

  it("cycles the pose prompts across the shots", () => {
    const script = { ...DEFAULT_SCRIPT, poses: ["mirrorPose1", "mirrorPose2"] };
    const poses = buildPlan(script, { shots: 3, posePrompts: true }).filter((s) => s.kind === "pose").map((s) => s.textKey);
    expect(poses).toEqual(["mirrorPose1", "mirrorPose2", "mirrorPose1"]);
  });

  it("drops pose steps when prompts are off or no poses are defined", () => {
    expect(buildPlan(DEFAULT_SCRIPT, { shots: 2, posePrompts: false }).some((s) => s.kind === "pose")).toBe(false);
    expect(buildPlan({ ...DEFAULT_SCRIPT, poses: [] }, { shots: 2, posePrompts: true }).some((s) => s.kind === "pose")).toBe(false);
  });

  it("skips disabled steps and carries durations and sounds", () => {
    const script: MirrorScript = {
      ...DEFAULT_SCRIPT,
      intro: [{ kind: "text", textKey: "mirrorGreeting", durationMs: 1234, sound: "chime", enabled: false }],
      perShot: [{ kind: "countdown", from: 2, tickMs: 700, sound: "tick" }, { kind: "capture", sound: "shutter" }],
    };
    const plan = buildPlan(script, { shots: 1, posePrompts: true });
    expect(plan).toEqual([
      { kind: "count", textKey: null, n: 2, ms: 700, sound: "tick", shot: 0 },
      { kind: "count", textKey: null, n: 1, ms: 700, sound: "tick", shot: 0 },
      { kind: "capture", textKey: null, n: null, ms: 0, sound: "shutter", shot: 0 },
    ]);
  });
});

describe("a stored copy of the old default script", () => {
  // As the database returns it: keys reordered, and a step toggled off and on again.
  const old = {
    poses: DEFAULT_SCRIPT.poses,
    version: 1,
    intro: [{ durationMs: 2500, sound: "chime", textKey: "mirrorGreeting", kind: "text", enabled: true }],
    perShot: [
      { durationMs: 2000, kind: "pose", sound: "whoosh" },
      { tickMs: 1000, from: 3, kind: "countdown", sound: "tick" },
      { kind: "capture", sound: "shutter" },
    ],
  };

  it("follows the countdown setting like the current default", async () => {
    const { resolveScript } = await import("./api");
    expect(resolveScript(old)).toBe(DEFAULT_SCRIPT);
  });

  it("is left alone once the operator changed anything", async () => {
    const { resolveScript } = await import("./api");
    const edited = { ...old, poses: ["mirrorPose1"] };
    expect(resolveScript(edited)).toBe(edited);
  });
});

describe("resolveScript", () => {
  it("uses a valid stored script and falls back to the default for anything else", async () => {
    const { resolveScript } = await import("./api");
    const custom: MirrorScript = { ...DEFAULT_SCRIPT, poses: ["mirrorPose1"] };
    expect(resolveScript(custom)).toBe(custom);
    expect(resolveScript(null)).toBe(DEFAULT_SCRIPT);
    expect(resolveScript({ ...custom, perShot: [] })).toBe(DEFAULT_SCRIPT);
    expect(resolveScript("not even an object")).toBe(DEFAULT_SCRIPT);
    expect(resolveScript({ ...custom, poses: ["deletedKey"] })).toBe(DEFAULT_SCRIPT);
  });
});
