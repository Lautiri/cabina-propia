import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createMirrorRunner, type MirrorDeps } from "./controller";
import type { MirrorEvent } from "./machine";

function setup(over: Partial<MirrorDeps> = {}) {
  const sent: MirrorEvent[] = [];
  const deps: MirrorDeps = {
    now: () => 42,
    capture: vi.fn().mockResolvedValue(7),
    compose: vi.fn().mockResolvedValue(9),
    print: vi.fn().mockResolvedValue({ ok: true }),
    playSound: vi.fn(),
    ...over,
  };
  const runner = createMirrorRunner(deps, (e) => sent.push(e));
  return { sent, deps, runner };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("mirror effect runner", () => {
  it("fires the timer event with its id after the delay", () => {
    const { sent, runner } = setup();
    runner.run([{ type: "setTimer", id: 3, ms: 500 }]);
    vi.advanceTimersByTime(499);
    expect(sent).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(sent).toEqual([{ type: "timer", id: 3, now: 42 }]);
  });

  it("a new timer replaces the pending one and clearTimer cancels it", () => {
    const { sent, runner } = setup();
    runner.run([{ type: "setTimer", id: 1, ms: 100 }, { type: "setTimer", id: 2, ms: 200 }]);
    vi.advanceTimersByTime(300);
    expect(sent.map((e) => (e as { id: number }).id)).toEqual([2]);
    runner.run([{ type: "setTimer", id: 3, ms: 100 }, { type: "clearTimer" }]);
    vi.advanceTimersByTime(500);
    expect(sent).toHaveLength(1);
  });

  it("plays sounds", () => {
    const { deps, runner } = setup();
    runner.run([{ type: "sound", cue: "shutter" }]);
    expect(deps.playSound).toHaveBeenCalledWith("shutter");
  });

  it("reports capture, compose and print results with their session", async () => {
    const { sent, deps, runner } = setup();
    runner.run([
      { type: "capture", shot: 0, session: 4 },
      { type: "compose", captureIds: [1, 2], session: 4 },
      { type: "print", compositionId: 9, copies: 2, session: 4 },
    ]);
    await vi.advanceTimersByTimeAsync(0);
    expect(deps.capture).toHaveBeenCalledWith(4);
    expect(sent).toEqual([
      { type: "captureDone", session: 4, captureId: 7, now: 42 },
      { type: "composeDone", session: 4, compositionId: 9, now: 42 },
      { type: "printResult", session: 4, ok: true, now: 42 },
    ]);
  });

  it("records a clip for the session that asked for it", () => {
    const recordClip = vi.fn().mockReturnValue(new Promise(() => undefined));
    const { runner } = setup({ recordClip });
    runner.run([{ type: "recordClip", kind: "video", seconds: 8, session: 4 }]);
    expect(recordClip).toHaveBeenCalledWith("video", 8, expect.any(Function), expect.any(Function), 4);
  });

  it("maps failures to failure events, including a printer that throws", async () => {
    const { sent, runner } = setup({
      capture: vi.fn().mockRejectedValue(new Error("x")),
      compose: vi.fn().mockRejectedValue(new Error("x")),
      print: vi.fn().mockRejectedValue(new Error("x")),
    });
    runner.run([
      { type: "capture", shot: 0, session: 1 },
      { type: "compose", captureIds: [1], session: 1 },
      { type: "print", compositionId: 1, copies: 1, session: 1 },
    ]);
    await vi.advanceTimersByTimeAsync(0);
    expect(sent.map((e) => e.type)).toEqual(["captureFailed", "composeFailed", "printResult"]);
    expect(sent[2]).toMatchObject({ ok: false, reason: "other" });
  });

  it("carries a printer problem reason through", async () => {
    const { sent, runner } = setup({ print: vi.fn().mockResolvedValue({ ok: false, reason: "paperOut" }) });
    runner.run([{ type: "print", compositionId: 1, copies: 1, session: 1 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(sent[0]).toMatchObject({ type: "printResult", ok: false, reason: "paperOut" });
  });

  it("emits nothing after dispose, not even pending work", async () => {
    const { sent, runner } = setup();
    runner.run([{ type: "setTimer", id: 1, ms: 100 }, { type: "capture", shot: 0, session: 1 }]);
    runner.dispose();
    await vi.advanceTimersByTimeAsync(1000);
    expect(sent).toEqual([]);
  });
});
