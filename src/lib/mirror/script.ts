/**
 * The guest "script" is data: an ordered list of steps with i18n keys, durations and optional sound cues,
 * so new experiences need no recompile. `intro` runs once, `perShot` repeats for every photo.
 */

export const SOUND_CUES = ["chime", "tick", "shutter", "whoosh", "success"] as const;
export type SoundCue = (typeof SOUND_CUES)[number];

interface StepBase {
  /** `false` skips the step without deleting it (the operator's per-step toggle). */
  enabled?: boolean;
  sound?: SoundCue;
}

export type ScriptStep =
  /** Shows `textKey` for `durationMs`. */
  | (StepBase & { kind: "text"; textKey: string; durationMs: number })
  /** Shows the pose prompt of the current shot; skipped when pose prompts are off or there are none. */
  | (StepBase & { kind: "pose"; durationMs: number })
  /** Counts `from`..1 (the countdown setting when absent), one number every `tickMs`; `sound` plays on each. */
  | (StepBase & { kind: "countdown"; from?: number; tickMs: number })
  /** Takes the photo (shutter flash). */
  | (StepBase & { kind: "capture" });

export interface MirrorScript {
  version: 1;
  intro: ScriptStep[];
  perShot: ScriptStep[];
  /** i18n keys of the pose prompts, cycled across the shots. */
  poses: string[];
}

export const MAX_STEPS = 24;
export const MAX_POSES = 12;
export const MIN_STEP_MS = 200;
export const MAX_STEP_MS = 30_000;

export const DEFAULT_SCRIPT: MirrorScript = {
  version: 1,
  intro: [{ kind: "text", textKey: "mirrorGreeting", durationMs: 2500, sound: "chime" }],
  perShot: [
    { kind: "pose", durationMs: 2000, sound: "whoosh" },
    { kind: "countdown", tickMs: 1000, sound: "tick" },
    { kind: "capture", sound: "shutter" },
  ],
  poses: ["mirrorPose1", "mirrorPose2", "mirrorPose3", "mirrorPose4"],
};

