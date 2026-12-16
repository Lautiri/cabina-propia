import { useEffect, useReducer } from "react";
import type { TFunction } from "../lib/booth/i18n";
import type { BoothSettings } from "../lib/booth/settings";
import { initialDiag, reduceDiag } from "../lib/mirror/diagnostics";
import { setTriggerDiagnostics, shouldForwardKey, startTriggers, triggerKey } from "../lib/mirror/triggers";
import LivePreview from "./LivePreview";
import EmptyState from "../ui/EmptyState";
import StatusChip from "../ui/StatusChip";
import TopBar from "../ui/TopBar";

interface Props {
  t: TFunction;
  /** Saved settings: the sources and ROI that the mirror will really use. */
  settings: BoothSettings;
  deviceId: string | undefined;
  onClose: () => void;
}

/**
 * Operator calibration: runs the real trigger sources, shows every trigger as it arrives and the live
 * motion score of the presence detector over the camera view (with the region of interest).
 */
export default function TriggerDiagnostics({ t, settings, deviceId, onClose }: Props) {
  const [diag, dispatch] = useReducer(reduceDiag, initialDiag);
  const m = settings.mirror;

  useEffect(() => {
    let stop: (() => Promise<void>) | null = null;
    let cancelled = false;
    startTriggers(dispatch).then(
      async (s) => {
        if (cancelled) return void s();
        stop = s;
        await setTriggerDiagnostics(true).catch(() => undefined);
      },
      () => undefined,
    );
    const onKey = (e: KeyboardEvent) => {
      if (shouldForwardKey(e)) void triggerKey(e.key).catch(() => undefined);
    };
    window.addEventListener("keydown", onKey);
    return () => {
      cancelled = true;
      window.removeEventListener("keydown", onKey);
      void setTriggerDiagnostics(false).catch(() => undefined);
      if (stop) void stop().catch(() => undefined);
    };
  }, []);

  const roi = m.presenceRoi;
  const sourceName = (s: string) => (s === "keyboard" ? t("triggerKeyboard") : s === "serial" ? t("triggerSerial") : t("triggerPresence"));
  return (
    <main className="settings op-settings">
      <TopBar eyebrow={t("diagEvents")} title={t("diagTitle")} backLabel={t("settingsClose")} onBack={onClose} />
      <div className="op-grid">
      <section>
        <p className="notice">{t("diagKeyHint")}</p>
        {m.sources.includes("presence") && (
          <>
            <div className="diag-preview">
              <LivePreview
                deviceId={deviceId}
                width={settings.cameraWidth}
                height={settings.cameraHeight}
                mirror={settings.mirrorPreview}
                active
                onStatus={() => undefined}
              />
              <div
                className="diag-roi"
                style={{ left: `${roi.x * 100}%`, top: `${roi.y * 100}%`, width: `${roi.w * 100}%`, height: `${roi.h * 100}%` }}
              />
            </div>
            <p className="op-score-line">
              {t("diagScore")}: <strong>{Math.round(diag.score * 100)}%</strong>{" "}
              <StatusChip tone={diag.present ? "done" : "neutral"} label={diag.present ? t("diagPresent") : t("diagAbsent")} />
            </p>
            <div className="diag-score" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(diag.score * 100)}>
              <div className="diag-score-fill" style={{ transform: `scaleX(${diag.score})` }} />
            </div>
          </>
        )}
        {m.sources.includes("serial") && diag.serialConnected !== null && (
          <p role="status">
            <StatusChip tone={diag.serialConnected ? "done" : "error"} label={diag.serialConnected ? t("diagLinkUp") : t("diagLinkDown")} />
          </p>
        )}
      </section>
      <section>
        <h2>{t("diagEvents")}</h2>
        {diag.log.length === 0 ? (
          <EmptyState title={t("diagNoEvents")} />
        ) : (
          <ul className="diag-log">
            {diag.log.map((e) => (
              <li key={e.id}>
                {t("diagTriggerFrom", { source: sourceName(e.source) })}
                {e.detail ? ` (${e.detail})` : ""}
              </li>
            ))}
          </ul>
        )}
      </section>
      </div>
    </main>
  );
}
