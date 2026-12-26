/**
 * Quick settings of the waiting screen (booth and mirror): a small arrow, the operator PIN and a panel.
 * Changes show at once, are saved debounced on the active event (or the global settings without one)
 * and then the app reloads the effective settings.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { loadSettings, saveSettings } from "../lib/booth/api";
import { updateEventOverrides, type EffectiveSettings } from "../lib/booth/events";
import type { TFunction, TKey } from "../lib/booth/i18n";
import { createQuickSaver, toEventPatch, type QuickChanges } from "../lib/booth/quickSettings";
import { MAX_SHOT_DELAY_MS, MAX_TEXT_CHARS, PHOTO_SLIDE_SECONDS, PRINT_SHOW_SECONDS } from "../lib/booth/settings";
import PinDialog from "./PinDialog";
import { useIdleTimeout } from "./useIdleTimeout";

export type QuickStage = "closed" | "pin" | "panel";

async function persist(eventId: number | null, changes: QuickChanges): Promise<void> {
  if (eventId !== null) {
    await updateEventOverrides(eventId, toEventPatch(changes));
    return;
  }
  const result = await saveSettings({ ...(await loadSettings()), ...changes });
  if (!result.ok) throw new Error(result.issues[0]?.message ?? "invalid settings");
}

export function useQuickSettings(flow: EffectiveSettings, onApplied: () => void) {
  const [stage, setStage] = useState<QuickStage>("closed");
  const [patch, setPatch] = useState<QuickChanges>({});
  const [failed, setFailed] = useState(false);
  const live = useRef({ eventId: flow.eventId, onApplied, stage, failed });
  live.current = { eventId: flow.eventId, onApplied, stage, failed };
  // Whether the settings were reloaded since the last save.
  const reloaded = useRef(false);

  const [saver] = useState(() =>
    createQuickSaver((changes) => persist(live.current.eventId, changes), {
      onSaved: () => {
        live.current.failed = false;
        setFailed(false);
        reloaded.current = false;
        live.current.onApplied();
      },
      onError: (e) => {
        console.warn("quick settings: save failed", e);
        live.current.failed = true;
        setFailed(true);
      },
    }),
  );
  useEffect(() => () => void saver.flush(), [saver]);
  // Fresh settings replace the optimistic values once the panel is closed.
  useEffect(() => {
    reloaded.current = true;
    if (live.current.stage === "closed") setPatch({});
  }, [flow]);
  /** After closing: drops the optimistic values unless the reload that replaces them is still on its way. */
  const settle = useCallback(() => {
    // An unsaved value must not stay on the guest screen either.
    if (live.current.failed || reloaded.current) setPatch({});
  }, []);

  const view = useMemo(() => ({ ...flow, ...patch }), [flow, patch]);
  const change = useCallback(
    (changes: QuickChanges) => {
      setPatch((p) => ({ ...p, ...changes }));
      saver.change(changes);
    },
    [saver],
  );
  const close = useCallback(() => {
    setStage("closed");
    void saver.flush().then(settle);
  }, [saver, settle]);
  /** Leaves to another screen once the pending changes are stored. */
  const leave = useCallback(
    (to: () => void) => {
      void saver.flush().then(() => {
        setStage("closed");
        settle();
        to();
      });
    },
    [saver, settle],
  );
  // The PIN pad times out on its own.
  useIdleTimeout(stage === "panel", close);
  const openPin = useCallback(() => setStage("pin"), []);
  const unlock = useCallback(() => setStage("panel"), []);

  return { stage, view, failed, change, close, leave, openPin, unlock };
}

export type Quick = ReturnType<typeof useQuickSettings>;

function Stepper(props: {
  t: TFunction;
  label: TKey;
  value: number;
  min: number;
  max: number;
  step?: number;
  format?: (v: number) => string;
  onChange: (v: number) => void;
}) {
  const { t, value, min, max, step = 1, format = String, onChange } = props;
  const label = t(props.label);
  const to = (v: number) => onChange(Math.min(max, Math.max(min, v)));
  return (
    <div className="g-quick-row">
      <span>{label}</span>
      <div className="g-stepper">
        <button type="button" aria-label={`${t("quickLess")} ${label}`} disabled={value <= min} onClick={() => to(value - step)}>
          −
        </button>
        <output>{format(value)}</output>
        <button type="button" aria-label={`${t("quickMore")} ${label}`} disabled={value >= max} onClick={() => to(value + step)}>
          +
        </button>
      </div>
    </div>
  );
}

