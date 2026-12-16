import { useEffect, useState, type ReactNode } from "react";
import { changeOperatorPin, operatorPinIsDefault, printTestPage, saveSettings } from "../lib/booth/api";
import { makeT } from "../lib/booth/i18n";
import { MAX_TEXT_CHARS, validateSettings, type BoothSettings, type Language } from "../lib/booth/settings";
import { listCameras, type CameraDevice } from "../lib/camera";
import { listLayouts, type LayoutInfo } from "../lib/compositor";
import { listPrinters, type PrinterInfo } from "../lib/printing";
import { validateMirror, type AppMode } from "../lib/mirror/settings";
import MediaSettingsSection from "./MediaSettings";
import MirrorSettingsSection from "./MirrorSettings";
import Pill from "../ui/Pill";
import Stepper from "../ui/Stepper";
import TopBar from "../ui/TopBar";

interface Props {
  initial: BoothSettings;
  onSaved: (s: BoothSettings) => void;
  onOpenEvents: () => void;
  onOpenStats: () => void;
  onOpenUploads: () => void;
  onOpenDiagnostics: () => void;
  /** Back to the launcher without restarting the app. */
  onSwitchMode: () => void;
  /** Uploads waiting for Drive (badge). */
  pendingUploads: number;
  onClose: () => void;
}

const RESOLUTIONS = [
  { w: 640, h: 480 },
  { w: 1280, h: 720 },
  { w: 1920, h: 1080 },
];

function Field({ label, error, children }: { label: string; error?: string; children: ReactNode }) {
  return (
    <label className={`field${error ? " invalid" : ""}`}>
      <span className="field-label">{label}</span>
      {children}
      {error && <span className="field-error">{error}</span>}
    </label>
  );
}

const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

