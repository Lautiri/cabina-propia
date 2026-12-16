import { useEffect, useState } from "react";
import { captureThumbnailUrl } from "../lib/booth/api";
import type { TFunction } from "../lib/booth/i18n";
import type { BoothState } from "../lib/booth/machine";
import type { EffectiveSettings } from "../lib/booth/events";
import type { QrState } from "../lib/booth/shareQr";
import ClipPlayer from "./ClipPlayer";
import { GuestButton, GuestChip, Sticker } from "./GuestParts";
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

/** Inline camera glyph for the idle call to action (no external assets). */
function CameraIcon() {
  return (
    <svg className="g-cta-icon" viewBox="0 0 48 48" aria-hidden="true">
      <path
        d="M17 9l-3 5H8a4 4 0 0 0-4 4v18a4 4 0 0 0 4 4h32a4 4 0 0 0 4-4V18a4 4 0 0 0-4-4h-6l-3-5H17z"
        fill="none"
        stroke="currentColor"
        strokeWidth="3.5"
        strokeLinejoin="round"
      />
      <circle cx="24" cy="26" r="7.5" fill="none" stroke="currentColor" strokeWidth="3.5" />
    </svg>
  );
}

export function IdleScreen({ state, settings, blocked, t, send }: ScreenProps) {
  const disabled = !state.cameraOk || Boolean(blocked);
  return (
    <button type="button" className="g-screen g-idle" disabled={disabled} onClick={() => send({ type: "start" })}>
      {settings.branding.title && <Sticker className="g-brand">{settings.branding.title}</Sticker>}
      {disabled ? (
        <span className="g-pause-card" role="status">
          {blocked ?? t("cameraUnavailable")}
        </span>
      ) : (
        <>
          <span className="g-cta">
            <CameraIcon />
            <span>{t("startCta")}</span>
          </span>
          <GuestChip className="g-hint-chip">{settings.welcomeText.trim() || t("idleHint")}</GuestChip>
        </>
      )}
    </button>
  );
}

export function CountdownScreen({ state, t }: ScreenProps) {
  const { shotIndex, countdownLeft, config } = state;
  return (
    <div className="g-screen g-shoot" aria-live="assertive">
      <GuestChip tone="live" className="g-top-chip">
        {t("shotOf", { n: shotIndex + 1, total: config.shots })}
      </GuestChip>
      <span key={`${shotIndex}-${countdownLeft}`} className="g-count">
        {countdownLeft}
      </span>
      <div className="g-bar">{countdownLeft <= 1 ? t("smile") : t("getReady")}</div>
    </div>
  );
}

export function CapturingScreen({ state, settings, t }: ScreenProps) {
  return (
    <div className="g-screen g-shoot">
      <GuestChip tone="live" className="g-top-chip">
        {t("shotOf", { n: state.shotIndex + 1, total: state.config.shots })}
      </GuestChip>
      {settings.flash && <div className="g-flash" />}
    </div>
  );
}

/** Cancel / back to the start; the machine resets from any guest phase. */
function BackButton({ t, send }: Pick<ScreenProps, "t" | "send">) {
  return (
    <GuestButton variant="ghost" onClick={() => send({ type: "reset" })}>
      {t("errBack")}
    </GuestButton>
  );
}

export function ReviewScreen({ state, t, send }: ScreenProps) {
  const thumbs = useThumbs(state.captureIds);
  const retakesLeft = state.config.maxRetakes - state.retakesUsed;
  return (
    <div className="g-screen g-panel">
      <h1 className="g-title">{t("reviewTitle")}</h1>
      <div className="g-thumbs">
        {state.captureIds.map((id) => (
          <div key={id} className="g-thumb">
            {thumbs[id] && <img src={thumbs[id]} alt="" draggable={false} />}
          </div>
        ))}
      </div>
      <div className="g-actions">
        {retakesLeft > 0 && (
          <GuestButton variant="secondary" note={t("retakesLeft", { n: retakesLeft })} onClick={() => send({ type: "retake" })}>
            {t("retake")}
          </GuestButton>
        )}
        <GuestButton onClick={() => send({ type: "accept" })}>{t("reviewAccept")}</GuestButton>
      </div>
      <BackButton t={t} send={send} />
    </div>
  );
}

