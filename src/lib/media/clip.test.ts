import { describe, expect, it, vi } from "vitest";
import {
  clipKindOf,
  createJobTracker,
  DEFAULT_MEDIA_SETTINGS,
  isExperience,
  parseMediaSettings,
  resultFromJob,
  validateMediaSettings,
  type MediaJobDto,
} from "./clip";

const job = (over: Partial<MediaJobDto> = {}): MediaJobDto => ({
  id: 1,
  eventId: 1,
  sessionId: null,
  kind: "video",
  state: "queued",
  phase: null,
  progress: 0,
  lastError: null,
  encodeMs: null,
  outputs: [],
  ...over,
});

const done = job({
  state: "done",
  outputs: [{ id: 8, kind: "video", path: "p.mp4", mime: "video/mp4", width: 960, height: 540, size: 10, durationMs: 5000, uploadId: 3 }],
});

describe("experiences", () => {
  it("only the strip is not a clip", () => {
    expect(clipKindOf("strip")).toBeNull();
    expect(clipKindOf("video")).toBe("video");
    expect(clipKindOf("boomerang")).toBe("boomerang");
    expect(isExperience("gif")).toBe(true);
    expect(isExperience("audio")).toBe(false);
  });

  it("a done job becomes the clip the guest sees (the first output), anything else is not a result", () => {
    expect(resultFromJob(done)).toEqual({ jobId: 1, mediaId: 8, kind: "video", width: 960, height: 540, uploadId: 3 });
    expect(resultFromJob(job({ state: "failed" }))).toBeNull();
    expect(resultFromJob(job({ state: "done" }))).toBeNull();
  });
});

describe("job tracker", () => {
  it("resolves when the pushed job reaches a final state and forwards progress meanwhile", async () => {
    const t = createJobTracker();
    const progress = vi.fn();
    const p = t.track(1, progress);
    t.feed({ type: "progress", jobId: 1, phase: "recording", percent: 40 });
    t.feed({ type: "progress", jobId: 2, phase: "recording", percent: 99 });
    t.feed({ type: "job", job: job({ state: "encoding" }) });
    t.feed({ type: "job", job: done });
    expect(await p).toEqual(done);
    expect(progress).toHaveBeenCalledTimes(1);
    expect(progress).toHaveBeenCalledWith("recording", 40);
  });

  it("replays events that arrived before the id was known", async () => {
    const t = createJobTracker();
    t.feed({ type: "progress", jobId: 1, phase: "processing", percent: 70 });
    t.feed({ type: "job", job: done });
    const progress = vi.fn();
    expect(await t.track(1, progress)).toEqual(done);
    expect(progress).toHaveBeenCalledWith("processing", 70);
  });

  it("failed and cancelled jobs also settle", async () => {
    const t = createJobTracker();
    const p = t.track(1);
    t.feed({ type: "job", job: job({ state: "failed", lastError: "no ffmpeg" }) });
    expect((await p).lastError).toBe("no ffmpeg");
    const q = t.track(2);
    t.feed({ type: "job", job: job({ id: 2, state: "cancelled" }) });
    expect((await q).state).toBe("cancelled");
  });

  it("a direct read settles a tracked job whose push was missed, and forget drops its memory", async () => {
    const t = createJobTracker();
    const p = t.track(1);
    t.settle(done);
    expect(await p).toEqual(done);
    t.forget(1);
    const again = t.track(1);
    t.feed({ type: "job", job: done });
    expect(await again).toEqual(done);
  });

  it("a non-final job does not settle anything", async () => {
    const t = createJobTracker();
    const settled = vi.fn();
    void t.track(1).then(settled);
    t.feed({ type: "job", job: job({ state: "encoding" }) });
    await Promise.resolve();
    expect(settled).not.toHaveBeenCalled();
  });
});

describe("media settings", () => {
  it("parses partial and mistyped stored data into complete settings", () => {
    const s = parseMediaSettings({ crf: 30, preset: 5, gifMaxMb: "8", unknown: true });
    expect(s).toEqual({ ...DEFAULT_MEDIA_SETTINGS, crf: 30 });
    expect(parseMediaSettings(null)).toEqual(DEFAULT_MEDIA_SETTINGS);
    expect(parseMediaSettings({ crf: Number.NaN }).crf).toBe(23);
  });

  it("defaults are valid, audio is off, and the GIF cap is 8 MB", () => {
    expect(validateMediaSettings(DEFAULT_MEDIA_SETTINGS)).toEqual({});
    expect(DEFAULT_MEDIA_SETTINGS.audioDevice).toBe("");
    expect(DEFAULT_MEDIA_SETTINGS.gifMaxMb).toBe(8);
  });

  it("names the fields that are out of range", () => {
    const e = validateMediaSettings({ ...DEFAULT_MEDIA_SETTINGS, crf: 5, gifMaxMb: 0, preset: "turbo", slowMotion: 9, boomerangFrames: 2 });
    expect(Object.keys(e).sort()).toEqual(["boomerangFrames", "crf", "gifMaxMb", "preset", "slowMotion"]);
  });
});
