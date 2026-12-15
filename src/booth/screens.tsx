import { useEffect, useState } from "react";
import { captureThumbnailUrl } from "../lib/booth/api";
import type { TFunction } from "../lib/booth/i18n";
import type { BoothState } from "../lib/booth/machine";
import type { EffectiveSettings } from "../lib/booth/events";
import type { QrState } from "../lib/booth/shareQr";
import ClipPlayer from "./ClipPlayer";
import ProgressRing from "./ProgressRing";
import type { Send } from "./useBooth";

interface ScreenProps {
  state: BoothState;
  settings: EffectiveSettings;
  /** Translated reason the booth cannot start a session (event limits), if any. */
  blocked?: string | null;
  /** Share QR of the Thanks screen; `off` when this guest has no upload. */
  qr?: QrState;
  t: TFunction;
  send: Send;
}

/** Lazily loads thumbnails for the given capture ids and frees them on change/unmount. */
function useThumbs(ids: number[]): Record<number, string> {
  const [urls, setUrls] = useState<Record<number, string>>({});
  const key = ids.join(",");
  useEffect(() => {
    let alive = true;
    const created: string[] = [];
    void Promise.all(
      ids.map(async (id) => {
        try {
          const url = await captureThumbnailUrl(id);
          created.push(url);
          return [id, url] as const;
        } catch {
          return null;
        }
      }),
    ).then((pairs) => {
      if (alive) setUrls(Object.fromEntries(pairs.filter((p) => p !== null)));
    });
    return () => {
      alive = false;
      created.forEach((u) => URL.revokeObjectURL(u));
    };
  }, [key]);
  return urls;
}

export function IdleScreen({ state, settings, blocked, t, send }: ScreenProps) {
  const disabled = !state.cameraOk || Boolean(blocked);
  return (
    <button
      type="button"
      className="screen screen-idle"
      disabled={disabled}
      onClick={() => send({ type: "start" })}
    >
      {settings.branding.title && <span className="brand-title">{settings.branding.title}</span>}
      <span className="cta pulse">{blocked ?? (!state.cameraOk ? t("cameraUnavailable") : t("startCta"))}</span>
      {!disabled && <span className="hint">{settings.welcomeText.trim() || t("idleHint")}</span>}
    </button>
  );
}

export function CountdownScreen({ state, t }: ScreenProps) {
  const { shotIndex, countdownLeft, config } = state;
  return (
    <div className="screen screen-countdown" aria-live="assertive">
      <span className="shot-label">{t("shotOf", { n: shotIndex + 1, total: config.shots })}</span>
      <span key={`${shotIndex}-${countdownLeft}`} className="big-number">
        {countdownLeft}
      </span>
      <span className="hint">{countdownLeft <= 1 ? t("smile") : t("getReady")}</span>
    </div>
  );
}

export function CapturingScreen({ state, settings, t }: ScreenProps) {
  return (
    <div className="screen screen-countdown">
      <span className="shot-label">{t("shotOf", { n: state.shotIndex + 1, total: state.config.shots })}</span>
      {settings.flash && <div className="shutter-flash" />}
    </div>
  );
}

export function ReviewScreen({ state, t, send }: ScreenProps) {
  const thumbs = useThumbs(state.captureIds);
  const retakesLeft = state.config.maxRetakes - state.retakesUsed;
  return (
    <div className="screen screen-panel">
      <h1 className="title">{t("reviewTitle")}</h1>
      <div className="thumb-grid">
        {state.captureIds.map((id) => (
          <div key={id} className="thumb">
            {thumbs[id] && <img src={thumbs[id]} alt="" draggable={false} />}
          </div>
        ))}
      </div>
      <div className="actions">
        {retakesLeft > 0 && (
          <button type="button" className="btn btn-secondary" onClick={() => send({ type: "retake" })}>
            {t("retake")}
            <small>{t("retakesLeft", { n: retakesLeft })}</small>
          </button>
        )}
        <button type="button" className="btn btn-primary" onClick={() => send({ type: "accept" })}>
          {t("reviewAccept")}
        </button>
      </div>
    </div>
  );
}

