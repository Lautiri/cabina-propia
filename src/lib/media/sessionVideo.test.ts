import { describe, expect, it, vi } from "vitest";
import { createSessionVideoRecorder, type SessionVideoDeps } from "./sessionVideo";

const CLIP = { jobId: 3, mediaId: 4, kind: "video" as const, width: 1280, height: 720, uploadId: 5 };
const job = (uploadId: number | null) => ({
  id: 3,
  state: "done" as const,
  outputs: [{ id: 4, kind: "video", width: 1280, height: 720, uploadId }],
}) as never;
const tick = () => new Promise((r) => setTimeout(r, 0));

function setup(patch: Partial<SessionVideoDeps> = {}) {
  let rec = 0;
  const deps: SessionVideoDeps = {
    start: vi.fn(async () => ({ recordingId: `r${++rec}` })),
    finish: vi.fn(async () => ({ jobId: 3 })),
    cancel: vi.fn(async () => undefined),
    cancelJob: vi.fn(async () => undefined),
    sessionId: vi.fn(async (session: number) => session * 100),
    release: vi.fn(async () => job(null)),
    waitClip: vi.fn(async () => CLIP),
    ...patch,
  };
  const report = { recording: vi.fn(), ready: vi.fn() };
  const log = vi.fn();
  return { deps, report, log, video: createSessionVideoRecorder(deps, report, log) };
}

