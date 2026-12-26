/**
 * Guest flow as a pure reducer: `reduce(state, event) -> [state, effects]`.
 * No timers, no IO, no React. A thin controller (see controller.ts) executes the
 * effects and feeds results back as events, so every rule here is unit-testable.
 */

import { clipKindOf, type ClipKind, type ClipPhase, type ClipResult, type Experience } from "../media/clip";

export interface MachineConfig {
  countdownSeconds: number;
  /** Photos taken per session; never fewer than `slots`. */
  shots: number;
  /** Photos the chosen layout needs. */
  slots: number;
  delayBetweenShotsMs: number;
  maxRetakes: number;
  inactivityMs: number;
  thanksMs: number;
  /** Thanks duration while a share QR is pending or on screen, so the guest has time to scan it. */
  thanksQrMs: number;
  copies: number;
  /** What the guest takes home; anything but `strip` records a clip instead of taking photos. */
  experience: Experience;
  /** Length of the video experience. */
  videoSeconds: number;
  /** How long the photos are shown while the strip prints. */
  printShowMs: number;
  /** Record what happens between photos (photo strip only). */
  sessionVideo: boolean;
}

export interface MachineConfigInput {
  countdownSeconds: number;
  shotsPerSession: number;
  delayBetweenShotsMs: number;
  maxRetakes: number;
  inactivityTimeoutSeconds: number;
  copies: number;
  experience?: Experience;
  videoSeconds?: number;
  printShowSeconds?: number;
  sessionVideo?: boolean;
}

export const THANKS_MS = 8_000;
export const THANKS_QR_MS = 25_000;

export function buildMachineConfig(s: MachineConfigInput, slots: number): MachineConfig {
  return {
    countdownSeconds: s.countdownSeconds,
    shots: Math.max(s.shotsPerSession, slots),
    slots,
    delayBetweenShotsMs: s.delayBetweenShotsMs,
    maxRetakes: s.maxRetakes,
    inactivityMs: s.inactivityTimeoutSeconds * 1000,
    thanksMs: THANKS_MS,
    thanksQrMs: THANKS_QR_MS,
    copies: s.copies,
    experience: s.experience ?? "strip",
    videoSeconds: s.videoSeconds ?? 10,
    printShowMs: (s.printShowSeconds ?? 45) * 1000,
    sessionVideo: (s.sessionVideo ?? false) && (s.experience ?? "strip") === "strip",
  };
}

export type Phase =
  | "idle"
  | "countdown"
  | "capturing"
  | "recording"
  | "processing"
  | "clipReview"
  | "reviewing"
  | "selecting"
  | "composing"
  | "printing"
  | "thanks"
  | "error";

export type ErrorKind = "camera" | "compose" | "clip";
export type PrintWarning = "paperOut" | "other" | "limit" | "noPrinter";
/** Mirror of the Thanks-screen QR state (see shareQr.ts); only decides how long thanks stays up. */
export type ShareHold = "off" | "pending" | "ready" | "offline";

export interface BoothState {
  phase: Phase;
  config: MachineConfig;
  /** Bumped on start and reset; async results from older sessions are dropped. */
  session: number;
  cameraOk: boolean;
  shotIndex: number;
  countdownLeft: number;
  captureIds: number[];
  selected: number[];
  retakesUsed: number;
  compositionId: number | null;
  error: ErrorKind | null;
  printWarning: PrintWarning | null;
  share: ShareHold;
  /** 0-100 progress of the clip being recorded or encoded. */
  clipProgress: number;
  /** The finished clip, while the guest reviews it and on the thanks screen. */
  clip: ClipResult | null;
  /** The session video is being recorded right now (drives the chip). */
  videoRecording: boolean;
  /** The encoded session video, shown in the print show once ready. */
  sessionClip: ClipResult | null;
  lastActivityAt: number;
  phaseSince: number;
}

