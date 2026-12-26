/**
 * Magic-mirror guest flow as a pure reducer: `reduce(state, event) -> [state, effects]`.
 * Same shape as the booth machine (src/lib/booth/machine.ts) and it reuses its building blocks
 * (`PrintWarning`, `ErrorKind`, `ShareHold`), but the flow is different: no touch, a trigger starts
 * a data-driven script, and a cooldown follows every session.
 *
 * Time never enters the reducer on its own: the machine asks for one timer at a time
 * (`setTimer`) and gets `timer` back with the same id. Stale ids and stale async results are ignored.
 */
import type { ErrorKind, PrintWarning, ShareHold } from "../booth/machine";
import { clipKindOf, type ClipKind, type ClipPhase, type ClipResult, type Experience } from "../media/clip";
import { buildPlan, type MirrorScript, type PlanStep, type SoundCue } from "./script";

export type { ErrorKind, PrintWarning, ShareHold };

export interface MirrorConfig {
  plan: PlanStep[];
  /** Photos taken per session (the plan holds this many `capture` steps). */
  shots: number;
  /** Photos the layout needs; extra shots are dropped when composing. */
  slots: number;
  revealMs: number;
  thanksMs: number;
  /** Thanks duration while a share QR is pending or on screen. */
  thanksQrMs: number;
  /** Triggers are ignored this long after a session. */
  cooldownMs: number;
  /** How long an error message stays before the mirror returns to attract. */
  errorMs: number;
  print: boolean;
  copies: number;
  /** Anything but `strip` replaces the photo shots with one clip. */
  experience: Experience;
  videoSeconds: number;
  /** Length of the print show that replaces the farewell; null when nothing prints. */
  showMs: number | null;
  /** Record what happens between photos (photo strip only). */
  sessionVideo: boolean;
}

export const REVEAL_MS = 4_000;
export const THANKS_MS = 6_000;
export const THANKS_QR_MS = 25_000;
export const ERROR_MS = 5_000;

export interface MirrorConfigInput {
  script: MirrorScript;
  shotsPerSession: number;
  slots: number;
  posePrompts: boolean;
  countdownSeconds?: number;
  cooldownSeconds: number;
  print: boolean;
  copies: number;
  experience?: Experience;
  videoSeconds?: number;
  printShowSeconds?: number;
  sessionVideo?: boolean;
}

export function buildMirrorConfig(i: MirrorConfigInput): MirrorConfig {
  const shots = Math.max(i.shotsPerSession, i.slots);
  return {
    plan: buildPlan(i.script, { shots, posePrompts: i.posePrompts, countdownSeconds: i.countdownSeconds }),
    shots,
    slots: i.slots,
    revealMs: REVEAL_MS,
    thanksMs: THANKS_MS,
    thanksQrMs: THANKS_QR_MS,
    cooldownMs: i.cooldownSeconds * 1000,
    errorMs: ERROR_MS,
    print: i.print && i.copies > 0,
    copies: i.copies,
    experience: i.experience ?? "strip",
    videoSeconds: i.videoSeconds ?? 10,
    showMs: i.print && i.copies > 0 && (i.experience ?? "strip") === "strip" && i.printShowSeconds !== undefined ? i.printShowSeconds * 1000 : null,
    sessionVideo: (i.sessionVideo ?? false) && (i.experience ?? "strip") === "strip",
  };
}

export type MirrorPhase = "attract" | "script" | "capturing" | "recording" | "processing" | "composing" | "reveal" | "thanks" | "cooldown" | "error";

export interface MirrorState {
  phase: MirrorPhase;
  config: MirrorConfig;
  /** Bumped on trigger and reset; async results from older sessions are dropped. */
  session: number;
  cameraOk: boolean;
  /** Index into `config.plan` of the step on screen. */
  stepIndex: number;
  captureIds: number[];
  compositionId: number | null;
  error: ErrorKind | null;
  printWarning: PrintWarning | null;
  share: ShareHold;
  clipProgress: number;
  /** The finished clip shown in the reveal and keyed by the thanks QR. */
  clip: ClipResult | null;
  videoRecording: boolean;
  /** The encoded session video, shown in the print show once ready. */
  sessionClip: ClipResult | null;
  /** A take was requested for this session (it starts with the first countdown). */
  videoRequested: boolean;
  /** Id of the only timer allowed to move the machine. */
  timerId: number;
  phaseSince: number;
}

