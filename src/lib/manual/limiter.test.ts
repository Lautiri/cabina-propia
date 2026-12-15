import { describe, expect, it } from "vitest";
import { createLimiter } from "./limiter";

const tick = () => new Promise((r) => setTimeout(r, 0));

describe("concurrency limiter (thumbnail requests)", () => {
  it("never runs more than max tasks at once and starts queued ones as slots free up", async () => {
    const limit = createLimiter(2);
    let running = 0;
    let peak = 0;
    const gates: (() => void)[] = [];
    const task = () =>
      limit.run(async () => {
        running++;
        peak = Math.max(peak, running);
        await new Promise<void>((r) => gates.push(r));
        running--;
        return 1;
      });
    const all = [task(), task(), task(), task()];
    await tick();
    expect(running).toBe(2);
    gates.splice(0).forEach((g) => g());
    await tick();
    expect(running).toBe(2);
    gates.splice(0).forEach((g) => g());
    await Promise.all(all);
    expect(peak).toBe(2);
  });

  it("a task cancelled while queued never runs (the item scrolled away)", async () => {
    const limit = createLimiter(1);
    let ranB = false;
    let release: () => void = () => undefined;
    const a = limit.run(() => new Promise<void>((r) => (release = r)));
    const b = limit.run(async () => void (ranB = true), { cancelled: () => true });
    await tick();
    release();
    await a;
    await expect(b).resolves.toBeUndefined();
    expect(ranB).toBe(false);
  });

  it("a failing task frees its slot", async () => {
    const limit = createLimiter(1);
    await expect(limit.run(() => Promise.reject(new Error("x")))).rejects.toThrow("x");
    await expect(limit.run(async () => 5)).resolves.toBe(5);
  });
});
