import { useCallback, useEffect, useState } from "react";
import type { TFunction, TKey } from "../lib/booth/i18n";
import {
  applyUploadEvent,
  cancelUpload,
  canCancel,
  canRetry,
  emptyView,
  getUploadCounts,
  listUploads,
  progressPct,
  retryUpload,
  retryUploadsNow,
  stateKey,
  subscribeUploads,
  type UploadsView,
} from "../lib/booth/uploads";

interface Props {
  t: TFunction;
  onClose: () => void;
}

const KIND_KEY: Record<string, TKey> = { strip: "uploadKindStrip", photo: "uploadKindPhoto", video: "uploadKindVideo", gif: "uploadKindGif" };

/** Operator view of the Drive upload queue: live state, progress, retry and cancel. No polling: events are pushed. */
export default function UploadsScreen({ t, onClose }: Props) {
  const [view, setView] = useState<UploadsView>(emptyView);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    // Subscribe first so nothing is missed between the snapshot and the first push.
    const off = subscribeUploads((e) => setView((v) => applyUploadEvent(v, e)));
    void Promise.all([listUploads(), getUploadCounts()]).then(
      ([jobs, counts]) =>
        setView((v) => ({
          ...v,
          counts,
          jobs: [...new Map([...jobs, ...v.jobs].map((j) => [j.id, j])).values()].sort((a, b) => b.id - a.id),
        })),
      (e) => setError(String(e)),
    );
    return off;
  }, []);

  const act = useCallback(async (fn: () => Promise<unknown>) => {
    try {
      setError(null);
      await fn();
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    }
  }, []);

  return (
    <main className="settings">
      <header className="settings-head">
        <h1>
          {t("uploadsTitle")}
          {view.counts.pending > 0 && <span className="badge badge-count">{t("uploadsPending", { n: view.counts.pending })}</span>}
        </h1>
        <div className="settings-actions">
          {error && <span role="alert">{error}</span>}
          <button type="button" className="btn btn-secondary" onClick={() => void act(retryUploadsNow)}>
            {t("uploadsRetryNow")}
          </button>
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            {t("settingsClose")}
          </button>
        </div>
      </header>
      {!view.online && <p className="notice">{t("uploadsOffline")}</p>}
      {view.jobs.length === 0 && <p>{t("uploadsEmpty")}</p>}
      <ul className="upload-list">
        {view.jobs.map((j) => (
          <li key={j.id} className="upload-row">
            <div className="event-info">
              <strong>{j.fileName}</strong>
              <span>
                {t(KIND_KEY[j.kind] ?? "uploadKindPhoto")} - {t(stateKey(j.state))}
                {j.state === "uploading" ? ` ${progressPct(j)}%` : ""}
              </span>
              {j.lastError && j.state !== "done" && <span className="api-error">{j.lastError}</span>}
            </div>
            <div className="settings-actions">
              {canRetry(j) && (
                <button type="button" className="btn btn-secondary" onClick={() => void act(() => retryUpload(j.id))}>
                  {t("uploadRetry")}
                </button>
              )}
              {canCancel(j) && (
                <button type="button" className="btn btn-secondary" onClick={() => void act(() => cancelUpload(j.id))}>
                  {t("uploadCancel")}
                </button>
              )}
            </div>
            {(j.state === "uploading" || j.state === "completing") && (
              <div className="upload-bar" role="progressbar" aria-valuenow={progressPct(j)} aria-valuemin={0} aria-valuemax={100}>
                <span style={{ width: `${progressPct(j)}%` }} />
              </div>
            )}
          </li>
        ))}
      </ul>
    </main>
  );
}
