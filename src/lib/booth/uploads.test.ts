import { describe, expect, it } from "vitest";
import { dictionaries } from "./i18n";
import { applyUploadEvent, canCancel, canRetry, emptyView, progressPct, stateKey, type UploadJob } from "./uploads";

const job = (over: Partial<UploadJob> = {}): UploadJob => ({
  id: 1,
  eventId: 1,
  compositionId: 3,
  kind: "strip",
  fileName: "strip.jpg",
  size: 1000,
  bytesSent: 0,
  state: "queued",
  attempts: 0,
  lastError: null,
  nextAttemptAt: null,
  shareUrl: null,
  enqueuedAt: 0,
  ...over,
});

describe("upload queue view", () => {
  it("inserts new jobs newest first and updates existing ones in place", () => {
    let v = applyUploadEvent(emptyView, { type: "job", job: job({ id: 1 }) });
    v = applyUploadEvent(v, { type: "job", job: job({ id: 2 }) });
    expect(v.jobs.map((j) => j.id)).toEqual([2, 1]);
    v = applyUploadEvent(v, { type: "job", job: job({ id: 1, state: "uploading", bytesSent: 500 }) });
    expect(v.jobs.map((j) => [j.id, j.state])).toEqual([[2, "queued"], [1, "uploading"]]);
  });

  it("keeps only the newest N jobs", () => {
    let v = emptyView;
    for (let i = 1; i <= 5; i++) v = applyUploadEvent(v, { type: "job", job: job({ id: i }) }, 3);
    expect(v.jobs.map((j) => j.id)).toEqual([5, 4, 3]);
  });

  it("tracks counts and connectivity", () => {
    let v = applyUploadEvent(emptyView, { type: "counts", counts: { pending: 4, done: 2, failed: 1 } });
    v = applyUploadEvent(v, { type: "online", online: false });
    expect(v.counts.pending).toBe(4);
    expect(v.online).toBe(false);
  });

  it("share pushes do not touch the list", () => {
    const v = applyUploadEvent(emptyView, { type: "share", compositionId: 1, shareUrl: "u", qrSvg: "s" });
    expect(v).toEqual(emptyView);
  });

  it("progress is a clamped percentage; done is always 100", () => {
    expect(progressPct(job({ size: 1000, bytesSent: 250 }))).toBe(25);
    expect(progressPct(job({ size: 1000, bytesSent: 5000 }))).toBe(100);
    expect(progressPct(job({ size: 0 }))).toBe(0);
    expect(progressPct(job({ state: "done", bytesSent: 0 }))).toBe(100);
  });

  it("only failed/cancelled can be retried and only queued/uploading cancelled", () => {
    expect(["queued", "uploading", "completing", "done", "failed", "cancelled"].map((s) => canRetry(job({ state: s as UploadJob["state"] })))).toEqual([false, false, false, false, true, true]);
    expect(["queued", "uploading", "completing", "done", "failed", "cancelled"].map((s) => canCancel(job({ state: s as UploadJob["state"] })))).toEqual([true, true, false, false, false, false]);
  });

  it("every state has a translation", () => {
    for (const s of ["queued", "uploading", "completing", "done", "failed", "cancelled"] as const) {
      expect(dictionaries.es[stateKey(s)]).toBeTruthy();
    }
  });
});
