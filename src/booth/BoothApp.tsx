import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { loadSettings } from "../lib/booth/api";
import {
  getStartGate,
  listEvents,
  limitMessageKey,
  loadEffectiveSettings,
  parseEffectiveSettings,
  type EffectiveSettings,
  type EventRecord,
  type LimitCode,
} from "../lib/booth/events";
import { reportFleetState } from "../lib/fleet";
import { makeT } from "../lib/booth/i18n";
import { isOperatorShortcut, isTopLeftCorner, registerCornerTap } from "../lib/booth/operator";
import { DEFAULT_SETTINGS, type BoothSettings } from "../lib/booth/settings";
import { listCameras } from "../lib/camera";
import { effectivePhotoCount } from "../lib/booth/templateApi";
import { listLayouts } from "../lib/compositor";
import { getUploadCounts, subscribeUploads } from "../lib/booth/uploads";
import { defaultMode, resolveLaunch } from "../lib/mirror/launcher";
import { loadLastMode, loadScript, rememberMode } from "../lib/mirror/api";
import { DEFAULT_SCRIPT, type MirrorScript } from "../lib/mirror/script";
import { isAppMode, type AppMode } from "../lib/mirror/settings";
import MirrorGuest from "../mirror/MirrorGuest";
import TriggerDiagnostics from "./TriggerDiagnostics";
import PinDialog from "./PinDialog";
import ManualConsole from "./manual/ManualConsole";
import { DesignEditor } from "./editor/DesignEditor";
import OperatorShell, { type ShellRoute } from "./shell/OperatorShell";
import GuestBooth from "./GuestBooth";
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
import "./shell/shell.css";
import "./guest.css";

/** "booth" is the guest screen; everything else is behind the operator. */
type View = "booth" | "pin" | "operator" | "manual" | "diagnostics" | "editor";

