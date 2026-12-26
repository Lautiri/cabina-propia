import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { loadSettings } from "../lib/booth/api";
import {
  getStartGate,
  limitMessageKey,
  loadEffectiveSettings,
  parseEffectiveSettings,
  type EffectiveSettings,
  type LimitCode,
} from "../lib/booth/events";
import { reportFleetState } from "../lib/fleet";
import { makeT } from "../lib/booth/i18n";
import { isOperatorShortcut, isTopLeftCorner, registerCornerTap } from "../lib/booth/operator";
import { DEFAULT_SETTINGS, type BoothSettings } from "../lib/booth/settings";
import { listCameras } from "../lib/camera";
import { listLayouts } from "../lib/compositor";
import { getUploadCounts, subscribeUploads } from "../lib/booth/uploads";
import { defaultMode, resolveLaunch } from "../lib/mirror/launcher";
import { loadLastMode, loadScript, rememberMode } from "../lib/mirror/api";
import { DEFAULT_SCRIPT, type MirrorScript } from "../lib/mirror/script";
import type { AppMode } from "../lib/mirror/settings";
import MirrorGuest from "../mirror/MirrorGuest";
import Launcher from "./Launcher";
import TriggerDiagnostics from "./TriggerDiagnostics";
import EventsScreen from "./EventsScreen";
import LivePreview from "./LivePreview";
import PinDialog from "./PinDialog";
import SettingsScreen from "./SettingsScreen";
import StatsScreen from "./StatsScreen";
import ManualConsole from "./manual/ManualConsole";
import UploadsScreen from "./UploadsScreen";
import {
  CapturingScreen,
  ClipProcessingScreen,
  ClipReviewScreen,
  CountdownScreen,
  ErrorScreen,
  IdleScreen,
  ProgressScreen,
  RecordingScreen,
  ReviewScreen,
  SelectScreen,
  ThanksScreen,
} from "./screens";
import { useBooth } from "./useBooth";
import { useShareQr } from "./useShareQr";
import "@fontsource/anton/400.css";
import "@fontsource/plus-jakarta-sans/400.css";
import "@fontsource/plus-jakarta-sans/500.css";
import "@fontsource/plus-jakarta-sans/600.css";
import "@fontsource/plus-jakarta-sans/700.css";
import "@fontsource/plus-jakarta-sans/800.css";
import "../ui/tokens.css";
import "../ui/ui.css";
import "./booth.css";
import "./operator.css";
import "./guest.css";

type View = "booth" | "pin" | "manual" | "settings" | "events" | "stats" | "uploads" | "diagnostics";

/** What the app is showing: the launcher, or one of the two guest experiences. */
type Shell = "launcher" | AppMode;

/** Phases where the guest should see the live camera behind the UI. */
const SHOWS_PREVIEW = new Set(["idle", "countdown", "capturing", "recording"]);

