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
  type UploadJob,
  type UploadsView,
} from "../lib/booth/uploads";
import DataTable from "../ui/DataTable";
import EmptyState from "../ui/EmptyState";
import Pill from "../ui/Pill";
import StatusChip, { type ChipTone } from "../ui/StatusChip";
import TopBar from "../ui/TopBar";

interface Props {
  t: TFunction;
  /** Absent when the screen is a module of the panel. */
  onClose?: () => void;
}

const KIND_KEY: Record<string, TKey> = { strip: "uploadKindStrip", photo: "uploadKindPhoto", video: "uploadKindVideo", gif: "uploadKindGif" };

const STATE_TONE: Record<UploadJob["state"], ChipTone> = {
  queued: "pending",
  uploading: "active",
  completing: "active",
  done: "done",
  failed: "error",
  cancelled: "neutral",
};

/** Operator view of the Drive upload queue: live state, progress, retry and cancel. No polling: events are pushed. */
export default function UploadsScreen({ t, onClose }: Props) {
  const [view, setView] = useState<UploadsView>(emptyView);
  const [error, setError] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);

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
    ).finally(() => setLoaded(true));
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

  const rows = view.jobs.map((j) => ({
    key: j.id,
    cells: [
      <div key="f" className="op-file">
        <strong>{j.fileName}</strong>
        {j.lastError && j.state !== "done" && <span className="op-file-error">{j.lastError}</span>}
      </div>,
      t(KIND_KEY[j.kind] ?? "uploadKindPhoto"),
      <div key="s" className="op-state">
        <StatusChip tone={STATE_TONE[j.state]} label={`${t(stateKey(j.state))}${j.state === "uploading" ? ` ${progressPct(j)}%` : ""}`} />
        {(j.state === "uploading" || j.state === "completing") && (
          <div className="op-bar" role="progressbar" aria-label={j.fileName} aria-valuenow={progressPct(j)} aria-valuemin={0} aria-valuemax={100}>
            <span style={{ transform: `scaleX(${progressPct(j) / 100})` }} />
          </div>
        )}
      </div>,
      <div key="a" className="settings-actions">
        {canRetry(j) && <Pill onClick={() => void act(() => retryUpload(j.id))}>{t("uploadRetry")}</Pill>}
        {canCancel(j) && <Pill onClick={() => void act(() => cancelUpload(j.id))}>{t("uploadCancel")}</Pill>}
      </div>,
    ],
  }));

  const Root = onClose ? "main" : "div";
  return (
    <Root className={onClose ? "settings op-settings" : "op-settings"}>
      <TopBar
        eyebrow={view.counts.pending > 0 ? t("uploadsPending", { n: view.counts.pending }) : undefined}
        title={t("uploadsTitle")}
        backLabel={t("settingsClose")}
        onBack={onClose}
        actions={
          <>
            {error && <span role="alert" className="op-error-text">{error}</span>}
            <Pill variant="solid" onClick={() => void act(retryUploadsNow)}>
              {t("uploadsRetryNow")}
            </Pill>
          </>
        }
      />
      {!view.online && <p className="notice">{t("uploadsOffline")}</p>}
      {view.jobs.length === 0 && (loaded ? <EmptyState title={t("uploadsEmpty")} /> : <EmptyState tone="loading" title={t("manualLoading")} />)}
      {view.jobs.length > 0 && (
        <DataTable
          caption={t("uploadsTitle")}
          columns={[
            { key: "file", header: t("uploadColFile") },
            { key: "kind", header: t("uploadColKind") },
            { key: "state", header: t("uploadColState") },
            { key: "actions", header: "" },
          ]}
          rows={rows}
        />
      )}
    </Root>
  );
}