export type BoothEvent = { now: number } & (
  | { type: "start" }
  /** The operator's space bar: whatever moves the session forward from here. */
  | { type: "advance" }
  | { type: "countdownTick" }
  | { type: "tick" }
  | { type: "touch" }
  | { type: "reset" }
  /** Leaves the final screen before its time is up. */
  | { type: "done" }
  | { type: "videoRecording"; session: number; on: boolean }
  | { type: "videoReady"; session: number; clip: ClipResult }
  | { type: "retake" }
  | { type: "accept" }
  | { type: "toggle"; captureId: number }
  | { type: "confirmSelection" }
  | { type: "retry" }
  | { type: "cameraStatus"; ok: boolean }
  | { type: "configChanged"; config: MachineConfig }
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

export type Effect =
  /** After `leadMs`, send `countdownTick` once a second until the phase changes. */
  | { type: "startCountdown"; leadMs: number }
  | { type: "capture"; shot: number; session: number }
  | { type: "compose"; captureIds: number[]; session: number }
  | { type: "print"; compositionId: number; copies: number; session: number }
  | { type: "recordClip"; kind: ClipKind; seconds: number; session: number }
  | { type: "startSessionVideo"; session: number }
  | { type: "finishSessionVideo" }
  | { type: "cancelSessionVideo" }
  /** The guest keeps the take: only then may it be uploaded. */
  | { type: "acceptSessionVideo" }
  | { type: "cancelTimers" };

const NONE: Effect[] = [];

/** False when no print will ever come out, so the guest must not be told one is on its way. */
export function willPrint(s: { config: { copies: number }; printWarning: PrintWarning | null }): boolean {
  return s.config.copies > 0 && s.printWarning !== "limit" && s.printWarning !== "noPrinter";
}

const holdsShare = (share: ShareHold): boolean => share === "pending" || share === "ready";

/** How long the print show stays up: the print time, or the farewell when nothing prints. */
export function showDurationMs(s: BoothState): number {
  if (willPrint(s)) return s.config.printShowMs;
  return holdsShare(s.share) ? s.config.thanksQrMs : s.config.thanksMs;
}

export function initialState(config: MachineConfig, now = 0): BoothState {
  return {
    phase: "idle",
    config,
    session: 0,
    cameraOk: true,
    shotIndex: 0,
    countdownLeft: 0,
    captureIds: [],
    selected: [],
    retakesUsed: 0,
    compositionId: null,
    error: null,
    printWarning: null,
    share: "off",
    clipProgress: 0,
    clip: null,
    videoRecording: false,
    sessionClip: null,
    lastActivityAt: now,
    phaseSince: now,
  };
}

type Result = [BoothState, Effect[]];

const stay = (s: BoothState): Result => [s, NONE];

/** Phases where leaving means nobody will take the session home. */
const DISCARDABLE: Phase[] = ["countdown", "capturing", "reviewing", "selecting", "composing", "error"];

function toIdle(s: BoothState, now: number): Result {
  const effects: Effect[] = [{ type: "cancelTimers" }];
  if (s.config.sessionVideo && DISCARDABLE.includes(s.phase)) effects.push({ type: "cancelSessionVideo" });
  return [{ ...initialState(s.config, now), session: s.session + 1, cameraOk: s.cameraOk }, effects];
}

/** Starts a countdown and, with it, a fresh take of the session video. */
function beginShooting(s: BoothState, now: number, patch: Partial<BoothState>): Result {
  const [next, effects] = enterCountdown(s, now, 0, { ...patch, videoRecording: false, sessionClip: null });
  return [next, next.config.sessionVideo ? [{ type: "startSessionVideo", session: next.session }, ...effects] : effects];
}

function enterCountdown(s: BoothState, now: number, leadMs: number, patch: Partial<BoothState> = {}): Result {
  return [
    {
      ...s,
      ...patch,
      phase: "countdown",
      countdownLeft: s.config.countdownSeconds,
      lastActivityAt: now,
      phaseSince: now,
    },
    [{ type: "startCountdown", leadMs }],
  ];
}

function enterError(s: BoothState, kind: ErrorKind, now: number): Result {
  const effects: Effect[] = [{ type: "cancelTimers" }];
  // A compose error is retried with the same photos, so their video stays.
  const discard = s.config.sessionVideo && kind === "camera";
  if (discard) effects.push({ type: "cancelSessionVideo" });
  const video = discard ? { videoRecording: false, sessionClip: null } : {};
  return [{ ...s, ...video, phase: "error", error: kind, lastActivityAt: now, phaseSince: now }, effects];
}

function startCompose(s: BoothState, ids: number[], now: number): Result {
  return [
    { ...s, phase: "composing", selected: ids, lastActivityAt: now, phaseSince: now },
    [{ type: "compose", captureIds: ids, session: s.session }],
  ];
}

const INTERACTIVE: Phase[] = ["reviewing", "clipReview", "selecting", "error"];

export function reduce(s: BoothState, e: BoothEvent): Result {
  switch (e.type) {
    case "reset":
      return toIdle(s, e.now);

    case "configChanged":
      return s.phase === "idle" ? stay({ ...s, config: e.config }) : stay(s);

    case "cameraStatus": {
      if (e.ok === s.cameraOk) return stay(s);
      const next = { ...s, cameraOk: e.ok };
      if (!e.ok && (s.phase === "countdown" || s.phase === "capturing" || s.phase === "recording")) {
        return enterError(next, "camera", e.now);
      }
      return stay(next);
    }

    case "shareState":
      return s.phase === "thanks" || s.phase === "printing" ? stay({ ...s, share: e.share }) : stay(s);

    case "done":
      return s.phase === "thanks" || s.phase === "printing" ? toIdle(s, e.now) : stay(s);

    case "videoRecording":
      if (e.session !== s.session || s.phase === "idle" || e.on === s.videoRecording) return stay(s);
      return stay({ ...s, videoRecording: e.on });

    case "videoReady":
      if (e.session !== s.session || s.phase === "idle") return stay(s);
      return stay({ ...s, sessionClip: e.clip });

    case "touch":
      return s.phase === "idle" ? stay(s) : stay({ ...s, lastActivityAt: e.now });

    case "tick": {
      // The show has its own duration: inactivity never cuts it.
      if (s.phase === "printing" && e.now - s.phaseSince >= showDurationMs(s)) return toIdle(s, e.now);
      if (s.phase === "thanks") {
        if (e.now - s.phaseSince >= (holdsShare(s.share) ? s.config.thanksQrMs : s.config.thanksMs)) return toIdle(s, e.now);
      }
      if (INTERACTIVE.includes(s.phase) && e.now - s.lastActivityAt >= s.config.inactivityMs) return toIdle(s, e.now);
      return stay(s);
    }

    case "start":
      if (s.phase !== "idle" || !s.cameraOk) return stay(s);
      return beginShooting(s, e.now, {
        session: s.session + 1,
        shotIndex: 0,
        captureIds: [],
        selected: [],
        retakesUsed: 0,
        compositionId: null,
        error: null,
        printWarning: null,
        clip: null,
        clipProgress: 0,
      });

    case "advance":
      switch (s.phase) {
        case "idle":
          return reduce(s, { type: "start", now: e.now });
        case "reviewing":
        case "clipReview":
          return reduce(s, { type: "accept", now: e.now });
        case "selecting": {
          // Picked photos keep their order; the first ones left fill the rest.
          const left = s.captureIds.filter((id) => !s.selected.includes(id));
          return startCompose(s, [...s.selected, ...left].slice(0, s.config.slots), e.now);
        }
        case "error":
          return reduce(s, { type: "retry", now: e.now });
        default:
          return stay(s);
      }

    case "countdownTick": {
      if (s.phase !== "countdown") return stay(s);
      if (s.countdownLeft > 1) return stay({ ...s, countdownLeft: s.countdownLeft - 1 });
      const kind = clipKindOf(s.config.experience);
      if (kind) {
        return [
          { ...s, phase: "recording", countdownLeft: 0, clipProgress: 0, clip: null, phaseSince: e.now },
          [{ type: "recordClip", kind, seconds: s.config.videoSeconds, session: s.session }],
        ];
      }
      return [
        { ...s, phase: "capturing", countdownLeft: 0, phaseSince: e.now },
        [{ type: "capture", shot: s.shotIndex, session: s.session }],
      ];
    }

    case "captureDone": {
      if (s.phase !== "capturing" || e.session !== s.session) return stay(s);
      const captureIds = [...s.captureIds, e.captureId];
      if (captureIds.length < s.config.shots) {
        return enterCountdown({ ...s, captureIds }, e.now, s.config.delayBetweenShotsMs, { shotIndex: s.shotIndex + 1 });
      }
      return [
        { ...s, captureIds, phase: "reviewing", videoRecording: false, lastActivityAt: e.now, phaseSince: e.now },
        s.config.sessionVideo ? [{ type: "finishSessionVideo" }] : NONE,
      ];
    }

    case "captureFailed":
      if (s.phase !== "capturing" || e.session !== s.session) return stay(s);
      return enterError(s, "camera", e.now);

    case "retry": {
      if (s.phase !== "error") return stay(s);
      if (s.error === "compose") return startCompose({ ...s, error: null }, s.selected, e.now);
      // A camera error discarded the take, so retrying records again; photos already taken are kept.
      return s.error === "camera" ? beginShooting(s, e.now, { error: null }) : enterCountdown(s, e.now, 0, { error: null });
    }

    case "retake":
      if ((s.phase !== "reviewing" && s.phase !== "clipReview") || s.retakesUsed >= s.config.maxRetakes) return stay(s);
      return beginShooting(s, e.now, {
        captureIds: [],
        selected: [],
        shotIndex: 0,
        retakesUsed: s.retakesUsed + 1,
        clip: null,
        clipProgress: 0,
      });

    case "accept": {
      // A clip is already saved and queued for delivery: accepting it goes straight to the farewell.
      if (s.phase === "clipReview") return stay({ ...s, phase: "thanks", printWarning: null, phaseSince: e.now });
      if (s.phase !== "reviewing") return stay(s);
      if (s.captureIds.length > s.config.slots) {
        return stay({ ...s, phase: "selecting", selected: [], lastActivityAt: e.now, phaseSince: e.now });
      }
      return startCompose(s, s.captureIds, e.now);
    }

    case "toggle": {
      if (s.phase !== "selecting" || !s.captureIds.includes(e.captureId)) return stay(s);
      if (s.selected.includes(e.captureId)) {
        return stay({ ...s, selected: s.selected.filter((id) => id !== e.captureId), lastActivityAt: e.now });
      }
      if (s.selected.length >= s.config.slots) return stay(s);
      return stay({ ...s, selected: [...s.selected, e.captureId], lastActivityAt: e.now });
    }

    case "confirmSelection":
      if (s.phase !== "selecting" || s.selected.length !== s.config.slots) return stay(s);
      return startCompose(s, s.selected, e.now);

    case "composeDone":
      if (s.phase !== "composing" || e.session !== s.session) return stay(s);
      return [
        { ...s, phase: "printing", compositionId: e.compositionId, phaseSince: e.now },
        [
          ...(s.config.copies > 0
            ? [{ type: "print", compositionId: e.compositionId, copies: s.config.copies, session: s.session } as const]
            : []),
          ...(s.config.sessionVideo ? [{ type: "acceptSessionVideo" } as const] : []),
        ],
      ];

    case "composeFailed":
      if (s.phase !== "composing" || e.session !== s.session) return stay(s);
      return enterError(s, "compose", e.now);

    case "clipProgress": {
      if ((s.phase !== "recording" && s.phase !== "processing") || e.session !== s.session) return stay(s);
      if (e.phase === "recording" && s.phase === "processing") return stay(s); // late push of the earlier phase
      const phase: Phase = e.phase === "processing" ? "processing" : "recording";
      if (phase === s.phase && e.percent === s.clipProgress) return stay(s);
      return stay({ ...s, phase, clipProgress: e.percent, phaseSince: phase === s.phase ? s.phaseSince : e.now });
    }

    case "clipDone":
      if ((s.phase !== "recording" && s.phase !== "processing") || e.session !== s.session) return stay(s);
      return stay({ ...s, phase: "clipReview", clip: e.clip, clipProgress: 100, lastActivityAt: e.now, phaseSince: e.now });

    case "clipFailed":
      if ((s.phase !== "recording" && s.phase !== "processing") || e.session !== s.session) return stay(s);
      return enterError(s, "clip", e.now);

    case "printResult":
      // The composition is already saved: a print problem never cuts the show, it only adds a note.
      if (s.phase !== "printing" || e.session !== s.session || e.ok) return stay(s);
      return stay({ ...s, printWarning: e.reason });
  }
}