export default function BoothApp() {
  /** Global settings: what the operator edits. */
  const [settings, setSettings] = useState<BoothSettings | null>(null);
  /** Global settings overlaid with the active event: what the guest flow runs with. */
  const [flow, setFlow] = useState<EffectiveSettings | null>(null);
  const [slots, setSlots] = useState(3);
  const [firstCamera, setFirstCamera] = useState<string | undefined>();
  const [view, setView] = useState<View>("booth");
  const [statsEventId, setStatsEventId] = useState<number | null>(null);
  const [pendingUploads, setPendingUploads] = useState(0);
  const [shell, setShell] = useState<Shell | null>(null);
  const [script, setScript] = useState<MirrorScript>(DEFAULT_SCRIPT);
  const booting = useRef(true);

  // Badge of the operator menu: initial count, then pushes (no polling).
  useEffect(() => {
    void getUploadCounts().then((c) => setPendingUploads(c.pending), () => undefined);
    return subscribeUploads((e) => {
      if (e.type === "counts") setPendingUploads(e.counts.pending);
    });
  }, []);

  const refresh = useCallback(async () => {
    const s = await loadSettings().catch(() => DEFAULT_SETTINGS);
    const eff = await loadEffectiveSettings().catch(() => parseEffectiveSettings(s));
    setSettings(s);
    setFlow(eff);
    setScript(await loadScript());
    if (booting.current) {
      // Only the first load decides between launcher and auto-start; later refreshes keep the current mode.
      booting.current = false;
      const launch = resolveLaunch({ autoStartLastMode: s.autoStartLastMode, lastMode: await loadLastMode(), boot: true });
      setShell(launch.screen === "mode" ? launch.mode : "launcher");
    }
    const [layouts, cameras] = await Promise.all([listLayouts().catch(() => []), listCameras().catch(() => [])]);
    setSlots(layouts.find((l) => l.id === eff.layoutId)?.photo_count ?? 3);
    setFirstCamera(cameras[0]?.id);
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  if (!settings || !flow || !shell) return <div className="booth" />;
  return (
    <Booth
      settings={settings}
      flow={flow}
      slots={slots}
      deviceId={flow.cameraDeviceId ?? firstCamera}
      shell={shell}
      setShell={setShell}
      script={script}
      view={view}
      setView={setView}
      statsEventId={statsEventId}
      setStatsEventId={setStatsEventId}
      pendingUploads={pendingUploads}
      onSaved={(s) => {
        setSettings(s);
        void refresh();
      }}
      onRefresh={() => void refresh()}
    />
  );
}

interface BoothProps {
  shell: Shell;
  setShell: (s: Shell) => void;
  script: MirrorScript;
  settings: BoothSettings;
  flow: EffectiveSettings;
  slots: number;
  deviceId: string | undefined;
  view: View;
  setView: (v: View) => void;
  statsEventId: number | null;
  setStatsEventId: (id: number | null) => void;
  pendingUploads: number;
  onSaved: (s: BoothSettings) => void;
  onRefresh: () => void;
}

function Booth({ shell, setShell, script, settings, flow, slots, deviceId, view, setView, statsEventId, setStatsEventId, pendingUploads, onSaved, onRefresh }: BoothProps) {
  const [gate, setGate] = useState<LimitCode | null>(null);
  // What the PIN opens: the operator settings or the manual-mode console.
  const [pinTarget, setPinTarget] = useState<"settings" | "manual">("settings");
  const { state, send } = useBooth(flow, slots, deviceId, setGate);
  const qr = useShareQr(state.phase, state.clip ? state.clip.uploadId : state.compositionId, state.clip ? "upload" : "composition");
  // Thanks stays up longer while the QR is pending or on screen.
  useEffect(() => {
    send({ type: "shareState", share: qr.status });
  }, [qr.status, send]);
  const t = useMemo(() => makeT(flow.language), [flow.language]);
  const tOperator = useMemo(() => makeT(settings.language), [settings.language]);
  const tapsRef = useRef<number[]>([]);

  const openOperator = useCallback((target: "settings" | "manual" = "settings") => {
    send({ type: "reset" });
    setPinTarget(target);
    setView("pin");
  }, [send, setView]);

  // Manual mode is invisible to the backend: tell the fleet agent while the operator console is open.
  useEffect(() => {
    reportFleetState({ mode: view === "manual" ? "manual" : null });
  }, [view]);

  // Event limits can close the booth between guests: re-check whenever it returns to idle.
  useEffect(() => {
    if (view !== "booth" || shell === "launcher" || state.phase !== "idle") return;
    let alive = true;
    void getStartGate().then(
      (g) => alive && setGate(g.allowed ? null : g.reason),
      () => alive && setGate(null),
    );
    return () => {
      alive = false;
    };
  }, [view, shell, state.phase, flow]);

  useEffect(() => {
    const onDown = (e: PointerEvent) => {
      if (!isTopLeftCorner(e.clientX, e.clientY)) return;
      const r = registerCornerTap(tapsRef.current, Date.now());
      tapsRef.current = r.taps;
      if (r.open) openOperator();
    };
    const onKey = (e: KeyboardEvent) => {
      if (isOperatorShortcut(e)) {
        e.preventDefault();
        openOperator();
      }
    };
    window.addEventListener("pointerdown", onDown, true);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("keydown", onKey);
    };
  }, [openOperator]);

  const onCameraStatus = useCallback((ok: boolean) => send({ type: "cameraStatus", ok }), [send]);

  if (view === "settings") {
    return (
      <SettingsScreen
        initial={settings}
        onSaved={onSaved}
        onOpenEvents={() => setView("events")}
        onOpenStats={() => {
          setStatsEventId(null);
          setView("stats");
        }}
        onOpenUploads={() => setView("uploads")}
        onOpenDiagnostics={() => setView("diagnostics")}
        onSwitchMode={() => {
          send({ type: "reset" });
          setShell("launcher");
          setView("booth");
          onRefresh();
        }}
        pendingUploads={pendingUploads}
        onClose={() => {
          send({ type: "reset" });
          setView("booth");
          onRefresh();
        }}
      />
    );
  }
  if (view === "manual") {
    return <ManualConsole t={tOperator} flow={flow} deviceId={deviceId} onClose={() => { setView("booth"); onRefresh(); }} />;
  }
  if (view === "events") {
    return (
      <EventsScreen
        t={tOperator}
        onChanged={onRefresh}
        onOpenStats={(id) => {
          setStatsEventId(id);
          setView("stats");
        }}
        onClose={() => setView("settings")}
      />
    );
  }
  if (view === "uploads") {
    return <UploadsScreen t={tOperator} onClose={() => setView("settings")} />;
  }
  if (view === "diagnostics") {
    return <TriggerDiagnostics t={tOperator} settings={settings} deviceId={deviceId} onClose={() => setView("settings")} />;
  }
  if (view === "stats") {
    return <StatsScreen t={tOperator} initialEventId={statsEventId} onClose={() => setView("settings")} />;
  }

  const blocked = gate ? t(limitMessageKey(gate)) : null;
  const pin = view === "pin" && <PinDialog t={t} onCancel={() => setView("booth")} onSuccess={() => setView(pinTarget)} />;
  if (shell === "launcher") {
    return (
      <div className="booth">
        <Launcher
          t={t}
          recommended={defaultMode(flow.mode)}
          eventName={flow.eventName}
          onStart={(mode) => {
            void rememberMode(mode).catch(() => undefined);
            setShell(mode);
          }}
          onOperator={() => openOperator()}
          onManual={() => openOperator("manual")}
        />
        {pin}
      </div>
    );
  }
  if (shell === "mirror") {
    return (
      <div className="booth">
        <MirrorGuest flow={flow} script={script} slots={slots} deviceId={deviceId} active={view === "booth"} blocked={blocked} onLimit={setGate} />
        {pin}
      </div>
    );
  }
  const props = { state, settings: flow, t, send, blocked, qr };
  const showPreview = SHOWS_PREVIEW.has(state.phase);
  const accent = flow.branding.accentColor;
  return (
    <div className={`booth phase-${state.phase}`} style={accent ? ({ "--accent": accent, "--coral": accent } as CSSProperties) : undefined}>
      <div className="preview-wrap" style={{ visibility: showPreview ? "visible" : "hidden" }}>
        <LivePreview
          deviceId={deviceId}
          width={flow.cameraWidth}
          height={flow.cameraHeight}
          mirror={flow.mirrorPreview}
          active={view === "booth"}
          onStatus={onCameraStatus}
        />
      </div>
      {state.phase === "idle" && <IdleScreen {...props} />}
      {state.phase === "countdown" && <CountdownScreen {...props} />}
      {state.phase === "capturing" && <CapturingScreen {...props} />}
      {state.phase === "recording" && <RecordingScreen {...props} />}
      {state.phase === "processing" && <ClipProcessingScreen {...props} />}
      {state.phase === "clipReview" && <ClipReviewScreen {...props} />}
      {state.phase === "reviewing" && <ReviewScreen {...props} />}
      {state.phase === "selecting" && <SelectScreen {...props} />}
      {(state.phase === "composing" || state.phase === "printing") && <ProgressScreen {...props} />}
      {state.phase === "thanks" && <ThanksScreen {...props} />}
      {state.phase === "error" && <ErrorScreen {...props} />}
      {pin}
    </div>
  );
}
