import { useCallback, useEffect, useRef, useState } from "react";
import type { TFunction } from "../lib/booth/i18n";
import {
  CATEGORY_IDS,
  CATEGORY_KEYS,
  CHECK_LABEL_KEYS,
  apiErrorKey,
  assignEventDesign,
  cancelGeneration,
  checkReasonKey,
  emptyGenerateForm,
  formToParams,
  formatGb,
  generateDesign,
  getApiConfig,
  getDesignThumb,
  listRemoteDesigns,
  cacheDesign,
  parseApiError,
  preEventCheck,
  setApiConfig,
  testApiConnection,
  validateGenerateForm,
  type ApiConfigView,
  type Checklist,
  type GalleryItem,
  type GenerateErrors,
  type GenerateForm,
  type Progress,
} from "../lib/booth/design";
import type { EventRecord } from "../lib/booth/events";

type Msg = { ok: boolean; text: string } | null;

/** Turns a rejected backend call into a translated line, keeping the server's own text when it sent one. */
function errorText(t: TFunction, err: unknown): string {
  const { code, message } = parseApiError(err);
  const base = t(apiErrorKey(code));
  return message && (code === "unauthorized" || code === "rate_limited" || code === "bad_request") ? `${base} (${message})` : base;
}

/** Connection settings for the design platform. The key is write-only: it is never read back. */
export function ApiSettings({ t }: { t: TFunction }) {
  const [cfg, setCfg] = useState<ApiConfigView | null>(null);
  const [baseUrl, setBaseUrl] = useState("");
  const [label, setLabel] = useState("");
  const [key, setKey] = useState("");
  const [msg, setMsg] = useState<Msg>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void getApiConfig().then((c) => {
      setCfg(c);
      setBaseUrl(c.baseUrl);
      setLabel(c.keyLabel);
    }, () => undefined);
  }, []);

  async function save(): Promise<boolean> {
    try {
      const c = await setApiConfig(baseUrl, label, key.trim() === "" ? null : key);
      setCfg(c);
      setKey("");
      setMsg({ ok: true, text: t("apiSaved") });
      return true;
    } catch (e) {
      setMsg({ ok: false, text: errorText(t, e) });
      return false;
    }
  }

  async function test() {
    setBusy(true);
    setMsg(null);
    try {
      if (!(await save())) return;
      const r = await testApiConnection();
      setMsg({ ok: true, text: t("apiTestOk", { n: r.designCount }) });
    } catch (e) {
      setMsg({ ok: false, text: errorText(t, e) });
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="design-api">
      <h2>{t("sectionDesignApi")}</h2>
      <label className="field">
        <span className="field-label">{t("apiBaseUrl")}</span>
        <input type="url" value={baseUrl} placeholder="https://" onChange={(e) => setBaseUrl(e.target.value)} />
      </label>
      <label className="field">
        <span className="field-label">{t("apiKeyLabel")}</span>
        <input type="text" maxLength={60} value={label} onChange={(e) => setLabel(e.target.value)} />
      </label>
      <label className="field">
        <span className="field-label">{t("apiKey")}</span>
        <input type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} />
        <span className="notice">{cfg?.hasKey ? t("apiKeyStored") : t("apiKeyMissing")}</span>
      </label>
      <div className="settings-actions">
        <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void save()}>
          {t("apiSave")}
        </button>
        <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void test()}>
          {busy ? t("apiTesting") : t("apiTest")}
        </button>
        {msg && (
          <span role="status" className={msg.ok ? "api-ok" : "api-error"}>
            {msg.text}
          </span>
        )}
      </div>
    </section>
  );
}

function Thumb({ id }: { id: string }) {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    void getDesignThumb(id).then((s) => alive && setSrc(s), () => undefined);
    return () => {
      alive = false;
    };
  }, [id]);
  return src ? <img className="design-thumb" src={src} alt="" /> : <div className="design-thumb design-thumb-empty" aria-hidden="true" />;
}

interface PickerProps {
  t: TFunction;
  event: EventRecord;
  /** Called with the updated event after assigning or clearing a design. */
  onAssigned: (event: EventRecord) => void;
}

