import { describe, expect, it, vi } from "vitest";
import { buildMachineConfig, initialState, reduce, type BoothEvent, type BoothState } from "./machine";
import { createSessionTracker, deriveSessionEvents, type FinishPayload } from "./sessions";

const config = buildMachineConfig(
  { countdownSeconds: 1, shotsPerSession: 2, delayBetweenShotsMs: 0, maxRetakes: 1, inactivityTimeoutSeconds: 10, copies: 2 },
  2,
);

type Ev = BoothEvent extends infer E ? (E extends unknown ? Omit<E, "now"> : never) : never;

/** Runs events through the real reducer and collects the derived session events. */
function drive(events: Ev[], start: BoothState = initialState(config, 0)) {
  let s = start;
  const out: ReturnType<typeof deriveSessionEvents> = [];
  let now = 1000;
  for (const e of events) {
    const [next] = reduce(s, { ...e, now } as BoothEvent);
    out.push(...deriveSessionEvents(s, next));
    s = next;
    now += 1000;
  }
  return { s, out };
}

const happyPath: Ev[] = [
  { type: "start" },
  { type: "countdownTick" },
  { type: "captureDone", session: 1, captureId: 1 },
  { type: "countdownTick" },
  { type: "captureDone", session: 1, captureId: 2 },
];

describe("deriveSessionEvents", () => {
  it("emits a start when a guest begins and nothing for idle ticks", () => {
    const { out } = drive([{ type: "tick" }, { type: "touch" }, { type: "start" }]);
    expect(out).toEqual([{ type: "start", session: 1 }]);
  });

  it("completes the session on entering the print show with shots, retakes and copies", () => {
    const { out } = drive([
      ...happyPath,
      { type: "accept" },
      { type: "composeDone", session: 1, compositionId: 9 },
      { type: "printResult", session: 1, ok: true },
    ]);
    expect(out[out.length - 1]).toEqual({
      type: "finish",
      session: 1,
      payload: { outcome: "completed", errorKind: null, shotsTaken: 2, retakes: 0, printedCopies: 2 },
    });
    expect(out.filter((e) => e.type === "finish")).toHaveLength(1);
  });

  it("ends as abandoned on inactivity timeout, counting what was shot", () => {
    const idleTimeout = drive(happyPath);
    const [after] = reduce(idleTimeout.s, { type: "tick", now: idleTimeout.s.lastActivityAt + 10_000 });
    expect(deriveSessionEvents(idleTimeout.s, after)).toEqual([
      { type: "finish", session: 1, payload: { outcome: "abandoned", errorKind: null, shotsTaken: 2, retakes: 0, printedCopies: 0 } },
    ]);
  });

  it("ends as abandoned when the operator resets mid-session", () => {
    const { out } = drive([{ type: "start" }, { type: "reset" }]);
    expect(out).toEqual([
      { type: "start", session: 1 },
      { type: "finish", session: 1, payload: { outcome: "abandoned", errorKind: null, shotsTaken: 0, retakes: 0, printedCopies: 0 } },
    ]);
  });

  it("ends as error with its kind when the guest leaves the error screen", () => {
    const { out } = drive([{ type: "start" }, { type: "countdownTick" }, { type: "captureFailed", session: 1 }, { type: "reset" }]);
    expect(out[out.length - 1]).toEqual({
      type: "finish",
      session: 1,
      payload: { outcome: "error", errorKind: "camera", shotsTaken: 0, retakes: 0, printedCopies: 0 },
    });
  });

  it("does not finish twice when the print show times out back to idle", () => {
    const { s, out } = drive([
      ...happyPath,
      { type: "accept" },
      { type: "composeDone", session: 1, compositionId: 9 },
      { type: "printResult", session: 1, ok: true },
    ]);
    const [idle] = reduce(s, { type: "tick", now: s.phaseSince + config.printShowMs });
    expect(idle.phase).toBe("idle");
    expect(deriveSessionEvents(s, idle)).toEqual([]);
    expect(out.filter((e) => e.type === "finish")).toHaveLength(1);
  });

  it("records retakes used", () => {
    const { out } = drive([...happyPath, { type: "retake" }, { type: "reset" }]);
    const fin = out[out.length - 1];
    expect(fin?.type === "finish" && fin.payload.retakes).toBe(1);
  });
});

