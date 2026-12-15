import { useEffect, useState, type ReactNode } from "react";
import type { TFunction } from "../lib/booth/i18n";
import { mediaDiagnostics, loadMediaSettings, saveMediaSettings } from "../lib/media/api";
import {
  DEFAULT_MEDIA_SETTINGS,
  X264_PRESETS,
  validateMediaSettings,
  type MediaDiagnostics,
  type MediaSettings,
} from "../lib/media/clip";

function Field({ label, error, children }: { label: string; error?: string; children: ReactNode }) {
  return (
    <label className={`field${error ? " invalid" : ""}`}>
      <span className="field-label">{label}</span>
      {children}
      {error && <span className="field-error">{error}</span>}
    </label>
  );
}

type NumKey = {
  [K in keyof MediaSettings]: MediaSettings[K] extends number ? K : never;
}[keyof MediaSettings];

const NUMBERS: [NumKey, Parameters<TFunction>[0], number?][] = [
  ["crf", "mediaCrf"],
  ["videoFps", "mediaVideoFps"],
  ["maxHeight", "mediaMaxHeight"],
  ["slowMotion", "mediaSlowMotion", 0.1],
  ["gifFps", "mediaGifFps"],
  ["gifWidth", "mediaGifWidth"],
  ["gifSeconds", "mediaGifSeconds"],
  ["gifLoop", "mediaGifLoop"],
  ["gifMaxMb", "mediaGifMaxMb"],
  ["boomerangFrames", "mediaBoomerangFrames"],
  ["boomerangFps", "mediaBoomerangFps"],
  ["boomerangWidth", "mediaBoomerangWidth"],
  ["minFreeMb", "mediaMinFree"],
  ["retentionDays", "mediaRetention"],
  ["encodeTimeoutSeconds", "mediaTimeout"],
];

/** Operator panel for video, GIF and boomerang encoding. Saves on its own so the main form stays simple. */
export default function MediaSettingsSection({ t }: { t: TFunction }) {
  const [draft, setDraft] = useState<MediaSettings>(DEFAULT_MEDIA_SETTINGS);
  const [diag, setDiag] = useState<MediaDiagnostics | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const errors = validateMediaSettings(draft);

  useEffect(() => {
    loadMediaSettings().then(setDraft, () => undefined);
  }, []);

  const set = <K extends keyof MediaSettings>(key: K, value: MediaSettings[K]) => setDraft((d) => ({ ...d, [key]: value }));

  async function diagnose() {
    setBusy(true);
    try {
      // Persist first so the probe uses the path being typed.
      if (Object.keys(errors).length === 0) await saveMediaSettings(draft);
      setDiag(await mediaDiagnostics());
    } catch (e) {
      setStatus(String(e instanceof Error ? e.message : e));
    } finally {
      setBusy(false);
    }
  }

  async function save() {
    setStatus(null);
    if (Object.keys(errors).length > 0) return;
    try {
      setDraft(await saveMediaSettings(draft));
      setStatus(t("settingsSaved"));
    } catch (e) {
      setStatus(String(e instanceof Error ? e.message : e));
    }
  }

  const verdict = !diag
    ? null
    : !diag.found
      ? t("mediaFfmpegMissing")
      : diag.ok
        ? t("mediaFfmpegOk", { version: diag.version?.raw ?? "?", source: diag.source ?? "" })
        : t("mediaFfmpegProblem", { error: diag.error ?? "?" });

  return (
    <section>
      <h2>{t("sectionMedia")}</h2>
      <Field label={t("mediaFfmpegPath")}>
        <input type="text" value={draft.ffmpegPath} onChange={(e) => set("ffmpegPath", e.target.value)} />
      </Field>
      <div className="actions">
        <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void diagnose()}>
          {busy ? t("mediaDiagnosing") : t("mediaDiagnose")}
        </button>
      </div>
      {verdict && (
        <p className={diag?.ok ? "notice" : "notice error"} role="status">
          {verdict}
        </p>
      )}
      <Field label={t("mediaPreset")} error={errors.preset}>
        <select value={draft.preset} onChange={(e) => set("preset", e.target.value)}>
          {X264_PRESETS.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>
      </Field>
      {NUMBERS.map(([key, label, step]) => (
        <Field key={key} label={t(label)} error={errors[key]}>
          <input
            type="number"
            step={step ?? 1}
            value={Number.isNaN(draft[key]) ? "" : String(draft[key])}
            onChange={(e) => set(key, e.target.value === "" ? Number.NaN : Number(e.target.value))}
          />
        </Field>
      ))}
      <Field label={t("mediaOverlay")}>
        <input type="text" value={draft.overlayPath} onChange={(e) => set("overlayPath", e.target.value)} />
      </Field>
      <Field label={t("mediaAudio")}>
        <select value={draft.audioDevice} onChange={(e) => set("audioDevice", e.target.value)}>
          <option value="">{t("mediaAudioNone")}</option>
          {(diag?.audioDevices ?? []).map((d) => (
            <option key={d} value={d}>
              {d}
            </option>
          ))}
          {draft.audioDevice && !(diag?.audioDevices ?? []).includes(draft.audioDevice) && (
            <option value={draft.audioDevice}>{draft.audioDevice}</option>
          )}
        </select>
      </Field>
      <label className="check">
        <input type="checkbox" checked={draft.boomerangAlsoGif} onChange={(e) => set("boomerangAlsoGif", e.target.checked)} />
        {t("mediaBoomerangGif")}
      </label>
      <label className="check">
        <input type="checkbox" checked={draft.highQuality} onChange={(e) => set("highQuality", e.target.checked)} />
        {t("mediaHighQuality")}
      </label>
      <div className="actions">
        <button type="button" className="btn btn-primary" disabled={Object.keys(errors).length > 0} onClick={() => void save()}>
          {t("settingsSave")}
        </button>
      </div>
      {status && <p className="notice">{status}</p>}
    </section>
  );
}