export default function BoothApp() {
  /** Global settings: what the operator edits. */
  const [settings, setSettings] = useState<BoothSettings | null>(null);
  /** Global settings overlaid with the active event: what the guest flow runs with. */
  const [flow, setFlow] = useState<EffectiveSettings | null>(null);
  const [slots, setSlots] = useState(3);
  const [firstCamera, setFirstCamera] = useState<string | undefined>();
  const [view, setView] = useState<View>("booth");
  const [route, setRoute] = useState<ShellRoute>({ screen: "mode" });
  const [pendingUploads, setPendingUploads] = useState(0);
  const [shell, setShell] = useState<AppMode | null>(null);
  const [script, setScript] = useState<MirrorScript>(DEFAULT_SCRIPT);
  const booting = useRef(true);
  const refreshSeq = useRef(0);

  // Badge of the operator menu: initial count, then pushes (no polling).
  useEffect(() => {
    void getUploadCounts().then((c) => setPendingUploads(c.pending), () => undefined);
    return subscribeUploads((e) => {
      if (e.type === "counts") setPendingUploads(e.counts.pending);
    });
  }, []);

  const refresh = useCallback(async () => {
    const seq = ++refreshSeq.current;
    const s = await loadSettings().catch(() => DEFAULT_SETTINGS);
    const eff = await loadEffectiveSettings().catch(() => parseEffectiveSettings(s));
    // Read before publishing, so the flow and its photo count change together.
    const [photos, layouts] = await Promise.all([
      effectivePhotoCount(eff.eventId, eff.layoutId).catch(() => null),
      listLayouts().catch(() => []),
    ]);
    // A newer refresh already runs: this one must not overwrite it with older values.
    if (seq === refreshSeq.current) {
      setSettings(s);
      setFlow(eff);
      setSlots(photos ?? layouts.find((l) => l.id === eff.layoutId)?.photo_count ?? 3);
    }
    setScript(await loadScript());
    if (booting.current) {
      // Only the first load decides between the operator and auto-start; later refreshes keep the current mode.
      booting.current = false;
      const lastMode = await loadLastMode();
      const launch = resolveLaunch({ autoStartLastMode: s.autoStartLastMode, lastMode, boot: true });
      // Without auto-start the operator is in front, so no PIN is asked before the guest screen starts.
      if (launch.screen !== "mode") setView("operator");
      setShell(launch.screen === "mode" ? launch.mode : isAppMode(lastMode) ? lastMode : defaultMode(eff.mode));
    }
    const cameras = await listCameras().catch(() => []);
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
      route={route}
      setRoute={setRoute}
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
  shell: AppMode;
  setShell: (s: AppMode) => void;
  script: MirrorScript;
  settings: BoothSettings;
  flow: EffectiveSettings;
  slots: number;
  deviceId: string | undefined;
  view: View;
  setView: (v: View) => void;
  route: ShellRoute;
  setRoute: (r: ShellRoute) => void;
  pendingUploads: number;
  onSaved: (s: BoothSettings) => void;
  onRefresh: () => void;
}

function Booth({ shell, setShell, script, settings, flow, slots, deviceId, view, setView, route, setRoute, pendingUploads, onSaved, onRefresh }: BoothProps) {
  const [gate, setGate] = useState<LimitCode | null>(null);
  const [editing, setEditing] = useState<EventRecord | null>(null);
  const { state, send } = useBooth(flow, slots, deviceId, setGate);
  const qr = useShareQr(state.phase, state.clip ? state.clip.uploadId : state.compositionId, state.clip ? "upload" : "composition");
  // Thanks stays up longer while the QR is pending or on screen.
  useEffect(() => {
    send({ type: "shareState", share: qr.status });
  }, [qr.status, send]);
  const t = useMemo(() => makeT(flow.language), [flow.language]);
  const tOperator = useMemo(() => makeT(settings.language), [settings.language]);
  const tapsRef = useRef<number[]>([]);

  const openOperator = useCallback(() => {
    send({ type: "reset" });
    setView("pin");
  }, [send, setView]);
  /** The guest screen (or the PIN over it) is in front. */
  const guestUp = view === "booth" || view === "pin";

  // Manual mode is invisible to the backend: tell the fleet agent while the operator console is open.
  useEffect(() => {
    reportFleetState({ mode: view === "manual" ? "manual" : null });
  }, [view]);

  // Event limits can close the booth between guests: re-check whenever it returns to idle.
  useEffect(() => {
    if (view !== "booth" || state.phase !== "idle") return;
    let alive = true;
    void getStartGate().then(
      (g) => alive && setGate(g.allowed ? null : g.reason),
      () => alive && setGate(null),
    );
    return () => {
      alive = false;
    };
  }, [view, state.phase, flow]);

  useEffect(() => {
    if (!guestUp) return;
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
  }, [openOperator, guestUp]);

  const onCameraStatus = useCallback((ok: boolean) => send({ type: "cameraStatus", ok }), [send]);

  if (view === "operator") {
    return (
      <OperatorShell
        t={tOperator}
        settings={settings}
        flow={flow}
        route={route}
        setRoute={setRoute}
        mode={shell}
        setMode={(mode) => {
          void rememberMode(mode).catch(() => undefined);
          setShell(mode);
        }}
        deviceId={deviceId}
        pendingUploads={pendingUploads}
        onSaved={onSaved}
        onRefresh={onRefresh}
        onStart={() => {
          send({ type: "reset" });
          void rememberMode(shell).catch(() => undefined);
          setView("booth");
          onRefresh();
        }}
        onOpenManual={() => setView("manual")}
        onOpenDiagnostics={() => setView("diagnostics")}
        onOpenEditor={(event) => {
          setEditing(event);
          setView("editor");
        }}
      />
    );
  }
  const backToOperator = () => {
    setView("operator");
    onRefresh();
  };
  if (view === "manual") {
    return <ManualConsole t={tOperator} flow={flow} deviceId={deviceId} onClose={backToOperator} />;
  }
  if (view === "diagnostics") {
    return <TriggerDiagnostics t={tOperator} settings={settings} deviceId={deviceId} onClose={backToOperator} />;
  }
  if (view === "editor" && editing) {
    return <DesignEditor t={tOperator} event={editing} onClose={backToOperator} onSaved={onRefresh} />;
  }

  const blocked = gate ? t(limitMessageKey(gate)) : null;
  const toPanel = () => {
    send({ type: "reset" });
    setRoute(flow.eventId === null ? { screen: "events" } : { screen: "panel", eventId: flow.eventId, module: "home" });
    setView("operator");
  };
  /** Straight to the editor of the running event; without one there is no design to edit. */
  const editDesign = async () => {
    const event = await listEvents().then((all) => all.find((e) => e.id === flow.eventId), () => undefined);
    if (!event) return toPanel();
    send({ type: "reset" });
    // Closing the editor lands on the design module of this event.
    setRoute({ screen: "panel", eventId: event.id, module: "design" });
    setEditing(event);
    setView("editor");
  };
  const pin = view === "pin" && (
    <PinDialog
      t={t}
      onCancel={() => setView("booth")}
      onSuccess={toPanel}
    />
  );
  if (shell === "mirror") {
    return (
      <div className="booth">
        <MirrorGuest
          flow={flow}
          script={script}
          slots={slots}
          deviceId={deviceId}
          active={view === "booth"}
          blocked={blocked}
          onLimit={setGate}
          onApplied={onRefresh}
          onEditDesign={() => void editDesign()}
          onExit={toPanel}
        />
        {pin}
      </div>
    );
  }
  return (
    <GuestBooth
      state={state}
      flow={flow}
      send={send}
      deviceId={deviceId}
      active={view === "booth"}
      blocked={blocked}
      qr={qr}
      onCameraStatus={onCameraStatus}
      onApplied={onRefresh}
      onEditDesign={() => void editDesign()}
      onExit={toPanel}
    >
      {pin}
    </GuestBooth>
  );
}