export function SelectScreen({ state, t, send }: ScreenProps) {
  const thumbs = useThumbs(state.captureIds);
  const need = state.config.slots;
  return (
    <div className="screen screen-panel">
      <h1 className="title">{t("selectTitle", { n: need })}</h1>
      <div className="thumb-grid">
        {state.captureIds.map((id) => {
          const order = state.selected.indexOf(id);
          return (
            <button
              key={id}
              type="button"
              className={`thumb thumb-pick${order >= 0 ? " picked" : ""}`}
              aria-pressed={order >= 0}
              onClick={() => send({ type: "toggle", captureId: id })}
            >
              {thumbs[id] && <img src={thumbs[id]} alt="" draggable={false} />}
              {order >= 0 && <span className="badge">{order + 1}</span>}
            </button>
          );
        })}
      </div>
      <span className="hint">{t("selectProgress", { n: state.selected.length, total: need })}</span>
      <div className="actions">
        <button
          type="button"
          className="btn btn-primary"
          disabled={state.selected.length !== need}
          onClick={() => send({ type: "confirmSelection" })}
        >
          {t("selectConfirm")}
        </button>
      </div>
    </div>
  );
}

/** Seconds left in a video recording; other clips have a fixed short length, so the ring alone is shown. */
function recordingLabel(state: BoothState): string | undefined {
  if (state.config.experience !== "video") return undefined;
  return String(Math.max(0, Math.ceil(state.config.videoSeconds * (1 - state.clipProgress / 100))));
}

export function RecordingScreen({ state, t }: ScreenProps) {
  return (
    <div className="screen screen-recording" role="status" aria-live="polite">
      <span className="shot-label rec-label">
        <span className="rec-dot" aria-hidden="true" />
        {t("recording")}
      </span>
      <ProgressRing percent={state.clipProgress} label={recordingLabel(state)} />
      <span className="hint">{state.config.experience === "boomerang" ? t("recordingHintBoomerang") : t("recordingHint")}</span>
    </div>
  );
}

export function ClipProcessingScreen({ state, t }: ScreenProps) {
  return (
    <div className="screen screen-progress" role="status">
      <ProgressRing percent={state.clipProgress} />
      <span className="title">{t("processingClip")}</span>
    </div>
  );
}

export function ClipReviewScreen({ state, t, send }: ScreenProps) {
  const retakesLeft = state.config.maxRetakes - state.retakesUsed;
  return (
    <div className="screen screen-panel">
      <h1 className="title">{t("clipReviewTitle")}</h1>
      {state.clip && <ClipPlayer clip={state.clip} className="clip-player" />}
      <div className="actions">
        {retakesLeft > 0 && (
          <button type="button" className="btn btn-secondary" onClick={() => send({ type: "retake" })}>
            {t("retake")}
            <small>{t("retakesLeft", { n: retakesLeft })}</small>
          </button>
        )}
        <button type="button" className="btn btn-primary" onClick={() => send({ type: "accept" })}>
          {t("clipAccept")}
        </button>
      </div>
    </div>
  );
}

export function ProgressScreen({ state, t }: ScreenProps) {
  return (
    <div className="screen screen-progress" role="status">
      <div className="spinner" />
      <span className="title">{state.phase === "printing" ? t("printing") : t("composing")}</span>
    </div>
  );
}

export function ThanksScreen({ state, settings, t, qr }: ScreenProps) {
  const warning =
    state.printWarning === "paperOut"
      ? t("warnPaperOut")
      : state.printWarning === "limit"
        ? t("warnPrintLimit")
        : state.printWarning === "other"
          ? t("warnPrintOther")
          : null;
  return (
    <div className="screen screen-thanks">
      <span className="cta">{t("thanksTitle")}</span>
      <span className="hint">{settings.thanksText.trim() || t(state.clip ? "thanksClipBody" : "thanksBody")}</span>
      {settings.phoneText.trim() && <span className="hint">{settings.phoneText}</span>}
      {qr?.status === "ready" && (
        <div className="share-qr">
          <div className="share-qr-code" role="img" aria-label={t("shareScan")} dangerouslySetInnerHTML={{ __html: qr.qrSvg }} />
          <span className="hint">{t("shareScan")}</span>
        </div>
      )}
      {qr?.status === "pending" && (
        <div className="share-qr" role="status">
          <div className="spinner" />
          <span className="hint">{t("shareUploading")}</span>
        </div>
      )}
      {qr?.status === "offline" && <p className="notice">{t("shareOffline")}</p>}
      {warning && (
        <p className="notice" role="alert">
          {warning}
        </p>
      )}
    </div>
  );
}

export function ErrorScreen({ state, t, send }: ScreenProps) {
  return (
    <div className="screen screen-progress" role="alert">
      <span className="title">{state.error === "compose" ? t("errCompose") : state.error === "clip" ? t("errClip") : t("errCamera")}</span>
      <div className="actions">
        <button type="button" className="btn btn-secondary" onClick={() => send({ type: "reset" })}>
          {t("errBack")}
        </button>
        <button type="button" className="btn btn-primary" onClick={() => send({ type: "retry" })}>
          {t("errRetry")}
        </button>
      </div>
    </div>
  );
}