export interface ScriptIssue {
  path: string;
  message: string;
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const intIn = (v: unknown, min: number, max: number) => typeof v === "number" && Number.isInteger(v) && v >= min && v <= max;

/**
 * Structural validation. `isKnownKey` checks text keys against the dictionary (pass `() => true` to skip).
 * Returns every problem found; an empty list means the script is safe to run.
 */
export function validateScript(input: unknown, isKnownKey: (key: string) => boolean): ScriptIssue[] {
  const issues: ScriptIssue[] = [];
  const bad = (path: string, message: string) => issues.push({ path, message });
  if (!isObj(input)) return [{ path: "", message: "script must be an object" }];
  if (input.version !== 1) bad("version", "unsupported script version");

  const checkKey = (path: string, key: unknown) => {
    if (typeof key !== "string" || !isKnownKey(key)) bad(path, "unknown text key");
  };
  const checkSteps = (name: "intro" | "perShot", steps: unknown) => {
    if (!Array.isArray(steps)) return bad(name, "must be a list of steps");
    if (steps.length > MAX_STEPS) bad(name, `at most ${MAX_STEPS} steps`);
    steps.forEach((s, i) => {
      const p = `${name}[${i}]`;
      if (!isObj(s)) return bad(p, "step must be an object");
      if (s.enabled !== undefined && typeof s.enabled !== "boolean") bad(`${p}.enabled`, "must be true or false");
      if (s.sound !== undefined && !(SOUND_CUES as readonly unknown[]).includes(s.sound)) bad(`${p}.sound`, "unknown sound");
      switch (s.kind) {
        case "text":
          checkKey(`${p}.textKey`, s.textKey);
          if (!intIn(s.durationMs, MIN_STEP_MS, MAX_STEP_MS)) bad(`${p}.durationMs`, `must be between ${MIN_STEP_MS} and ${MAX_STEP_MS}`);
          break;
        case "pose":
          if (name === "intro") bad(p, "pose steps belong in perShot");
          if (!intIn(s.durationMs, MIN_STEP_MS, MAX_STEP_MS)) bad(`${p}.durationMs`, `must be between ${MIN_STEP_MS} and ${MAX_STEP_MS}`);
          break;
        case "countdown":
          if (s.from !== undefined && !intIn(s.from, 1, 10)) bad(`${p}.from`, "must be between 1 and 10");
          if (!intIn(s.tickMs, 300, 3000)) bad(`${p}.tickMs`, "must be between 300 and 3000");
          break;
        case "capture":
          if (name === "intro") bad(p, "capture steps belong in perShot");
          break;
        default:
          bad(`${p}.kind`, "unknown step kind");
      }
    });
  };
  checkSteps("intro", input.intro);
  checkSteps("perShot", input.perShot);

  if (Array.isArray(input.perShot)) {
    const captures = input.perShot.filter((s) => isObj(s) && s.kind === "capture" && s.enabled !== false).length;
    if (captures !== 1) bad("perShot", "needs exactly one enabled capture step");
  }

  if (!Array.isArray(input.poses)) bad("poses", "must be a list of text keys");
  else {
    if (input.poses.length > MAX_POSES) bad("poses", `at most ${MAX_POSES} poses`);
    input.poses.forEach((k, i) => checkKey(`poses[${i}]`, k));
  }
  return issues;
}

export type ParsedScript = { ok: true; script: MirrorScript } | { ok: false; issues: ScriptIssue[] };

/** Text from the operator's editor (or storage) to a validated script. */
export function parseScriptJson(text: string, isKnownKey: (key: string) => boolean): ParsedScript {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch (e) {
    return { ok: false, issues: [{ path: "", message: `not valid JSON: ${e instanceof Error ? e.message : String(e)}` }] };
  }
  const issues = validateScript(raw, isKnownKey);
  return issues.length === 0 ? { ok: true, script: raw as MirrorScript } : { ok: false, issues };
}

/** One executable step of the flattened plan. */
export interface PlanStep {
  kind: "text" | "pose" | "count" | "capture";
  textKey: string | null;
  /** The number shown by a `count` step. */
  n: number | null;
  /** How long the step stays on screen; 0 for `capture` (it ends when the photo is saved). */
  ms: number;
  sound: SoundCue | null;
  /** 0-based shot this step belongs to; -1 for the intro. */
  shot: number;
}

export interface PlanOptions {
  shots: number;
  posePrompts: boolean;
  /** The effective countdown setting, for countdown steps without a `from`; 0 counts nothing. */
  countdownSeconds?: number;
}

/** Expands the script for `shots` photos: disabled steps dropped, countdowns unrolled, poses cycled. */
export function buildPlan(script: MirrorScript, { shots, posePrompts, countdownSeconds = 3 }: PlanOptions): PlanStep[] {
  const plan: PlanStep[] = [];
  const emit = (steps: ScriptStep[], shot: number) => {
    for (const s of steps) {
      if (s.enabled === false) continue;
      const sound = s.sound ?? null;
      switch (s.kind) {
        case "text":
          plan.push({ kind: "text", textKey: s.textKey, n: null, ms: s.durationMs, sound, shot });
          break;
        case "pose": {
          if (!posePrompts || script.poses.length === 0 || shot < 0) break;
          plan.push({ kind: "pose", textKey: script.poses[shot % script.poses.length], n: null, ms: s.durationMs, sound, shot });
          break;
        }
        case "countdown":
          for (let n = s.from ?? countdownSeconds; n >= 1; n--) plan.push({ kind: "count", textKey: null, n, ms: s.tickMs, sound, shot });
          break;
        case "capture":
          plan.push({ kind: "capture", textKey: null, n: null, ms: 0, sound, shot });
          break;
      }
    }
  };
  emit(script.intro, -1);
  for (let i = 0; i < shots; i++) emit(script.perShot, i);
  return plan;
}