function Choice({ label, options }: { label: string; options: { text: string; on: boolean; pick: () => void }[] }) {
  return (
    <div className="g-quick-row">
      <span>{label}</span>
      <div className="g-choice" role="group" aria-label={label}>
        {options.map((o) => (
          <button key={o.text} type="button" aria-pressed={o.on} onClick={o.pick}>
            {o.text}
          </button>
        ))}
      </div>
    </div>
  );
}

interface AccessProps {
  t: TFunction;
  quick: Quick;
  onEditDesign: () => void;
  onExit: () => void;
}

/** The arrow and whatever it opened. Render only on the waiting screen. */
export default function QuickAccess({ t, quick, onEditDesign, onExit }: AccessProps) {
  const { stage, view, failed, change } = quick;
  const seconds = (v: number) => t("quickSeconds", { n: v });
  const open = stage === "panel";
  return (
    <>
      <button
        type="button"
        className="g-quick-arrow"
        aria-label={t(open ? "quickClose" : "quickOpen")}
        aria-expanded={open}
        onClick={open ? quick.close : quick.openPin}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d={open ? "M6 15l6-6 6 6" : "M6 9l6 6 6-6"} />
        </svg>
      </button>
      {stage === "pin" && <PinDialog t={t} onCancel={quick.close} onSuccess={quick.unlock} />}
      {open && (
        <>
          {/* Covers the waiting screen: nothing behind can start a session. */}
          <div className="g-quick-scrim" onClick={quick.close} />
          <div className="g-quick" role="dialog" aria-label={t("quickOpen")}>
            <div className="g-quick-nav">
              <button type="button" onClick={() => quick.leave(onEditDesign)}>
                {t("quickEditDesign")}
              </button>
              <button type="button" onClick={() => quick.leave(onExit)}>
                {t("quickExit")}
              </button>
            </div>
            {failed && (
              <p className="g-quick-error" role="alert">
                {t("quickSaveError")}
              </p>
            )}
            <label className="g-quick-field">
              <span>{t("quickScreenTitle")}</span>
              <input value={view.welcomeText} maxLength={MAX_TEXT_CHARS} onChange={(e) => change({ welcomeText: e.target.value })} />
            </label>
            <label className="g-quick-field">
              <span>{t("quickButtonText")}</span>
              <input
                value={view.startText}
                placeholder={t("startCta")}
                maxLength={MAX_TEXT_CHARS}
                onChange={(e) => change({ startText: e.target.value })}
              />
            </label>
            <Stepper t={t} label="quickCountdown" value={view.countdownSeconds} min={1} max={10} format={seconds} onChange={(v) => change({ countdownSeconds: v })} />
            <Stepper t={t} label="quickShots" value={view.shotsPerSession} min={1} max={8} onChange={(v) => change({ shotsPerSession: v })} />
            <Stepper
              t={t}
              label="quickDelay"
              value={view.delayBetweenShotsMs}
              min={0}
              max={MAX_SHOT_DELAY_MS}
              step={500}
              format={(v) => seconds(v / 1000)}
              onChange={(v) => change({ delayBetweenShotsMs: v })}
            />
            <Stepper
              t={t}
              label="quickPrintShow"
              value={view.printShowSeconds}
              {...PRINT_SHOW_SECONDS}
              step={5}
              format={seconds}
              onChange={(v) => change({ printShowSeconds: v })}
            />
            <Stepper t={t} label="quickSlide" value={view.photoSlideSeconds} {...PHOTO_SLIDE_SECONDS} format={seconds} onChange={(v) => change({ photoSlideSeconds: v })} />
            <label className="g-quick-row">
              <span>{t("quickSessionVideo")}</span>
              <input type="checkbox" role="switch" checked={view.sessionVideo} onChange={(e) => change({ sessionVideo: e.target.checked })} />
            </label>
            <Choice
              label={t("quickColors")}
              options={[
                { text: t("quickColorsDesign"), on: view.themeSource === "design", pick: () => change({ themeSource: "design" }) },
                { text: t("quickColorsVeko"), on: view.themeSource === "veko", pick: () => change({ themeSource: "veko" }) },
              ]}
            />
          </div>
        </>
      )}
    </>
  );
}
