import { useEffect, useState, type ReactNode } from "react";
import type { TFunction } from "../lib/booth/i18n";
import { isKnownTextKey, loadScript, saveScript } from "../lib/mirror/api";
import { BAUD_RATES, TRIGGER_KINDS, type MirrorSettings, type TriggerKind } from "../lib/mirror/settings";
import { DEFAULT_SCRIPT, parseScriptJson, type MirrorScript, type ScriptStep } from "../lib/mirror/script";
import { formatKeyList, listSerialPorts, parseKeyList } from "../lib/mirror/triggers";

interface Props {
  t: TFunction;
  value: MirrorSettings;
  onChange: (m: MirrorSettings) => void;
  /** Mirror problems of the last save attempt, keyed by Rust-style field name (`mirror.keys`). */
  errors: Record<string, string>;
  onOpenDiagnostics: () => void;
}

function Field({ label, error, children }: { label: string; error?: string; children: ReactNode }) {
  return (
    <label className={`field${error ? " invalid" : ""}`}>
      <span className="field-label">{label}</span>
      {children}
      {error && <span className="field-error">{error}</span>}
    </label>
  );
}

const SOURCE_LABEL: Record<TriggerKind, "triggerKeyboard" | "triggerSerial" | "triggerPresence"> = {
  keyboard: "triggerKeyboard",
  serial: "triggerSerial",
  presence: "triggerPresence",
};

const describeStep = (s: ScriptStep): string => {
  switch (s.kind) {
    case "text":
      return `${s.textKey} (${s.durationMs} ms)`;
    case "pose":
      return `pose (${s.durationMs} ms)`;
    case "countdown":
      return `countdown ${s.from}..1 (${s.tickMs} ms)`;
    case "capture":
      return "capture";
  }
};

