import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQuickSaver, toEventPatch } from "./quickSettings";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("quick settings saver", () => {
  it("debounces and merges changes into one save", async () => {
    const save = vi.fn(async () => undefined);
    const onSaved = vi.fn();
    const saver = createQuickSaver(save, { onSaved, onError: vi.fn() });
    saver.change({ countdownSeconds: 4 });
    saver.change({ countdownSeconds: 5, startText: "Dale" });
    await vi.advanceTimersByTimeAsync(499);
    expect(save).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(save.mock.calls).toEqual([[{ countdownSeconds: 5, startText: "Dale" }]]);
    expect(onSaved).toHaveBeenCalled();
  });

  it("reports a failed save and retries it with the next change", async () => {
    const save = vi.fn().mockRejectedValueOnce(new Error("locked")).mockResolvedValue(undefined);
    const onError = vi.fn();
    const saver = createQuickSaver(save, { onSaved: vi.fn(), onError });
    saver.change({ startText: "A" });
    await vi.advanceTimersByTimeAsync(500);
    expect(onError).toHaveBeenCalled();
    saver.change({ countdownSeconds: 2 });
    await vi.advanceTimersByTimeAsync(500);
    expect(save.mock.calls[1]).toEqual([{ startText: "A", countdownSeconds: 2 }]);
  });

  it("flush saves immediately and saves never overlap", async () => {
    let release = () => {};
    const save = vi.fn().mockImplementationOnce(() => new Promise<void>((r) => (release = r))).mockResolvedValue(undefined);
    const saver = createQuickSaver(save, { onSaved: vi.fn(), onError: vi.fn() });
    saver.change({ startText: "A" });
    void saver.flush();
    await vi.advanceTimersByTimeAsync(0);
    saver.change({ startText: "B" });
    void saver.flush();
    await vi.advanceTimersByTimeAsync(0);
    expect(save).toHaveBeenCalledTimes(1);
    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(save.mock.calls[1]).toEqual([{ startText: "B" }]);
  });

  it("turns empty texts into null so the event falls back to the global value", () => {
    expect(toEventPatch({ welcomeText: "", startText: " ", countdownSeconds: 3 })).toEqual({
      welcomeText: null,
      startText: null,
      countdownSeconds: 3,
    });
  });
});