export type MirrorEvent = { now: number } & (
  | { type: "trigger" }
  | { type: "timer"; id: number }
  | { type: "reset" }
  /** Leaves the print show before its time is up. */
  | { type: "done" }
  | { type: "videoRecording"; session: number; on: boolean }
  | { type: "videoReady"; session: number; clip: ClipResult }
  | { type: "cameraStatus"; ok: boolean }
  | { type: "configChanged"; config: MirrorConfig }
  | { type: "shareState"; share: ShareHold }
  | { type: "captureDone"; session: number; captureId: number }
  | { type: "captureFailed"; session: number }
  | { type: "composeDone"; session: number; compositionId: number }
  | { type: "composeFailed"; session: number }
  | { type: "clipProgress"; session: number; phase: ClipPhase; percent: number }
  | { type: "clipDone"; session: number; clip: ClipResult }
  | { type: "clipFailed"; session: number }
  | { type: "printResult"; session: number; ok: true }
  | { type: "printResult"; session: number; ok: false; reason: PrintWarning }
);

export type MirrorEffect =
  | { type: "setTimer"; id: number; ms: number }
  | { type: "clearTimer" }
  | { type: "capture"; shot: number; session: number }
  | { type: "recordClip"; kind: ClipKind; seconds: number; session: number }
  | { type: "compose"; captureIds: number[]; session: number }
  | { type: "print"; compositionId: number; copies: number; session: number }
  | { type: "sound"; cue: SoundCue }
  | { type: "startSessionVideo"; session: number }
  | { type: "finishSessionVideo" }
  | { type: "cancelSessionVideo" }
  /** The guest keeps the take: only then may it be uploaded. */
  | { type: "acceptSessionVideo" };

type Result = [MirrorState, MirrorEffect[]];

const NONE: MirrorEffect[] = [];
const stay = (s: MirrorState): Result => [s, NONE];

export function initialMirrorState(config: MirrorConfig, now = 0): MirrorState {
  return {
    phase: "attract",
    config,
    session: 0,
    cameraOk: true,
    stepIndex: 0,
    captureIds: [],
    compositionId: null,
    error: null,
    printWarning: null,
    share: "off",
    clipProgress: 0,
    clip: null,
    videoRecording: false,
    sessionClip: null,
    videoRequested: false,
    timerId: 0,
    phaseSince: now,
  };
}

/** Phases where leaving means nobody will take the session home. */
const DISCARDABLE: MirrorPhase[] = ["script", "capturing", "composing", "error"];

function toAttract(s: MirrorState, now: number, bumpSession: boolean): Result {
  const effects: MirrorEffect[] = [{ type: "clearTimer" }];
  // The error screen already discarded its take.
  if (s.videoRequested && s.phase !== "error" && DISCARDABLE.includes(s.phase)) effects.push({ type: "cancelSessionVideo" });
  return [
    { ...initialMirrorState(s.config, now), session: s.session + (bumpSession ? 1 : 0), cameraOk: s.cameraOk, timerId: s.timerId + 1 },
    effects,
  ];
}

function withTimer(s: MirrorState, ms: number, effects: MirrorEffect[] = []): Result {
  const id = s.timerId + 1;
  return [{ ...s, timerId: id }, [...effects, { type: "setTimer", id, ms }]];
}

const soundFx = (cue: SoundCue | null): MirrorEffect[] => (cue ? [{ type: "sound", cue }] : NONE);

function enterError(s: MirrorState, kind: ErrorKind, now: number): Result {
  const next: MirrorState = { ...s, phase: "error", error: kind, videoRecording: false, sessionClip: null, phaseSince: now };
  const effects: MirrorEffect[] = [{ type: "clearTimer" }];
  if (s.videoRequested) effects.push({ type: "cancelSessionVideo" });
  return withTimer(next, s.config.errorMs, effects);
}