describe("session tracker", () => {
  const payload: FinishPayload = { outcome: "completed", errorKind: null, shotsTaken: 2, retakes: 0, printedCopies: 1 };

  it("reports the persisted id on finish, even when start resolves late", async () => {
    let resolveStart: (id: number) => void = () => undefined;
    const deps = { start: vi.fn(() => new Promise<number>((r) => (resolveStart = r))), finish: vi.fn().mockResolvedValue(undefined) };
    const tracker = createSessionTracker(deps, vi.fn());
    tracker.handle([{ type: "start", session: 1 }]);
    tracker.handle([{ type: "finish", session: 1, payload }]);
    expect(deps.finish).not.toHaveBeenCalled();
    resolveStart(77);
    await vi.waitFor(() => expect(deps.finish).toHaveBeenCalledWith(77, payload));
  });

  it("resolves the persisted id of the session that asks, never the next guest's", async () => {
    const resolvers: Array<(id: number) => void> = [];
    const deps = { start: vi.fn(() => new Promise<number>((r) => resolvers.push(r))), finish: vi.fn().mockResolvedValue(undefined) };
    const tracker = createSessionTracker(deps, vi.fn());
    tracker.handle([{ type: "start", session: 1 }]);
    const first = tracker.sessionId(1);
    tracker.handle([{ type: "finish", session: 1, payload }]);
    tracker.handle([{ type: "start", session: 2 }]);
    resolvers[1]!(88);
    resolvers[0]!(77);
    await expect(first).resolves.toBe(77);
    await expect(tracker.sessionId(2)).resolves.toBe(88);
    await expect(tracker.sessionId(1)).resolves.toBeNull();
  });

  it("reports a rejected start (limit) and never finishes that session", async () => {
    const deps = { start: vi.fn().mockRejectedValue("event_session_limit"), finish: vi.fn() };
    const onRejected = vi.fn();
    const tracker = createSessionTracker(deps, onRejected);
    tracker.handle([{ type: "start", session: 1 }]);
    tracker.handle([{ type: "finish", session: 1, payload }]);
    await vi.waitFor(() => expect(onRejected).toHaveBeenCalledWith("event_session_limit"));
    await Promise.resolve();
    expect(deps.finish).not.toHaveBeenCalled();
  });

  it("ignores a finish for a session it never saw and swallows finish errors", async () => {
    const deps = { start: vi.fn().mockResolvedValue(5), finish: vi.fn().mockRejectedValue(new Error("boom")) };
    const tracker = createSessionTracker(deps, vi.fn());
    tracker.handle([{ type: "finish", session: 9, payload }]);
    expect(deps.finish).not.toHaveBeenCalled();
    tracker.handle([{ type: "start", session: 1 }, { type: "finish", session: 1, payload }]);
    await vi.waitFor(() => expect(deps.finish).toHaveBeenCalledTimes(1));
  });
});

describe("clip sessions", () => {
  const clipCfg = buildMachineConfig(
    { countdownSeconds: 1, shotsPerSession: 2, delayBetweenShotsMs: 0, maxRetakes: 1, inactivityTimeoutSeconds: 10, copies: 2, experience: "video", videoSeconds: 5 },
    2,
  );
  const clip = { jobId: 1, mediaId: 1, kind: "video" as const, width: 1, height: 1, uploadId: null };

  it("a delivered clip completes the session with one shot and no prints", () => {
    const { out } = drive(
      [{ type: "start" }, { type: "countdownTick" }, { type: "clipDone", session: 1, clip }, { type: "accept" }],
      initialState(clipCfg, 0),
    );
    expect(out[out.length - 1]).toEqual({
      type: "finish",
      session: 1,
      payload: { outcome: "completed", errorKind: null, shotsTaken: 1, retakes: 0, printedCopies: 0 },
    });
  });

  it("leaving mid-recording abandons it; a clip failure left on screen ends as an error", () => {
    const left = drive([{ type: "start" }, { type: "countdownTick" }, { type: "reset" }], initialState(clipCfg, 0));
    expect(left.out[left.out.length - 1]).toMatchObject({ type: "finish", payload: { outcome: "abandoned" } });
    const failed = drive(
      [{ type: "start" }, { type: "countdownTick" }, { type: "clipFailed", session: 1 }, { type: "reset" }],
      initialState(clipCfg, 0),
    );
    expect(failed.out[failed.out.length - 1]).toMatchObject({ payload: { outcome: "error", errorKind: "clip" } });
  });
});
