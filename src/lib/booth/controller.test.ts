import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createEffectRunner, printOutcomeFromStatus, type ControllerDeps } from "./controller";
import { printOutcomeFromError } from "./controller";
import type { BoothEvent } from "./machine";

function setup(over: Partial<ControllerDeps> = {}) {
  const events: BoothEvent[] = [];
  const deps: ControllerDeps = {
    now: () => 42,
    capture: vi.fn().mockResolvedValue(11),
    compose: vi.fn().mockResolvedValue(7),
    print: vi.fn().mockResolvedValue({ ok: true }),
    ...over,
  };
  const runner = createEffectRunner(deps, (e) => events.push(e));
  return { events, deps, runner };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("effect runner", () => {
  it("ticks the countdown once a second after the lead time", () => {
    const { events, runner } = setup();
    runner.run([{ type: "startCountdown", leadMs: 1500 }]);
    // The lead is a pause before the countdown shows; each number is then held for a second.
    vi.advanceTimersByTime(2499);
    expect(events).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(events).toEqual([{ type: "countdownTick", now: 42 }]);
    vi.advanceTimersByTime(2000);
    expect(events.filter((e) => e.type === "countdownTick")).toHaveLength(3);
  });

  it("starting a new countdown replaces the previous one", () => {
    const { events, runner } = setup();
    runner.run([{ type: "startCountdown", leadMs: 0 }]);
    runner.run([{ type: "startCountdown", leadMs: 0 }]);
    vi.advanceTimersByTime(1000);
    expect(events.filter((e) => e.type === "countdownTick")).toHaveLength(1);
  });

  it("cancelTimers stops ticking", () => {
    const { events, runner } = setup();
    runner.run([{ type: "startCountdown", leadMs: 0 }]);
    runner.run([{ type: "cancelTimers" }]);
    vi.advanceTimersByTime(5000);
    expect(events).toEqual([]);
  });

  it("stops the countdown ticker when a capture is requested", async () => {
    const { events, runner } = setup();
    runner.run([{ type: "startCountdown", leadMs: 0 }]);
    vi.advanceTimersByTime(1000);
    runner.run([{ type: "capture", shot: 0, session: 3 }]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(events.filter((e) => e.type === "countdownTick")).toHaveLength(1);
  });

  it("reports capture success and failure with the session", async () => {
    const ok = setup();
    ok.runner.run([{ type: "capture", shot: 0, session: 3 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(ok.events).toEqual([{ type: "captureDone", session: 3, captureId: 11, now: 42 }]);
    expect(ok.deps.capture).toHaveBeenCalledWith(3);

    const bad = setup({ capture: vi.fn().mockRejectedValue(new Error("camera gone")) });
    bad.runner.run([{ type: "capture", shot: 0, session: 4 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(bad.events).toEqual([{ type: "captureFailed", session: 4, now: 42 }]);
  });

  it("composes and reports the composition id or a failure", async () => {
    const ok = setup();
    ok.runner.run([{ type: "compose", captureIds: [1, 2], session: 5 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(ok.deps.compose).toHaveBeenCalledWith([1, 2]);
    expect(ok.events).toEqual([{ type: "composeDone", session: 5, compositionId: 7, now: 42 }]);

    const bad = setup({ compose: vi.fn().mockRejectedValue(new Error("x")) });
    bad.runner.run([{ type: "compose", captureIds: [1], session: 6 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(bad.events).toEqual([{ type: "composeFailed", session: 6, now: 42 }]);
  });

  it("maps print outcomes, and a thrown error becomes a generic warning", async () => {
    const paper = setup({ print: vi.fn().mockResolvedValue({ ok: false, reason: "paperOut" }) });
    paper.runner.run([{ type: "print", compositionId: 7, copies: 2, session: 8 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(paper.deps.print).toHaveBeenCalledWith(7, 2);
    expect(paper.events).toEqual([{ type: "printResult", session: 8, ok: false, reason: "paperOut", now: 42 }]);

    const boom = setup({ print: vi.fn().mockRejectedValue(new Error("spooler")) });
    boom.runner.run([{ type: "print", compositionId: 7, copies: 1, session: 9 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(boom.events).toEqual([{ type: "printResult", session: 9, ok: false, reason: "other", now: 42 }]);
  });

  it("dispose silences pending timers", () => {
    const { events, runner } = setup();
    runner.run([{ type: "startCountdown", leadMs: 0 }]);
    runner.dispose();
    vi.advanceTimersByTime(5000);
    expect(events).toEqual([]);
  });
});

describe("printOutcomeFromStatus", () => {
  it("only paper problems get the paper message; other blocking states are generic", () => {
    expect(printOutcomeFromStatus("ready")).toEqual({ ok: true });
    expect(printOutcomeFromStatus("lowInk")).toEqual({ ok: true });
    expect(printOutcomeFromStatus("unknown")).toEqual({ ok: true });
    expect(printOutcomeFromStatus("paperOut")).toEqual({ ok: false, reason: "paperOut" });
    for (const s of ["offline", "paperJam", "doorOpen", "error"] as const) {
      expect(printOutcomeFromStatus(s)).toEqual({ ok: false, reason: "other" });
    }
  });
});

describe("clip effects", () => {
  const clip = { jobId: 5, mediaId: 9, kind: "video" as const, width: 960, height: 540, uploadId: 3 };

  it("records a clip, forwards progress and reports the result with the session", async () => {
    const recordClip = vi.fn(async (_k, _s, onProgress: (p: "recording" | "processing", n: number) => void, onQueued: (id: number) => void) => {
      onQueued(5);
      onProgress("recording", 50);
      return clip;
    });
    const { events, runner } = setup({ recordClip });
    runner.run([{ type: "recordClip", kind: "video", seconds: 8, session: 4 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(recordClip).toHaveBeenCalledWith("video", 8, expect.any(Function), expect.any(Function), 4);
    expect(events).toEqual([
      { type: "clipProgress", session: 4, phase: "recording", percent: 50, now: 42 },
      { type: "clipDone", session: 4, clip, now: 42 },
    ]);
  });

  it("reports a failed clip, and a missing clip dependency, as clipFailed", async () => {
    const failing = setup({ recordClip: vi.fn().mockRejectedValue(new Error("no disk")) });
    failing.runner.run([{ type: "recordClip", kind: "gif", seconds: 3, session: 2 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(failing.events).toEqual([{ type: "clipFailed", session: 2, now: 42 }]);
    const missing = setup();
    missing.runner.run([{ type: "recordClip", kind: "gif", seconds: 3, session: 2 }]);
    expect(missing.events).toEqual([{ type: "clipFailed", session: 2, now: 42 }]);
  });

  it("cancelTimers cancels the running clip job once, and not a finished one", async () => {
    let resolve: (c: typeof clip) => void = () => undefined;
    const cancelClip = vi.fn().mockResolvedValue(undefined);
    const recordClip = vi.fn((_k, _s, _p, onQueued: (id: number) => void) => {
      onQueued(7);
      return new Promise<typeof clip>((r) => (resolve = r));
    });
    const { runner } = setup({ recordClip, cancelClip });
    runner.run([{ type: "recordClip", kind: "video", seconds: 8, session: 1 }]);
    runner.run([{ type: "cancelTimers" }, { type: "cancelTimers" }]);
    expect(cancelClip).toHaveBeenCalledTimes(1);
    expect(cancelClip).toHaveBeenCalledWith(7);
    resolve(clip);
    await vi.advanceTimersByTimeAsync(0);
    runner.run([{ type: "cancelTimers" }]);
    expect(cancelClip).toHaveBeenCalledTimes(1);
  });
});

describe("printOutcomeFromError", () => {
  it("tells apart the refusals that leave nothing to print", () => {
    expect(printOutcomeFromError("event_print_limit")).toEqual({ ok: false, reason: "limit" });
    expect(printOutcomeFromError("no printer available")).toEqual({ ok: false, reason: "noPrinter" });
    expect(printOutcomeFromError("boom")).toBeNull();
  });
});
