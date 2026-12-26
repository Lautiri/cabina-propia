/** The guest booth: live camera plus the screen of the current phase, themed by the event. */
import { useCallback, useEffect, useMemo, type CSSProperties } from "react";
import type { EffectiveSettings } from "../lib/booth/events";
import { makeT } from "../lib/booth/i18n";
import { showDurationMs, willPrint, type BoothState } from "../lib/booth/machine";
import { combinedShare, type QrState } from "../lib/booth/shareQr";
import { resolveTheme, themeVars } from "../lib/booth/theme";
import LivePreview from "./LivePreview";
import QuickAccess, { useQuickSettings } from "./QuickSettings";
import SessionShow from "./SessionShow";
import {
  CapturingScreen,
  ClipProcessingScreen,
  ClipReviewScreen,
  CountdownScreen,
  ErrorScreen,
  IdleScreen,
  printWarningText,
  ProgressScreen,
  RecordingScreen,
  ReviewScreen,
  SelectScreen,
  ThanksScreen,
} from "./screens";
import { useAdvanceKey } from "./useAdvanceKey";
import type { Send } from "./useBooth";
import { useEventOverlay } from "./useEventOverlay";
import { useShareQr } from "./useShareQr";

/** Phases where the guest should see the live camera behind the UI. */
const SHOWS_PREVIEW = new Set(["idle", "countdown", "capturing", "recording"]);

interface Props {
  state: BoothState;
  flow: EffectiveSettings;
  send: Send;
  deviceId: string | undefined;
  /** False while an operator screen replaces the guest flow. */
  active: boolean;
  blocked: string | null;
  /** Share code of the strip or clip. */
  qr: QrState;
  onCameraStatus: (ok: boolean) => void;
  /** Settings changed from the quick panel: reload them. */
  onApplied: () => void;
  onEditDesign: () => void;
  onExit: () => void;
}

export default function GuestBooth({ state, flow, send, deviceId, active, blocked, qr, onCameraStatus, onApplied, onEditDesign, onExit }: Props) {
  const quick = useQuickSettings(flow, onApplied);
  const settings = quick.view;
  const t = useMemo(() => makeT(settings.language), [settings.language]);
  const art = useEventOverlay(settings.eventId, settings.designRemoteId);
  const videoQr = useShareQr(state.phase, state.sessionClip?.uploadId ?? null, "upload");
  // The final screen stays up longer while a code (photos or video) is pending or on screen.
  const share = combinedShare(qr, videoQr);
  const onFinalScreen = state.phase === "printing" || state.phase === "thanks";
  useEffect(() => {
    if (onFinalScreen) send({ type: "shareState", share });
  }, [onFinalScreen, share, send]);
  const busy = quick.stage !== "closed";
  const guardedSend = useCallback<Send>(
    (event) => {
      if (!(busy && event.type === "start")) send(event);
    },
    [busy, send],
  );

  const advance = useCallback(() => send({ type: "advance" }), [send]);
  useAdvanceKey(active && !busy && !(state.phase === "idle" && blocked), advance);

  const props = { state, settings, t, send: guardedSend, blocked, qr, art };
  const accent = settings.branding.accentColor;
  const style = { ...themeVars(resolveTheme(settings)), ...(accent ? { "--accent": accent, "--coral": accent } : {}) } as CSSProperties;

  return (
    <div className={`booth guest phase-${state.phase}`} style={style}>
      <div className="preview-wrap" style={{ visibility: SHOWS_PREVIEW.has(state.phase) ? "visible" : "hidden" }}>
        <LivePreview
          deviceId={deviceId}
          width={settings.cameraWidth}
          height={settings.cameraHeight}
          mirror={settings.mirrorPreview}
          active={active}
          onStatus={onCameraStatus}
        />
      </div>
      {state.phase === "idle" && (
        <>
          <IdleScreen {...props} />
          <QuickAccess t={t} quick={quick} onEditDesign={onEditDesign} onExit={onExit} />
        </>
      )}
      {state.phase === "countdown" && <CountdownScreen {...props} />}
      {state.phase === "capturing" && <CapturingScreen {...props} />}
      {state.phase === "recording" && <RecordingScreen {...props} />}
      {state.phase === "processing" && <ClipProcessingScreen {...props} />}
      {state.phase === "clipReview" && <ClipReviewScreen {...props} />}
      {state.phase === "reviewing" && <ReviewScreen {...props} />}
      {state.phase === "selecting" && <SelectScreen {...props} />}
      {state.phase === "composing" && <ProgressScreen {...props} />}
      {state.phase === "printing" && (
        <SessionShow
          t={t}
          since={state.phaseSince}
          durationMs={showDurationMs(state)}
          printing={willPrint(state)}
          slideMs={settings.photoSlideSeconds * 1000}
          captureIds={state.captureIds}
          video={state.sessionClip}
          qr={qr}
          videoQr={videoQr}
          warning={printWarningText(state.printWarning, t)}
          notes={[settings.thanksText.trim(), settings.phoneText.trim()].filter(Boolean)}
          onDone={() => send({ type: "done" })}
        />
      )}
      {state.phase === "thanks" && <ThanksScreen {...props} />}
      {state.phase === "error" && <ErrorScreen {...props} />}
    </div>
  );
}
