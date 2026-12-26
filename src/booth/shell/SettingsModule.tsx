import { useEffect, useState, type ReactNode } from "react";
import { printTestPage, saveSettings } from "../../lib/booth/api";
import type { TFunction, TKey } from "../../lib/booth/i18n";
import { updateEventOverrides, type EventOverrides, type EventRecord } from "../../lib/booth/events";
import { validateSettings, type BoothSettings } from "../../lib/booth/settings";
import { listCameras, type CameraDevice } from "../../lib/camera";
import { listLayouts, type LayoutInfo } from "../../lib/compositor";
import { validateMirror } from "../../lib/mirror/settings";
import { listPrinters, type PrinterInfo } from "../../lib/printing";
import Pill from "../../ui/Pill";
import Stepper from "../../ui/Stepper";
import MirrorSettingsSection from "../MirrorSettings";
import { MODULE_FIELDS, type Control, type ModuleFields, type SettingsModuleId } from "./fields";
import { errorText } from "./labels";
import { diffOverrides, scopeIssues } from "./overrides";

interface Props {
  t: TFunction;
  id: SettingsModuleId;
  title: TKey;
  settings: BoothSettings;
  event: EventRecord;
  onSaved: (s: BoothSettings) => void;
  onEventChanged: (e: EventRecord) => void;
  onDirty: (dirty: boolean) => void;
  onOpenDiagnostics: () => void;
  /** Panels of the same module that save on their own. */
  children?: ReactNode;
}

const RESOLUTIONS = ["640x480", "1280x720", "1920x1080"];