export function SelectScreen({ state, t, send }: ScreenProps) {
  const thumbs = useThumbs(state.captureIds);
  const need = state.config.slots;
  return (
    <div className="g-screen g-panel">
      <h1 className="g-title">{t("selectTitle", { n: need })}</h1>
      <div className="g-thumbs">
        {state.captureIds.map((id) => {
          const order = state.selected.indexOf(id);
          return (
            <button
              key={id}
              type="button"
              className={`g-thumb g-pick${order >= 0 ? " picked" : ""}`}
              aria-pressed={order >= 0}
              onClick={() => send({ type: "toggle", captureId: id })}
            >
              {thumbs[id] && <img src={thumbs[id]} alt="" draggable={false} />}
              {order >= 0 && <Sticker className="g-pick-badge">{order + 1}</Sticker>}
            </button>
          );
        })}
      </div>
      <GuestChip className="g-count-chip">{t("selectProgress", { n: state.selected.length, total: need })}</GuestChip>
      <div className="g-actions">
        <GuestButton disabled={state.selected.length !== need} onClick={() => send({ type: "confirmSelection" })}>
          {t("selectConfirm")}
        </GuestButton>
      </div>
      <BackButton t={t} send={send} />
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
    <div className="g-screen g-shoot g-recording" role="status" aria-live="polite">
      <GuestChip tone="rec" className="g-top-chip">
        {t("recording")}
      </GuestChip>
      <div className="g-ring-on-stage">
        <ProgressRing percent={state.clipProgress} label={recordingLabel(state)} />
      </div>
      <div className="g-bar">{state.config.experience === "boomerang" ? t("recordingHintBoomerang") : t("recordingHint")}</div>
    </div>
  );
}

export function ClipProcessingScreen({ state, t }: ScreenProps) {
  return (
    <div className="g-screen g-panel g-wait" role="status">
      <ProgressRing percent={state.clipProgress} />
      <span className="g-title g-breathe">{t("processingClip")}</span>
    </div>
  );
}

export function ClipReviewScreen({ state, t, send }: ScreenProps) {
  const retakesLeft = state.config.maxRetakes - state.retakesUsed;
  return (
    <div className="g-screen g-panel">
      <h1 className="g-title">{t("clipReviewTitle")}</h1>
      {state.clip && <ClipPlayer clip={state.clip} className="g-clip" />}
      <div className="g-actions">
        {retakesLeft > 0 && (
          <GuestButton variant="secondary" note={t("retakesLeft", { n: retakesLeft })} onClick={() => send({ type: "retake" })}>
            {t("retake")}
          </GuestButton>
        )}
        <GuestButton onClick={() => send({ type: "accept" })}>{t("clipAccept")}</GuestButton>
      </div>
      <BackButton t={t} send={send} />
    </div>
  );
}

export function ProgressScreen({ state, t }: ScreenProps) {
  return (
    <div className="g-screen g-panel g-wait" role="status">
      <div className="g-spinner" aria-hidden="true" />
      <span className="g-title g-breathe">{state.phase === "printing" ? t("printing") : t("composing")}</span>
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
    <div className="g-screen g-panel g-thanks">
      <div className="g-thanks-copy">
        <Sticker className="g-thanks-sticker">{t("thanksTitle")}</Sticker>
        <p className="g-lead">{settings.thanksText.trim() || t(state.clip ? "thanksClipBody" : "thanksBody")}</p>
        {settings.phoneText.trim() && <p className="g-lead g-phone">{settings.phoneText}</p>}
        {qr?.status === "offline" && <p className="g-note">{t("shareOffline")}</p>}
        {warning && (
          <p className="g-note warn" role="alert">
            {warning}
          </p>
        )}
      </div>
      {qr?.status === "ready" && (
        <div className="g-qr">
          <div className="g-qr-card" role="img" aria-label={t("shareScan")} dangerouslySetInnerHTML={{ __html: qr.qrSvg }} />
          <p className="g-qr-text">{t("shareScan")}</p>
        </div>
      )}
      {qr?.status === "pending" && (
        <div className="g-qr" role="status">
          <div className="g-spinner" aria-hidden="true" />
          <p className="g-qr-text">{t("shareUploading")}</p>
        </div>
      )}
    </div>
  );
}

export function ErrorScreen({ state, t, send }: ScreenProps) {
  return (
    <div className="g-screen g-panel" role="alert">
      <h1 className="g-title">{state.error === "compose" ? t("errCompose") : state.error === "clip" ? t("errClip") : t("errCamera")}</h1>
      <div className="g-actions">
        <GuestButton variant="secondary" onClick={() => send({ type: "reset" })}>
          {t("errBack")}
        </GuestButton>
        <GuestButton onClick={() => send({ type: "retry" })}>{t("errRetry")}</GuestButton>
      </div>
    </div>
  );
}
