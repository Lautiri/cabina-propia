import { describe, expect, it, vi } from "vitest";
import { createSessionVideoRecorder, type SessionVideoDeps } from "./sessionVideo";

const CLIP = { jobId: 3, mediaId: 4, kind: "video" as const, width: 1280, height: 720, uploadId: 5 };
const tick = () => new Promise((r) => setTimeout(r, 0));

function setup(patch: Partial<SessionVideoDeps> = {}) {
  let rec = 0;
  const deps: SessionVideoDeps = {
    start: vi.fn(async () => ({ recordingId: `r${++rec}` })),
    finish: vi.fn(async () => ({ jobId: 3 })),
    cancel: vi.fn(async () => undefined),
    cancelJob: vi.fn(async () => undefined),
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
    const { video, deps, report } = setup();
    video.start(1);
    video.cancel();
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