/** A settings screen: event values and booth values, saved where the operator can see it. */
export default function SettingsModule({ t, id, title, settings, event, onSaved, onEventChanged, onDirty, onOpenDiagnostics, children }: Props) {
  const fields: ModuleFields = MODULE_FIELDS[id];
  const [scope, setScope] = useState<"event" | "general">("event");
  const [base, setBase] = useState({ global: settings, own: event.overrides });
  const [global, setGlobal] = useState<BoothSettings>(settings);
  const [own, setOwn] = useState<EventOverrides>(event.overrides);
  const [status, setStatus] = useState<string | null>(null);
  const [cameras, setCameras] = useState<CameraDevice[]>([]);
  const [layouts, setLayouts] = useState<LayoutInfo[]>([]);
  const [printers, setPrinters] = useState<PrinterInfo[]>([]);

  const uses = (source: string) => fields.equipment?.some((f) => f.control.kind === "select" && f.control.source === source);
  useEffect(() => {
    if (uses("camera")) void listCameras().then((v) => setCameras(v ?? []), () => undefined);
    if (uses("layout")) void listLayouts().then((v) => setLayouts(v ?? []), () => undefined);
    if (uses("printer")) void listPrinters().then((v) => setPrinters(v ?? []), () => undefined);
  }, [id]);

  const patch = diffOverrides(base.own, own);
  const eventDirty = Object.keys(patch).length > 0;
  const globalDirty = JSON.stringify(global) !== JSON.stringify(base.global);
  const dirty = eventDirty || globalDirty;
  useEffect(() => {
    onDirty(dirty);
  }, [dirty, onDirty]);

  const issues = scopeIssues(global, own);
  const mirrorErrors = Object.fromEntries(validateMirror(global.mirror).map((i) => [i.field, i.message]));

  const setG = <K extends keyof BoothSettings>(key: K, value: BoothSettings[K]) => {
    setStatus(null);
    setGlobal((g) => ({ ...g, [key]: value }));
  };
  const setO = (next: (o: EventOverrides) => EventOverrides) => {
    setStatus(null);
    setOwn(next);
  };

  async function save() {
    if (Object.keys(issues).length > 0 || Object.keys(mirrorErrors).length > 0 || !validateSettings(global).ok) {
      return setStatus(t("settingsInvalid"));
    }
    try {
      let saved = base.global;
      if (globalDirty) {
        const r = await saveSettings(global);
        if (!r.ok) return setStatus(t("settingsInvalid"));
        saved = global;
        onSaved(r.value);
      }
      if (eventDirty) onEventChanged(await updateEventOverrides(event.id, patch));
      setBase({ global: saved, own });
      setStatus(t("settingsSaved"));
    } catch (e) {
      setStatus(errorText(e));
    }
  }

  const optionLabel = (label: TKey | { text: string }) => (typeof label === "string" ? t(label) : label.text);

  function control(c: Control, label: string, value: unknown, onChange: (v: unknown) => void, placeholder?: string) {
    switch (c.kind) {
      case "stepper":
        return <Stepper label={label} value={value as number} min={c.min} max={c.max} step={c.step} onChange={onChange} />;
      case "number":
        return (
          <input
            type="number"
            className="sh-input"
            step={c.step ?? 1}
            value={Number.isNaN(value) ? "" : String(value)}
            onChange={(e) => onChange(e.target.value === "" ? Number.NaN : Number(e.target.value))}
          />
        );
      case "text":
        return (
          <input type="text" className="sh-input" maxLength={c.maxLength} placeholder={placeholder} value={(value as string) ?? ""} onChange={(e) => onChange(e.target.value)} />
        );
      case "bool":
        return <input type="checkbox" role="switch" className="sh-switch" checked={value === true} onChange={(e) => onChange(e.target.checked)} />;
      case "choice":
        return (
          <span className="sh-choices" role="group" aria-label={label}>
            {c.options.map(([v, text]) => (
              <button key={v} type="button" className="sh-choice" aria-pressed={value === v} onClick={() => onChange(v)}>
                {optionLabel(text)}
              </button>
            ))}
          </span>
        );
      case "resolution": {
        const current = `${global.cameraWidth}x${global.cameraHeight}`;
        return (
          <select
            className="sh-input"
            value={current}
            onChange={(e) => {
              const [w, h] = e.target.value.split("x").map(Number);
              setG("cameraWidth", w);
              setG("cameraHeight", h);
            }}
          >
            {[...new Set([...RESOLUTIONS, current])].map((r) => (
              <option key={r} value={r}>
                {r.replace("x", " x ")}
              </option>
            ))}
          </select>
        );
      }
      case "select": {
        const options =
          c.source === "camera"
            ? cameras.map((d) => ({ id: d.id, name: d.name }))
            : c.source === "layout"
              ? layouts.map((l) => ({ id: l.id, name: l.name }))
              : printers.map((p) => ({ id: p.name, name: p.is_default ? `${p.name} (${t("defaultPrinter")})` : p.name }));
        const current = (value as string | null) ?? "";
        const automatic =
          c.source === "camera"
            ? (cameras[0]?.name ?? t("noCameras"))
            : c.source === "printer"
              ? (printers.find((p) => p.is_default)?.name ?? printers[0]?.name ?? t("noPrinters"))
              : null;
        return (
          <select className="sh-input" value={current} onChange={(e) => onChange(e.target.value || (c.source === "layout" ? current : null))}>
            {automatic !== null && <option value="">{automatic}</option>}
            {current !== "" && !options.some((o) => o.id === current) && <option value={current}>{current}</option>}
            {options.map((o) => (
              <option key={o.id} value={o.id}>
                {o.name}
              </option>
            ))}
          </select>
        );
      }
    }
  }

  function row(key: string, label: TKey, c: Control, body: ReactNode, error?: string, extra?: ReactNode) {
    // A label element must wrap exactly one control; steppers and pill groups name themselves.
    const Tag = c.kind === "stepper" || c.kind === "choice" ? "div" : "label";
    return (
      <div key={key} className={`sh-field${error ? " invalid" : ""}`}>
        <Tag className={`sh-row${c.kind === "text" ? " stack" : ""}`}>
          {c.kind !== "stepper" && <strong>{t(label)}</strong>}
          {body}
        </Tag>
        {extra}
        {error && <span className="sh-error">{error}</span>}
      </div>
    );
  }

  const shared = fields.shared ?? [];
  const eventOnly = fields.eventOnly ?? [];
  const equipment = fields.equipment ?? [];
  const hasScope = shared.length > 0;

  const sharedRow = (f: (typeof shared)[number]) => {
    const inherited = global[f.key];
    if (scope === "general") {
      return row(f.key, f.label, f.control, control(f.control, t(f.label), inherited, (v) => setG(f.key, v as never)), issues[f.key]);
    }
    const value = own[f.key];
    const isOwn = value != null;
    const set = (v: unknown) => setO((o) => ({ ...o, [f.key]: v === "" ? null : v }));
    const shown = f.control.kind === "text" ? (value ?? "") : (value ?? inherited);
    return row(
      f.key,
      f.label,
      f.control,
      control(f.control, t(f.label), shown, set, f.control.kind === "text" ? (inherited as string) : undefined),
      issues[f.key],
      isOwn && (
        <span className="sh-own">
          <span className="sh-badge ready">{t("opOwnValue")}</span>
          <button type="button" className="sh-link" aria-label={`${t("opUseGeneral")}: ${t(f.label)}`} onClick={() => set(null)}>
            {t("opUseGeneral")}
          </button>
        </span>
      ),
    );
  };

  return (
    <div className="sh-module">
      <header>
        <h1 className="ui-display sh-h1" tabIndex={-1}>
          {t(title)}
        </h1>
      </header>

      {hasScope && (
        <div className="sh-scope">
          <span className="sh-choices" role="group" aria-label={t("opScope")}>
            <button type="button" className="sh-choice" aria-pressed={scope === "event"} onClick={() => setScope("event")}>
              {t("opScopeEvent")}
            </button>
            <button type="button" className="sh-choice" aria-pressed={scope === "general"} onClick={() => setScope("general")}>
              {t("opScopeGeneral")}
            </button>
          </span>
          <span className="sh-muted">{t(scope === "event" ? "opScopeEventHint" : "opScopeGeneralHint")}</span>
        </div>
      )}

      {(shared.length > 0 || eventOnly.length > 0) && (
        <section className="sh-card">
          <h2>{t(scope === "event" || !hasScope ? "opEventCard" : "opGeneralCard")}</h2>
          {shared.map(sharedRow)}
          {(scope === "event" || !hasScope) &&
            eventOnly.map((f) =>
              row(
                f.id,
                f.label,
                f.control,
                control(f.control, t(f.label), f.get(own), (v) => setO((o) => f.set(o, v === "" ? null : (v as string | boolean)))),
                issues[f.id],
              ),
            )}
        </section>
      )}

      {equipment.length > 0 && (
        <section className="sh-card">
          <h2>{t("opEquipmentCard")}</h2>
          <p className="sh-muted">{t("opEquipmentHint")}</p>
          {equipment.map((f) => row(f.key, f.label, f.control, control(f.control, t(f.label), global[f.key], (v) => setG(f.key, v as never)), issues[f.key]))}
          {id === "printing" && <TestPrint t={t} settings={global} printers={printers} />}
        </section>
      )}

      {id === "mirror" && (
        <div className="op-settings">
          <p className="sh-muted">{t("opEquipmentHint")}</p>
          <MirrorSettingsSection t={t} value={global.mirror} onChange={(m) => setG("mirror", m)} errors={mirrorErrors} onOpenDiagnostics={onOpenDiagnostics} />
        </div>
      )}

      {(hasScope || eventOnly.length > 0 || equipment.length > 0 || id === "mirror") && (
        <div className="sh-savebar">
          <span role="status">{status ?? (dirty ? t("opUnsaved") : "")}</span>
          <button type="button" className="ui-pill accent" disabled={!dirty} onClick={() => void save()}>
            {t("opSave")}
          </button>
        </div>
      )}
      {children}
    </div>
  );
}

function TestPrint({ t, settings, printers }: { t: TFunction; settings: BoothSettings; printers: PrinterInfo[] }) {
  const [status, setStatus] = useState<string | null>(null);
  async function run() {
    const name = settings.printer ?? printers.find((p) => p.is_default)?.name;
    if (!name) return setStatus(t("noPrinters"));
    try {
      await printTestPage({ printer: name, overscanPct: settings.overscanPct, offsetXPct: settings.offsetXPct, offsetYPct: settings.offsetYPct });
      setStatus(t("testPrintSent"));
    } catch (e) {
      setStatus(errorText(e));
    }
  }
  return (
    <div className="sh-actions">
      <Pill onClick={() => void run()}>{t("testPrint")}</Pill>
      {status && <span role="status">{status}</span>}
    </div>
  );
}
