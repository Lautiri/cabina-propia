import { useCallback, useEffect, useMemo, type CSSProperties } from "react";
import type { EffectiveSettings, LimitCode } from "../lib/booth/events";
import { makeT, type TKey } from "../lib/booth/i18n";
import LivePreview from "../booth/LivePreview";
import ClipPlayer from "../booth/ClipPlayer";
import ProgressRing from "../booth/ProgressRing";
import { useShareQr } from "../booth/useShareQr";
import type { MirrorScript } from "../lib/mirror/script";
import { shouldForwardKey, startTriggers, triggerKey, type TriggerMessage } from "../lib/mirror/triggers";
import { useMirror } from "./useMirror";
import "../ui/tokens.css";
import "./mirror.css";

interface Props {
  flow: EffectiveSettings;
  script: MirrorScript;
  slots: number;
  deviceId: string | undefined;
  /** False while an operator screen is on top: triggers are released and key presses are not forwarded. */
  active: boolean;
  /** Message of an event limit that stops new sessions, if any. */
  blocked: string | null;
  onLimit: (code: LimitCode) => void;
}

/** Phases where the guest should see the live (mirrored) camera. */
const SHOWS_PREVIEW = new Set(["attract", "script", "capturing", "recording", "cooldown"]);

/** The key of a text-bearing plan step; the dictionary guarantees it exists (the script was validated). */
const asKey = (k: string | null) => (k ?? "mirrorGreeting") as TKey;

export default function MirrorGuest({ flow, script, slots, deviceId, active, blocked, onLimit }: Props) {
  const { state, send, revealUrl } = useMirror(flow, script, slots, deviceId, onLimit);
  const qr = useShareQr(state.phase, state.clip ? state.clip.uploadId : state.compositionId, state.clip ? "upload" : "composition");
  const t = useMemo(() => makeT(flow.language), [flow.language]);

  useEffect(() => {
    send({ type: "shareState", share: qr.status });
  }, [qr.status, send]);

  // The operator opening the settings resets the guest flow.
  useEffect(() => {
    if (!active) send({ type: "reset" });
  }, [active, send]);

  // Triggers: one Rust-side stream (button, serial, presence). The webview only forwards key presses.
  useEffect(() => {
    if (!active) return;
    let stop: (() => Promise<void>) | null = null;
    let cancelled = false;
    const onMessage = (m: TriggerMessage) => {
      if (m.type === "trigger") send({ type: "trigger" });
    };
    startTriggers(onMessage).then(
      (s) => {
        if (cancelled) void s();
        else stop = s;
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
      if (stop) void stop().catch(() => undefined);
    };
  }, [active, send]);

  const onCameraStatus = useCallback((ok: boolean) => send({ type: "cameraStatus", ok }), [send]);

  const step = state.config.plan[state.stepIndex];
  const accent = flow.branding.accentColor;
  const warning =
    state.printWarning === "paperOut"
      ? t("warnPaperOut")
      : state.printWarning === "limit"
        ? t("warnPrintLimit")
        : state.printWarning === "other"
          ? t("warnPrintOther")
          : null;

  return (
    <div className={`mirror phase-${state.phase}`} style={accent ? ({ "--accent": accent } as CSSProperties) : undefined}>
      <div className="mirror-preview" style={{ visibility: SHOWS_PREVIEW.has(state.phase) ? "visible" : "hidden" }}>
        <LivePreview
          deviceId={deviceId}
          width={flow.cameraWidth}
          height={flow.cameraHeight}
          mirror={flow.mirrorPreview}
          active={active}
          onStatus={onCameraStatus}
        />
      </div>

      {state.phase === "attract" && (
        <div className="mirror-screen mirror-attract" role="status">
          {!blocked && state.cameraOk && <span className="mirror-sweep" aria-hidden="true" />}
          {blocked ? (
            <span className="mirror-title">{blocked}</span>
          ) : state.cameraOk ? (
            <>
              <span className="mirror-title mirror-pulse">{t("mirrorAttract")}</span>
              <span className="mirror-hint">{flow.welcomeText.trim() || t("mirrorAttractHint")}</span>
            </>
          ) : (
            <span className="mirror-title">{t("mirrorUnavailable")}</span>
          )}
        </div>
      )}

      {state.phase === "script" && step && (
        <div className="mirror-screen" role="status">
          {step.kind === "count" ? (
            <span key={state.stepIndex} className="mirror-count">
              {step.n}
            </span>
          ) : (
            <span key={state.stepIndex} className={`mirror-title mirror-pop${step.kind === "pose" ? " mirror-pose" : ""}`}>
              {t(asKey(step.textKey))}
            </span>
          )}
          {step.shot >= 0 && (
            <span className="mirror-chip">{t("shotOf", { n: step.shot + 1, total: state.config.shots })}</span>
          )}
        </div>
      )}

      {state.phase === "capturing" && flow.flash && <div key={state.stepIndex} className="mirror-flash" />}

      {state.phase === "recording" && (
        <div className="mirror-screen mirror-recording" role="status" aria-live="polite">
          <ProgressRing percent={state.clipProgress} />
          <span className="mirror-hint">{t("recording")}</span>
        </div>
      )}

      {state.phase === "processing" && (
        <div className="mirror-screen" role="status">
          <ProgressRing percent={state.clipProgress} />
          <span className="mirror-hint">{t("processingClip")}</span>
        </div>
      )}

      {state.phase === "composing" && (
        <div className="mirror-screen" role="status">
          <div className="mirror-spinner" aria-hidden="true" />
          <span className="mirror-hint">{t("composing")}</span>
        </div>
      )}

      {state.phase === "reveal" && (
        <div className="mirror-screen mirror-reveal">
          <span className="mirror-title mirror-pop">{t("mirrorRevealTitle")}</span>
          {state.clip ? (
            <ClipPlayer clip={state.clip} className="mirror-strip" />
          ) : (
            revealUrl && <img className="mirror-strip" src={revealUrl} alt="" />
          )}
        </div>
      )}

      {state.phase === "thanks" && (
        <div className="mirror-screen mirror-thanks">
          <span className="mirror-title">{t("thanksTitle")}</span>
          <span className="mirror-hint">{flow.thanksText.trim() || t(state.clip ? "thanksClipBody" : "thanksBody")}</span>
          {flow.phoneText.trim() && <span className="mirror-hint">{flow.phoneText}</span>}
          {qr.status === "ready" && (
            <div className="mirror-qr">
              <div className="mirror-qr-code" role="img" aria-label={t("shareScan")} dangerouslySetInnerHTML={{ __html: qr.qrSvg }} />
              <span className="mirror-qr-caption">{t("shareScan")}</span>
            </div>
          )}
          {qr.status === "pending" && (
            <div className="mirror-qr" role="status">
              <div className="mirror-spinner" aria-hidden="true" />
              <span className="mirror-hint">{t("shareUploading")}</span>
            </div>
          )}
          {qr.status === "offline" && <p className="mirror-notice">{t("shareOffline")}</p>}
          {warning && (
            <p className="mirror-notice" role="alert">
              {warning}
            </p>
          )}
        </div>
      )}

      {state.phase === "error" && (
        <div className="mirror-screen mirror-error" role="alert">
          <span className="mirror-title">{state.error === "compose" ? t("errCompose") : state.error === "clip" ? t("errClip") : t("errCamera")}</span>
        </div>
      )}
    </div>
  );
}