/** Moves to plan step `index`, or to composing when the plan is exhausted. */
function advance(s: MirrorState, index: number, now: number): Result {
  const step = s.config.plan[index];
  if (!step) {
    const effects: MirrorEffect[] = [{ type: "clearTimer" }, { type: "compose", captureIds: s.captureIds.slice(0, s.config.slots), session: s.session }];
    if (s.videoRequested) effects.push({ type: "finishSessionVideo" });
    return [{ ...s, phase: "composing", stepIndex: index, videoRecording: false, phaseSince: now, timerId: s.timerId + 1 }, effects];
  }
  // The take begins with the first countdown (or the first photo when the script has none).
  if (s.config.sessionVideo && !s.videoRequested && (step.kind === "count" || step.kind === "capture")) {
    const [next, effects] = advance({ ...s, videoRequested: true }, index, now);
    return [next, [{ type: "startSessionVideo", session: s.session }, ...effects]];
  }
  const clipKind = step.kind === "capture" ? clipKindOf(s.config.experience) : null;
  if (step.kind === "capture" && clipKind) {
    // The plan's countdown just ended: record one clip instead of the photo shots.
    return [
      { ...s, phase: "recording", stepIndex: index, clipProgress: 0, clip: null, phaseSince: now, timerId: s.timerId + 1 },
      [{ type: "clearTimer" }, ...soundFx(step.sound), { type: "recordClip", kind: clipKind, seconds: s.config.videoSeconds, session: s.session }],
    ];
  }
  if (step.kind === "capture") {
    return [
      { ...s, phase: "capturing", stepIndex: index, phaseSince: now, timerId: s.timerId + 1 },
      [{ type: "clearTimer" }, ...soundFx(step.sound), { type: "capture", shot: step.shot, session: s.session }],
    ];
  }
  return withTimer({ ...s, phase: "script", stepIndex: index, phaseSince: now }, step.ms, soundFx(step.sound));
}

/** A print show was configured and the printer has not refused the job. */
export function mirrorPrints(s: MirrorState): boolean {
  return s.config.showMs !== null && s.printWarning !== "limit" && s.printWarning !== "noPrinter";
}

/** How long thanks stays up: the print time, or the farewell when nothing prints. */
export function mirrorShowMs(s: MirrorState): number {
  if (s.config.showMs !== null && mirrorPrints(s)) return s.config.showMs;
  return s.share === "pending" || s.share === "ready" ? s.config.thanksQrMs : s.config.thanksMs;
}

function enterCooldown(s: MirrorState, now: number): Result {
  if (s.config.cooldownMs <= 0) return toAttract(s, now, false);
  return withTimer({ ...s, phase: "cooldown", phaseSince: now }, s.config.cooldownMs);
}

