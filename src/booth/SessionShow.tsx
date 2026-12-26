/**
 * The session show: the photos (and video) rotate with the share codes on the same screen, for the print
 * time while the strip prints or for the farewell when nothing does. Shared by the booth and the mirror.
 * It never claims the print finished: the bar is only the time the screen stays up.
 */
import { useEffect, useState } from "react";
import type { TFunction } from "../lib/booth/i18n";
import type { QrState } from "../lib/booth/shareQr";
import type { ClipResult } from "../lib/media/clip";
import ClipPlayer from "./ClipPlayer";
import { GuestButton } from "./GuestParts";
import { useThumbs } from "./useThumbs";

interface Props {
  t: TFunction;
  /** When the show started (ms since epoch). */
  since: number;
  durationMs: number;
  slideMs: number;
  captureIds: number[];
  video: ClipResult | null;
  /** Code of the photos; it may cover the whole session. */
  qr: QrState;
  videoQr: QrState;
  warning: string | null;
  /** False when nothing is printed: the show never says anything is printing. */
  printing?: boolean;
  /** Operator texts (thanks message, phone). */
  notes?: string[];
  onDone: () => void;
}

const TICK_MS = 250;
const SLIDE_MAX_EDGE = 1280;

function ShareCode({ t, qr, label, hasVideo = false }: { t: TFunction; qr: QrState; label: string | null; hasVideo?: boolean }) {
  if (qr.status === "off") return null;
  return (
    <div className="g-code">
      {qr.status === "ready" && (
        <div className="g-code-svg" role="img" aria-label={label ?? t("shareScan")} dangerouslySetInnerHTML={{ __html: qr.qrSvg }} />
      )}
      {qr.status === "pending" && <div className="g-spinner" aria-hidden="true" />}
      <p className="g-code-text">
        {label && <strong>{label}</strong>}
        {qr.status === "ready" && !label && <span>{t(qr.coversSession && hasVideo ? "shareScanBoth" : "shareScan")}</span>}
        {qr.status === "pending" && <span role="status">{t("shareUploading")}</span>}
        {qr.status === "offline" && <span>{t("shareOffline")}</span>}
      </p>
    </div>
  );
}

export default function SessionShow({ t, since, durationMs, slideMs, captureIds, video, qr, videoQr, warning, printing = true, notes = [], onDone }: Props) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), TICK_MS);
    return () => clearInterval(timer);
  }, []);
  const thumbs = useThumbs(captureIds, SLIDE_MAX_EDGE);

  const elapsed = Math.min(durationMs, Math.max(0, now - since));
  const left = Math.ceil((durationMs - elapsed) / 1000);
  const slides = captureIds.length + (video ? 1 : 0);
  const index = slides === 0 ? 0 : Math.floor(elapsed / slideMs) % slides;
  const onVideo = video !== null && index === captureIds.length;
  const covered = qr.status === "ready" && qr.coversSession === true;
  const split = !covered && videoQr.status !== "off";

  return (
    <div className="g-screen g-show">
      <h1 className="g-title g-show-title">{t(printing && !warning ? "printingTitle" : "thanksTitle")}</h1>

      {/* Every slide stays mounted so nothing is loaded again on each turn. */}
      <figure className="g-show-media">
        <div className="g-slides">
          {captureIds.map((id, i) => (
            <div key={id} className={`g-slide${i === index ? " on" : ""}`}>
              {thumbs[id] && <img src={thumbs[id]} alt="" draggable={false} />}
            </div>
          ))}
          {video && (
            <div className={`g-slide${onVideo ? " on" : ""}`}>
              <ClipPlayer clip={video} className="g-slide-video" />
            </div>
          )}
        </div>
        <figcaption>
          <span>{slides === 0 ? "" : onVideo ? t("slideVideo") : t("shotOf", { n: index + 1, total: captureIds.length })}</span>
          <span className="g-dots" aria-hidden="true">
            {Array.from({ length: slides }, (_, i) => (
              <i key={i} className={i === index ? "on" : ""} />
            ))}
          </span>
        </figcaption>
      </figure>

      <div className="g-show-side">
        <div className="g-time">
          <strong>{left === 1 ? t("secondLeft") : t("secondsLeft", { n: left })}</strong>
          <div className="g-time-track">
            <div className="g-time-fill" style={{ transform: `scaleX(${elapsed / durationMs})` }} />
          </div>
        </div>
        {warning && (
          <p className="g-note warn" role="alert">
            {warning}
          </p>
        )}
        <div className={`g-codes${split ? " split" : ""}`}>
          <ShareCode t={t} qr={qr} label={split ? t("qrPhotos") : null} hasVideo={video !== null} />
          {split && <ShareCode t={t} qr={videoQr} label={t("qrVideo")} />}
        </div>
        {notes.map((n) => (
          <p key={n} className="g-show-note">
            {n}
          </p>
        ))}
        <GuestButton variant="secondary" className="g-done" onClick={onDone}>
          {t("showDone")}
        </GuestButton>
      </div>
    </div>
  );
}