/** Gallery of platform designs (cached tiles work offline), assign-to-event and "generate new design". */
export function DesignPicker({ t, event, onAssigned }: PickerProps) {
  const [items, setItems] = useState<GalleryItem[]>([]);
  const [offline, setOffline] = useState(false);
  const [loading, setLoading] = useState(true);
  const [msg, setMsg] = useState<Msg>(null);
  const [generating, setGenerating] = useState(false);
  const [showForm, setShowForm] = useState(false);
  const [form, setForm] = useState<GenerateForm>(emptyGenerateForm());
  const [errors, setErrors] = useState<GenerateErrors>({});
  const [progress, setProgress] = useState<Progress | null>(null);
  const alive = useRef(true);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const r = await listRemoteDesigns();
      if (!alive.current) return;
      setItems(r.items);
      setOffline(r.offline);
      setMsg(null);
    } catch (e) {
      if (alive.current) setMsg({ ok: false, text: errorText(t, e) });
    } finally {
      if (alive.current) setLoading(false);
    }
  }, [t]);

  useEffect(() => {
    alive.current = true;
    void load();
    return () => {
      alive.current = false;
    };
  }, [load]);

  async function assign(id: string | null) {
    try {
      onAssigned(await assignEventDesign(event.id, id));
      setMsg(null);
      void load();
    } catch (e) {
      setMsg({ ok: false, text: errorText(t, e) });
    }
  }

  async function generate() {
    const found = validateGenerateForm(form);
    setErrors(found);
    if (Object.keys(found).length > 0) return;
    setGenerating(true);
    setMsg(null);
    setProgress({ stage: "submitting" });
    try {
      const g = await generateDesign(formToParams(form), setProgress);
      await cacheDesign(g.id, 1).catch(() => undefined);
      setMsg({ ok: true, text: t("genDone") });
      setShowForm(false);
      setForm(emptyGenerateForm());
      await load();
    } catch (e) {
      const parsed = parseApiError(e);
      if (parsed.code !== "cancelled") setMsg({ ok: false, text: errorText(t, e) });
    } finally {
      setGenerating(false);
      setProgress(null);
    }
  }

  const progressText = !progress
    ? ""
    : progress.stage === "submitting"
      ? t("genSubmitting")
      : progress.stage === "saving"
        ? t("genSaving")
        : t("genWaiting", { s: progress.elapsedSecs });
  const setField = (k: keyof GenerateForm) => (e: { target: { value: string } }) => setForm({ ...form, [k]: e.target.value });
  const input = (k: keyof GenerateForm, label: Parameters<TFunction>[0], type = "text") => (
    <label className={`field${errors[k] ? " invalid" : ""}`}>
      <span className="field-label">{t(label)}</span>
      <input type={type} maxLength={120} value={form[k]} disabled={generating} onChange={setField(k)} />
      {errors[k] && <span className="field-error">{t("errRequired")}</span>}
    </label>
  );

  return (
    <section className="design-picker">
      <h2>{t("designSection")}</h2>
      <p className="notice">{event.designRemoteId ? t("designAssigned", { name: items.find((i) => i.id === event.designRemoteId)?.name ?? event.designRemoteId }) : t("designNone")}</p>
      {offline && <p className="badge badge-offline" role="status">{t("designOfflineBadge")}</p>}
      <div className="settings-actions">
        <button type="button" className="btn btn-secondary" disabled={loading || generating} onClick={() => void load()}>
          {t("designRefresh")}
        </button>
        <button type="button" className="btn btn-secondary" disabled={generating} onClick={() => setShowForm(!showForm)}>
          {t("designGenerateOpen")}
        </button>
        {event.designRemoteId && (
          <button type="button" className="btn btn-secondary" onClick={() => void assign(null)}>
            {t("designClear")}
          </button>
        )}
        {msg && (
          <span role="status" className={msg.ok ? "api-ok" : "api-error"}>
            {msg.text}
          </span>
        )}
      </div>
      {showForm && (
        <div className="design-generate">
          <h3>{t("designGenerateTitle")}</h3>
          {input("name", "designName")}
          {input("age", "designAge")}
          {input("date", "designDate")}
          {input("theme", "designTheme")}
          <label className="field">
            <span className="field-label">{t("designCategory")}</span>
            <select value={form.category} disabled={generating} onChange={setField("category")}>
              <option value="">{t("designCategoryNone")}</option>
              {CATEGORY_IDS.map((c) => (
                <option key={c} value={c}>
                  {t(CATEGORY_KEYS[c])}
                </option>
              ))}
            </select>
          </label>
          <div className="settings-actions">
            <button type="button" className="btn btn-primary" disabled={generating} onClick={() => void generate()}>
              {t("designGenerate")}
            </button>
            {generating && (
              <button type="button" className="btn btn-secondary" onClick={() => void cancelGeneration()}>
                {t("designCancelGeneration")}
              </button>
            )}
            {generating && <span role="status">{progressText}</span>}
          </div>
        </div>
      )}
      {loading && <p>{t("designLoading")}</p>}
      {!loading && items.length === 0 && <p>{t("designGalleryEmpty")}</p>}
      <ul className="design-gallery">
        {items.map((d) => (
          <li key={d.id} className={`design-card${d.id === event.designRemoteId ? " assigned" : ""}`}>
            <Thumb id={d.id} />
            <strong>{d.name}</strong>
            <span>{[d.theme, d.date].filter(Boolean).join(" - ")}</span>
            {d.id === event.designRemoteId && <span className="badge">{t("designAssignedBadge")}</span>}
            {d.cached && <span className="badge badge-cached">{t("designCached")}</span>}
            {d.stale && <span className="badge badge-stale">{t("designStale")}</span>}
            <button type="button" className="btn btn-primary" disabled={d.id === event.designRemoteId && !d.stale} onClick={() => void assign(d.id)}>
              {t("designAssign")}
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** Runs the pre-event checklist for one event and shows each line with its level. */
export function PreEventCheck({ t, eventId }: { t: TFunction; eventId: number }) {
  const [list, setList] = useState<Checklist | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function run() {
    setBusy(true);
    setError(null);
    try {
      setList(await preEventCheck(eventId));
    } catch (e) {
      setError(errorText(t, e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="pre-check">
      <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void run()}>
        {busy ? t("checkRunning") : t("checkRun")}
      </button>
      {error && <span role="status" className="api-error">{error}</span>}
      {list && (
        <div role="status">
          <p className={list.ready ? "api-ok" : "api-error"}>{list.ready ? t("checkReady") : t("checkNotReady")}</p>
          <ul className="check-list">
            {list.items.map((i) => {
              const params = i.id === "disk" && i.detail ? { gb: formatGb(Number(i.detail)) } : undefined;
              return (
                <li key={i.id} className={`check-${i.level}`}>
                  <strong>{t(CHECK_LABEL_KEYS[i.id])}</strong>: {t(checkReasonKey(i), params)}
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}