export default function SettingsScreen({ initial, onSaved, onOpenEvents, onOpenStats, onOpenUploads, onOpenDiagnostics, onSwitchMode, pendingUploads, onClose }: Props) {
  const [draft, setDraft] = useState<BoothSettings>(initial);
  const [cameras, setCameras] = useState<CameraDevice[]>([]);
  const [layouts, setLayouts] = useState<LayoutInfo[]>([]);
  const [printers, setPrinters] = useState<PrinterInfo[]>([]);
  const [errors, setErrors] = useState<Partial<Record<keyof BoothSettings, string>>>({});
  const [mirrorErrors, setMirrorErrors] = useState<Record<string, string>>({});
  const [status, setStatus] = useState<string | null>(null);
  const [defaultPin, setDefaultPin] = useState(false);
  const [curPin, setCurPin] = useState("");
  const [newPin, setNewPin] = useState("");
  const t = makeT(draft.language);

  useEffect(() => {
    void listCameras().then(setCameras, () => undefined);
    void listLayouts().then(setLayouts, () => undefined);
    void listPrinters().then(setPrinters, () => undefined);
    void operatorPinIsDefault().then(setDefaultPin, () => undefined);
  }, []);

  const set = <K extends keyof BoothSettings>(key: K, value: BoothSettings[K]) =>
    setDraft((d) => ({ ...d, [key]: value }));
  const num = (key: keyof BoothSettings) => (e: { target: { value: string } }) =>
    set(key, (e.target.value === "" ? Number.NaN : Number(e.target.value)) as never);
  const numInput = (key: keyof BoothSettings, step = 1) => (
    <input type="number" step={step} value={Number.isNaN(draft[key] as number) ? "" : String(draft[key])} onChange={num(key)} />
  );
  const err = (k: keyof BoothSettings) => errors[k];
  const stepper = (key: "countdownSeconds" | "delayBetweenShotsMs" | "inactivityTimeoutSeconds", label: string, min: number, max: number, step = 1) => (
    <div className={`op-stepper${err(key) ? " invalid" : ""}`}>
      <Stepper label={label} value={draft[key]} min={min} max={max} step={step} onChange={(v) => set(key, v)} />
      {err(key) && <span className="field-error">{err(key)}</span>}
    </div>
  );

  async function save() {
    setStatus(null);
    const v = validateSettings(draft);
    setMirrorErrors(Object.fromEntries(validateMirror(draft.mirror).map((i) => [i.field, i.message])));
    if (!v.ok) {
      setErrors(Object.fromEntries(v.issues.map((i) => [i.field, i.message])));
      setStatus(t("settingsInvalid"));
      return;
    }
    setErrors({});
    try {
      const r = await saveSettings(draft);
      if (r.ok) {
        onSaved(r.value);
        setStatus(t("settingsSaved"));
      }
    } catch (e) {
      setStatus(msg(e));
    }
  }

  async function testPrint() {
    const name = draft.printer ?? printers.find((p) => p.is_default)?.name;
    if (!name) return setStatus(t("noPrinters"));
    try {
      await printTestPage({ printer: name, overscanPct: draft.overscanPct, offsetXPct: draft.offsetXPct, offsetYPct: draft.offsetYPct });
      setStatus(t("testPrintSent"));
    } catch (e) {
      setStatus(msg(e));
    }
  }

  async function changePin() {
    try {
      await changeOperatorPin(curPin, newPin);
      setCurPin("");
      setNewPin("");
      setDefaultPin(false);
      setStatus(t("pinChanged"));
    } catch (e) {
      setStatus(msg(e));
    }
  }

  const res = `${draft.cameraWidth}x${draft.cameraHeight}`;

  return (
    <main className="settings op-settings">
      <div className="settings-head">
        <TopBar
          title={t("settingsTitle")}
          backLabel={t("settingsClose")}
          onBack={onClose}
          actions={
            <>
              {status && <span role="status">{status}</span>}
              <Pill variant="solid" onClick={() => void save()}>
                {t("settingsSave")}
              </Pill>
              <Pill onClick={onOpenEvents}>{t("openEvents")}</Pill>
              <Pill onClick={onOpenStats}>{t("openStats")}</Pill>
              <Pill onClick={onOpenUploads}>
                {t("uploadsTitle")}
                {pendingUploads > 0 && <span className="badge badge-count">{pendingUploads}</span>}
              </Pill>
              <Pill onClick={onSwitchMode}>{t("switchMode")}</Pill>
              <Pill variant="solid" onClick={onClose}>
                {t("settingsClose")}
              </Pill>
            </>
          }
        />
      </div>

      <div className="op-grid">

      <section>
        <h2>{t("modeLabel")}</h2>
        <Field label={t("modeLabel")} error={err("mode")}>
          <select value={draft.mode} onChange={(e) => set("mode", e.target.value as AppMode)}>
            <option value="booth">{t("modeBooth")}</option>
            <option value="mirror">{t("modeMirror")}</option>
          </select>
        </Field>
        <label className="check">
          <input type="checkbox" checked={draft.autoStartLastMode} onChange={(e) => set("autoStartLastMode", e.target.checked)} />
          {t("autoStartLastMode")}
        </label>
      </section>

      <section>
        <h2>{t("sectionCamera")}</h2>
        <Field label={t("cameraDevice")}>
          <select value={draft.cameraDeviceId ?? ""} onChange={(e) => set("cameraDeviceId", e.target.value || null)}>
            {cameras.length === 0 && <option value="">{t("noCameras")}</option>}
            {cameras.length > 0 && <option value="">{cameras[0].name}</option>}
            {cameras.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label={t("resolution")}>
          <select
            value={res}
            onChange={(e) => {
              const [w, h] = e.target.value.split("x").map(Number);
              setDraft((d) => ({ ...d, cameraWidth: w, cameraHeight: h }));
            }}
          >
            {RESOLUTIONS.map((r) => (
              <option key={`${r.w}x${r.h}`} value={`${r.w}x${r.h}`}>
                {r.w} x {r.h}
              </option>
            ))}
          </select>
        </Field>
        <label className="check">
          <input type="checkbox" checked={draft.mirrorPreview} onChange={(e) => set("mirrorPreview", e.target.checked)} />
          {t("mirrorPreview")}
        </label>
      </section>

      <section>
        <h2>{t("sectionSession")}</h2>
        {stepper("countdownSeconds", t("countdownSeconds"), 1, 10)}
        <Field label={t("shotsPerSession")} error={err("shotsPerSession")}>{numInput("shotsPerSession")}</Field>
        {stepper("delayBetweenShotsMs", t("delayBetweenShots"), 0, 10000, 100)}
        <Field label={t("maxRetakes")} error={err("maxRetakes")}>{numInput("maxRetakes")}</Field>
        {stepper("inactivityTimeoutSeconds", t("inactivityTimeout"), 10, 600, 10)}
        <label className="check">
          <input type="checkbox" checked={draft.flash} onChange={(e) => set("flash", e.target.checked)} />
          {t("flash")}
        </label>
        <Field label={t("experienceLabel")} error={err("experience")}>
          <select value={draft.experience} onChange={(e) => set("experience", e.target.value as BoothSettings["experience"])}>
            <option value="strip">{t("experienceStrip")}</option>
            <option value="video">{t("experienceVideo")}</option>
            <option value="gif">{t("experienceGif")}</option>
            <option value="boomerang">{t("experienceBoomerang")}</option>
          </select>
        </Field>
        <Field label={t("videoSeconds")} error={err("videoSeconds")}>{numInput("videoSeconds")}</Field>
        <Field label={t("layout")} error={err("layoutId")}>
          <select value={draft.layoutId} onChange={(e) => set("layoutId", e.target.value)}>
            {layouts.length === 0 && <option value={draft.layoutId}>{draft.layoutId}</option>}
            {layouts.map((l) => (
              <option key={l.id} value={l.id}>
                {l.name}
              </option>
            ))}
          </select>
        </Field>
      </section>

      <section>
        <h2>{t("sectionPrint")}</h2>
        <Field label={t("printer")}>
          <select value={draft.printer ?? ""} onChange={(e) => set("printer", e.target.value || null)}>
            {printers.length === 0 && <option value="">{t("noPrinters")}</option>}
            {printers.length > 0 && <option value="">{printers.find((p) => p.is_default)?.name ?? printers[0].name}</option>}
            {printers.map((p) => (
              <option key={p.name} value={p.name}>
                {p.name}
                {p.is_default ? ` (${t("defaultPrinter")})` : ""}
              </option>
            ))}
          </select>
        </Field>
        <Field label={t("copies")} error={err("copies")}>{numInput("copies")}</Field>
        <Field label={t("overscan")} error={err("overscanPct")}>{numInput("overscanPct", 0.1)}</Field>
        <Field label={t("offsetX")} error={err("offsetXPct")}>{numInput("offsetXPct", 0.1)}</Field>
        <Field label={t("offsetY")} error={err("offsetYPct")}>{numInput("offsetYPct", 0.1)}</Field>
        <Pill onClick={() => void testPrint()}>{t("testPrint")}</Pill>
      </section>

      <section>
        <h2>{t("sectionGuest")}</h2>
        <Field label={t("language")} error={err("language")}>
          <select value={draft.language} onChange={(e) => set("language", e.target.value as Language)}>
            <option value="es">Español</option>
            <option value="en">English</option>
          </select>
        </Field>
        <Field label={t("welcomeText")} error={err("welcomeText")}>
          <input type="text" maxLength={MAX_TEXT_CHARS} value={draft.welcomeText} onChange={(e) => set("welcomeText", e.target.value)} />
        </Field>
        <Field label={t("thanksText")} error={err("thanksText")}>
          <input type="text" maxLength={MAX_TEXT_CHARS} value={draft.thanksText} onChange={(e) => set("thanksText", e.target.value)} />
        </Field>
      </section>

      <MediaSettingsSection t={t} />

      <div className="op-wide">
      <MirrorSettingsSection
        t={t}
        value={draft.mirror}
        onChange={(m) => set("mirror", m)}
        errors={mirrorErrors}
        onOpenDiagnostics={onOpenDiagnostics}
      />
      </div>

      <section>
        <h2>{t("sectionSecurity")}</h2>
        {defaultPin && <p className="notice">{t("pinDefaultWarning")}</p>}
        <Field label={t("currentPin")}>
          <input type="password" inputMode="numeric" autoComplete="off" value={curPin} onChange={(e) => setCurPin(e.target.value)} />
        </Field>
        <Field label={t("newPin")}>
          <input type="password" inputMode="numeric" autoComplete="off" value={newPin} onChange={(e) => setNewPin(e.target.value)} />
        </Field>
        <button type="button" className="btn btn-secondary" disabled={!curPin || !newPin} onClick={() => void changePin()}>
          {t("changePin")}
        </button>
      </section>
      </div>
    </main>
  );
}