export function reduceMirror(s: MirrorState, e: MirrorEvent): Result {
  switch (e.type) {
    case "reset":
      return toAttract(s, e.now, true);

    case "configChanged":
      return s.phase === "attract" ? stay({ ...s, config: e.config }) : stay(s);

    case "cameraStatus": {
      if (e.ok === s.cameraOk) return stay(s);
      const next = { ...s, cameraOk: e.ok };
      if (!e.ok && (s.phase === "script" || s.phase === "capturing" || s.phase === "recording")) return enterError(next, "camera", e.now);
      return stay(next);
    }

    case "shareState":
      return s.phase === "thanks" ? stay({ ...s, share: e.share }) : stay(s);

    case "done":
      return s.phase === "thanks" ? enterCooldown(s, e.now) : stay(s);

    case "videoRecording":
      if (e.session !== s.session || s.phase === "attract" || e.on === s.videoRecording) return stay(s);
      return stay({ ...s, videoRecording: e.on });

    case "videoReady":
      if (e.session !== s.session || s.phase === "attract") return stay(s);
      return stay({ ...s, sessionClip: e.clip });

    case "trigger": {
      // Only a waiting mirror reacts: a trigger mid-session, during the cooldown or without a camera is dropped.
      if (s.phase !== "attract" || !s.cameraOk || s.config.plan.length === 0) return stay(s);
      const started: MirrorState = {
        ...s,
        session: s.session + 1,
        captureIds: [],
        compositionId: null,
        error: null,
        printWarning: null,
        share: "off",
        clipProgress: 0,
        clip: null,
        videoRecording: false,
        sessionClip: null,
        videoRequested: false,
      };
      return advance(started, 0, e.now);
    }

    case "timer": {
      if (e.id !== s.timerId) return stay(s);
      switch (s.phase) {
        case "script":
          return advance(s, s.stepIndex + 1, e.now);
        case "reveal":
          return withTimer({ ...s, phase: "thanks", phaseSince: e.now }, mirrorShowMs(s));
        case "thanks": {
          // The QR may have started to upload after the timer was armed: wait out the longer hold.
          const left = mirrorShowMs(s) - (e.now - s.phaseSince);
          return left > 0 ? withTimer(s, left) : enterCooldown(s, e.now);
        }
        case "cooldown":
          return toAttract(s, e.now, false);
        case "error":
          return toAttract(s, e.now, false);
        default:
          return stay(s);
      }
    }

    case "captureDone": {
      if (s.phase !== "capturing" || e.session !== s.session) return stay(s);
      return advance({ ...s, captureIds: [...s.captureIds, e.captureId] }, s.stepIndex + 1, e.now);
    }

    case "captureFailed":
      if (s.phase !== "capturing" || e.session !== s.session) return stay(s);
      return enterError(s, "camera", e.now);

    case "composeDone": {
      if (s.phase !== "composing" || e.session !== s.session) return stay(s);
      const next: MirrorState = { ...s, phase: "reveal", compositionId: e.compositionId, phaseSince: e.now };
      const fx: MirrorEffect[] = s.config.print
        ? [{ type: "print", compositionId: e.compositionId, copies: s.config.copies, session: s.session }]
        : [];
      if (s.videoRequested) fx.push({ type: "acceptSessionVideo" });
      return withTimer(next, s.config.revealMs, [...fx, { type: "sound", cue: "success" }]);
    }

    case "composeFailed":
      if (s.phase !== "composing" || e.session !== s.session) return stay(s);
      return enterError(s, "compose", e.now);

    case "clipProgress": {
      if ((s.phase !== "recording" && s.phase !== "processing") || e.session !== s.session) return stay(s);
      if (e.phase === "recording" && s.phase === "processing") return stay(s); // late push of the earlier phase
      const phase: MirrorPhase = e.phase === "processing" ? "processing" : "recording";
      if (phase === s.phase && e.percent === s.clipProgress) return stay(s);
      return stay({ ...s, phase, clipProgress: e.percent });
    }

    case "clipDone": {
      if ((s.phase !== "recording" && s.phase !== "processing") || e.session !== s.session) return stay(s);
      const next: MirrorState = { ...s, phase: "reveal", clip: e.clip, clipProgress: 100, phaseSince: e.now };
      return withTimer(next, s.config.revealMs, [{ type: "sound", cue: "success" }]);
    }

    case "clipFailed":
      if ((s.phase !== "recording" && s.phase !== "processing") || e.session !== s.session) return stay(s);
      return enterError(s, "clip", e.now);

    case "printResult":
      // The photo is already saved: a printer problem is a note on the thanks screen, never a stop.
    {
      if ((s.phase !== "reveal" && s.phase !== "thanks") || e.session !== s.session) return stay(s);
      const next: MirrorState = { ...s, printWarning: e.ok ? null : e.reason };
      // A refusal during the show shortens it: the armed print-time timer must be replaced.
      if (s.phase !== "thanks" || mirrorShowMs(next) >= mirrorShowMs(s)) return stay(next);
      return withTimer(next, Math.max(0, mirrorShowMs(next) - (e.now - s.phaseSince)));
    }
  }
}
