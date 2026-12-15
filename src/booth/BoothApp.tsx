import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { loadSettings } from "../lib/booth/api";
import { makeT } from "../lib/booth/i18n";
import { isOperatorShortcut, isTopLeftCorner, registerCornerTap } from "../lib/booth/operator";
import { DEFAULT_SETTINGS, type BoothSettings } from "../lib/booth/settings";
import { listCameras } from "../lib/camera";
import { listLayouts } from "../lib/compositor";
import LivePreview from "./LivePreview";
import PinDialog from "./PinDialog";
import SettingsScreen from "./SettingsScreen";
import {
  CapturingScreen,
  CountdownScreen,
  ErrorScreen,
  IdleScreen,
  ProgressScreen,
  ReviewScreen,
  SelectScreen,
  ThanksScreen,
} from "./screens";
import { useBooth } from "./useBooth";
import "./booth.css";

type View = "booth" | "pin" | "settings";

/** Phases where the guest should see the live camera behind the UI. */
const SHOWS_PREVIEW = new Set(["idle", "countdown", "capturing"]);

export default function BoothApp() {
  const [settings, setSettings] = useState<BoothSettings | null>(null);
  const [slots, setSlots] = useState(3);
  const [firstCamera, setFirstCamera] = useState<string | undefined>();
  const [view, setView] = useState<View>("booth");

  const refresh = useCallback(async () => {
    const s = await loadSettings().catch(() => DEFAULT_SETTINGS);
    setSettings(s);
    const [layouts, cameras] = await Promise.all([listLayouts().catch(() => []), listCameras().catch(() => [])]);
    setSlots(layouts.find((l) => l.id === s.layoutId)?.photo_count ?? 3);
    setFirstCamera(cameras[0]?.id);
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  if (!settings) return <div className="booth" />;
  return (
    <Booth
      settings={settings}
      slots={slots}
      deviceId={settings.cameraDeviceId ?? firstCamera}
      view={view}
      setView={setView}
      onSaved={(s) => {
        setSettings(s);
        void refresh();
      }}
    />
  );
}

interface BoothProps {
  settings: BoothSettings;
  slots: number;
  deviceId: string | undefined;
  view: View;
  setView: (v: View) => void;
  onSaved: (s: BoothSettings) => void;
}

function Booth({ settings, slots, deviceId, view, setView, onSaved }: BoothProps) {
  const { state, send } = useBooth(settings, slots, deviceId);
  const t = useMemo(() => makeT(settings.language), [settings.language]);
  const tapsRef = useRef<number[]>([]);

  const openOperator = useCallback(() => {
    send({ type: "reset" });
    setView("pin");
  }, [send, setView]);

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
        onClose={() => {
          send({ type: "reset" });
          setView("booth");
        }}
      />
    );
  }

  const props = { state, settings, t, send };
  const showPreview = SHOWS_PREVIEW.has(state.phase);
  return (
    <div className={`booth phase-${state.phase}`}>
      <div className="preview-wrap" style={{ visibility: showPreview ? "visible" : "hidden" }}>
        <LivePreview
          deviceId={deviceId}
          width={settings.cameraWidth}
          height={settings.cameraHeight}
          mirror={settings.mirrorPreview}
          active={view === "booth"}
          onStatus={onCameraStatus}
        />
      </div>
      {state.phase === "idle" && <IdleScreen {...props} />}
      {state.phase === "countdown" && <CountdownScreen {...props} />}
      {state.phase === "capturing" && <CapturingScreen {...props} />}
      {state.phase === "reviewing" && <ReviewScreen {...props} />}
      {state.phase === "selecting" && <SelectScreen {...props} />}
      {(state.phase === "composing" || state.phase === "printing") && <ProgressScreen {...props} />}
      {state.phase === "thanks" && <ThanksScreen {...props} />}
      {state.phase === "error" && <ErrorScreen {...props} />}
      {view === "pin" && <PinDialog t={t} onCancel={() => setView("booth")} onSuccess={() => setView("settings")} />}
    </div>
  );
}