/** Mirror section of the operator settings: triggers, presence detection, guest-flow options and the script. */
export default function MirrorSettingsSection({ t, value, onChange, errors, onOpenDiagnostics }: Props) {
  const [ports, setPorts] = useState<string[]>([]);
  const [keysText, setKeysText] = useState(formatKeyList(value.keys));
  const [script, setScript] = useState<MirrorScript>(DEFAULT_SCRIPT);
  const [json, setJson] = useState(JSON.stringify(DEFAULT_SCRIPT, null, 2));
  const [scriptError, setScriptError] = useState<string | null>(null);

  useEffect(() => {
    void listSerialPorts().then(setPorts, () => undefined);
    void loadScript().then((s) => {
      setScript(s);
      setJson(JSON.stringify(s, null, 2));
    });
  }, []);

  const set = <K extends keyof MirrorSettings>(key: K, v: MirrorSettings[K]) => onChange({ ...value, [key]: v });
  const num = (key: "debounceMs" | "presenceSensitivity" | "presenceDwellMs" | "presenceLeaveMs" | "cooldownSeconds") => (
    <input
      type="number"
      value={Number.isNaN(value[key]) ? "" : value[key]}
      onChange={(e) => set(key, e.target.value === "" ? Number.NaN : Number(e.target.value))}
    />
  );
  const err = (k: string) => errors[`mirror.${k}`];
  const toggleSource = (k: TriggerKind, on: boolean) =>
    set("sources", on ? [...value.sources.filter((s) => s !== k), k] : value.sources.filter((s) => s !== k));
  const roiPct = (key: "x" | "y" | "w" | "h", label: "roiX" | "roiY" | "roiW" | "roiH") => (
    <label className="field">
      <span className="field-label">{t(label)}</span>
      <input
        type="number"
        min={0}
        max={100}
        value={Math.round(value.presenceRoi[key] * 100)}
        onChange={(e) => set("presenceRoi", { ...value.presenceRoi, [key]: Number(e.target.value) / 100 })}
      />
    </label>
  );

  async function persist(next: MirrorScript) {
    const issues = await saveScript(next);
    setScriptError(issues.length ? `${issues[0].path} ${issues[0].message}` : null);
    if (issues.length === 0) {
      setScript(next);
      setJson(JSON.stringify(next, null, 2));
    }
  }
  const toggleStep = (part: "intro" | "perShot", i: number, enabled: boolean) =>
    void persist({ ...script, [part]: script[part].map((s, j) => (j === i ? { ...s, enabled } : s)) });
  const applyJson = () => {
    const r = parseScriptJson(json, isKnownTextKey);
    if (!r.ok) return setScriptError(`${r.issues[0].path} ${r.issues[0].message}`.trim());
    void persist(r.script);
  };

  return (
    <section>
      <h2>{t("sectionMirror")}</h2>
      <fieldset className={`field${err("sources") ? " invalid" : ""}`}>
        <legend className="field-label">{t("mirrorSources")}</legend>
        {TRIGGER_KINDS.map((k) => (
          <label key={k} className="check">
            <input type="checkbox" checked={value.sources.includes(k)} onChange={(e) => toggleSource(k, e.target.checked)} />
            {t(SOURCE_LABEL[k])}
          </label>
        ))}
        {err("sources") && <span className="field-error">{err("sources")}</span>}
      </fieldset>

      <Field label={t("mirrorKeys")} error={err("keys")}>
        <input
          type="text"
          value={keysText}
          onChange={(e) => {
            setKeysText(e.target.value);
            set("keys", parseKeyList(e.target.value));
          }}
        />
      </Field>
      <Field label={t("mirrorDebounce")} error={err("debounceMs")}>{num("debounceMs")}</Field>

      <Field label={t("serialPort")} error={err("serialPort")}>
        <input type="text" list="serial-ports" value={value.serialPort} placeholder={ports.length === 0 ? t("noSerialPorts") : ""} onChange={(e) => set("serialPort", e.target.value)} />
        <datalist id="serial-ports">
          {ports.map((p) => (
            <option key={p} value={p} />
          ))}
        </datalist>
      </Field>
      <Field label={t("serialBaud")} error={err("serialBaud")}>
        <select value={value.serialBaud} onChange={(e) => set("serialBaud", Number(e.target.value))}>
          {BAUD_RATES.map((b) => (
            <option key={b} value={b}>
              {b}
            </option>
          ))}
        </select>
      </Field>
      <Field label={t("serialToken")} error={err("serialToken")}>
        <input type="text" maxLength={64} value={value.serialToken} onChange={(e) => set("serialToken", e.target.value)} />
      </Field>

      <Field label={t("presenceSensitivity")} error={err("presenceSensitivity")}>{num("presenceSensitivity")}</Field>
      <Field label={t("presenceRoi")} error={err("presenceRoi")}>
        <div className="roi-row">
          {roiPct("x", "roiX")}
          {roiPct("y", "roiY")}
          {roiPct("w", "roiW")}
          {roiPct("h", "roiH")}
        </div>
      </Field>
      <Field label={t("presenceDwell")} error={err("presenceDwellMs")}>{num("presenceDwellMs")}</Field>
      <Field label={t("presenceLeave")} error={err("presenceLeaveMs")}>{num("presenceLeaveMs")}</Field>
      <Field label={t("mirrorCooldown")} error={err("cooldownSeconds")}>{num("cooldownSeconds")}</Field>

      {(["print", "posePrompts", "sound"] as const).map((k) => (
        <label key={k} className="check">
          <input type="checkbox" checked={value[k]} onChange={(e) => set(k, e.target.checked)} />
          {t(k === "print" ? "mirrorPrint" : k === "posePrompts" ? "mirrorPosePrompts" : "mirrorSound")}
        </label>
      ))}
      <button type="button" className="btn btn-secondary" onClick={onOpenDiagnostics}>
        {t("diagOpen")}
      </button>

      <h3>{t("scriptSteps")}</h3>
      <ul className="step-list">
        {(["intro", "perShot"] as const).flatMap((part) =>
          script[part].map((s, i) => (
            <li key={`${part}-${i}`}>
              <label className="check">
                <input type="checkbox" checked={s.enabled !== false} onChange={(e) => toggleStep(part, i, e.target.checked)} />
                {part === "intro" ? "intro" : "shot"}: {describeStep(s)}
              </label>
            </li>
          )),
        )}
      </ul>
      <Field label={t("scriptAdvanced")} error={scriptError ? t("scriptInvalid", { error: scriptError }) : undefined}>
        <textarea rows={12} spellCheck={false} value={json} onChange={(e) => setJson(e.target.value)} />
      </Field>
      <div className="settings-actions">
        <button type="button" className="btn btn-secondary" onClick={applyJson}>
          {t("scriptApply")}
        </button>
        <button type="button" className="btn btn-secondary" onClick={() => void persist(DEFAULT_SCRIPT)}>
          {t("scriptReset")}
        </button>
      </div>
    </section>
  );
}