describe("session video recorder", () => {
  it("reports recording, then the encoded clip", async () => {
    const { video, report, deps } = setup();
    video.start(1);
    video.finish();
    await tick();
    expect(report.recording.mock.calls).toEqual([[1, true]]);
    expect(deps.finish).toHaveBeenCalledWith("r1");
    expect(report.ready).toHaveBeenCalledWith(1, CLIP);
  });

  it("cancels the recording, even one still starting", async () => {
    let started!: (r: { recordingId: string }) => void;
    const { video, deps, report } = setup({ start: vi.fn(() => new Promise<{ recordingId: string }>((r) => (started = r))) });
    video.start(1);
    await tick();
    video.cancel();
    started({ recordingId: "r1" });
    await tick();
    expect(deps.cancel).toHaveBeenCalledWith("r1");
    expect(report.recording).not.toHaveBeenCalled();
    expect(deps.finish).not.toHaveBeenCalled();
  });

  it("cancels the encode job when abandoned after finishing", async () => {
    const { video, deps, report } = setup({ waitClip: () => new Promise(() => undefined) });
    video.start(1);
    video.finish();
    await tick();
    video.cancel();
    await tick();
    expect(deps.cancelJob).toHaveBeenCalledWith(3);
    expect(report.ready).not.toHaveBeenCalled();
  });

  it("replaces the previous take on restart", async () => {
    const { video, deps, report } = setup();
    video.start(1);
    await tick();
    video.start(1);
    video.finish();
    await tick();
    expect(deps.cancel).toHaveBeenCalledWith("r1");
    expect(deps.finish).toHaveBeenCalledWith("r2");
    expect(report.ready).toHaveBeenCalledTimes(1);
  });

  it("keeps a finished take that is still encoding when the next guest starts", async () => {
    let encoded!: (clip: typeof CLIP) => void;
    const { video, deps, report } = setup({ waitClip: () => new Promise((r) => (encoded = r)) });
    video.start(1);
    video.finish();
    await tick();
    video.start(3);
    await tick();
    expect(deps.cancelJob).not.toHaveBeenCalled();
    encoded(CLIP);
    await tick();
    expect(report.ready).toHaveBeenCalledWith(1, CLIP);
  });

  it("drops a finished take on a retake of the same session", async () => {
    const { video, deps } = setup({ waitClip: () => new Promise(() => undefined) });
    video.start(1);
    video.finish();
    await tick();
    video.start(1);
    await tick();
    expect(deps.cancelJob).toHaveBeenCalledWith(3);
  });

  it("never releases a take the guest has not accepted", async () => {
    const { video, deps } = setup();
    video.start(1);
    video.finish();
    await tick();
    video.cancel();
    await tick();
    expect(deps.release).not.toHaveBeenCalled();
  });

  it("releases an accepted take and reports its upload", async () => {
    const { video, deps, report } = setup({
      waitClip: vi.fn(async () => ({ ...CLIP, uploadId: null })),
      release: vi.fn(async () => job(9)),
    });
    video.start(1);
    video.finish();
    await tick();
    video.accept();
    await tick();
    expect(deps.release).toHaveBeenCalledWith(3);
    expect(report.ready).toHaveBeenLastCalledWith(1, { ...CLIP, uploadId: 9 });
  });

  it("releases a take accepted before finish returned, even after the next guest started", async () => {
    let finished!: (r: { jobId: number }) => void;
    const { video, deps } = setup({ finish: vi.fn(() => new Promise<{ jobId: number }>((r) => (finished = r))) });
    video.start(1);
    video.finish();
    await tick();
    video.accept();
    video.start(3);
    video.dispose();
    finished({ jobId: 3 });
    await tick();
    expect(deps.release).toHaveBeenCalledWith(3);
  });

  it("does not let a late encode result hide the upload", async () => {
    let encoded!: (clip: typeof CLIP) => void;
    const { video, report } = setup({
      waitClip: () => new Promise((r) => (encoded = r)),
      release: vi.fn(async () => job(9)),
    });
    video.start(1);
    video.finish();
    await tick();
    video.accept();
    await tick();
    encoded({ ...CLIP, uploadId: null as never });
    await tick();
    expect(report.ready).toHaveBeenLastCalledWith(1, { ...CLIP, uploadId: 9 });
  });

  it("records under the guest's own persisted session", async () => {
    const { video, deps } = setup();
    video.start(2);
    expect(deps.sessionId).toHaveBeenCalledWith(2);
    await tick();
    expect(deps.start).toHaveBeenCalledWith(200);
  });

  it("records without a session when it is unknown", async () => {
    const { video, deps } = setup({ sessionId: async () => null });
    video.start(1);
    await tick();
    expect(deps.start).toHaveBeenCalledWith(null);
  });

  it("never starts a take cancelled or retaken while its session resolves", async () => {
    const pending: ((id: number) => void)[] = [];
    const { video, deps, report } = setup({ sessionId: () => new Promise<number>((r) => pending.push(r)) });
    video.start(1);
    video.cancel();
    video.start(2);
    video.start(2);
    video.finish();
    pending.forEach((resolve, i) => resolve(i));
    await tick();
    expect(deps.start).toHaveBeenCalledTimes(1);
    expect(deps.cancel).not.toHaveBeenCalled();
    expect(deps.finish).toHaveBeenCalledWith("r1");
    expect(report.recording.mock.calls).toEqual([[2, true]]);
  });

  it("swallows and logs an unavailable recorder", async () => {
    const { video, report, log, deps } = setup({ start: async () => Promise.reject(new Error("no ffmpeg")) });
    video.start(1);
    video.finish();
    await tick();
    expect(log).toHaveBeenCalled();
    expect(deps.finish).not.toHaveBeenCalled();
    expect(report.recording).not.toHaveBeenCalled();
    expect(report.ready).not.toHaveBeenCalled();
  });

  it("clears the recording flag and logs when finishing fails", async () => {
    const { video, report, log } = setup({ finish: async () => Promise.reject(new Error("boom")) });
    video.start(1);
    await tick();
    video.finish();
    await tick();
    expect(report.recording.mock.calls).toEqual([
      [1, true],
      [1, false],
    ]);
    expect(log).toHaveBeenCalled();
  });

  it("dispose cancels only a take that is still recording", async () => {
    const { video, deps } = setup();
    video.start(1);
    video.finish();
    await tick();
    video.dispose();
    await tick();
    expect(deps.cancel).not.toHaveBeenCalled();
    expect(deps.cancelJob).not.toHaveBeenCalled();
  });
});
