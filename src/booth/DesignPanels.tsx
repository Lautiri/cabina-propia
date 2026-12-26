import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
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
import Pill from "../ui/Pill";
import StatusChip from "../ui/StatusChip";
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
        <Pill disabled={busy} onClick={() => void save()}>
          {t("apiSave")}
        </Pill>
        <Pill variant="solid" disabled={busy} onClick={() => void test()}>
          {busy ? t("apiTesting") : t("apiTest")}
        </Pill>
        {msg && (
          <span role="status" className={msg.ok ? "op-ok-text" : "op-error-text"}>
            {msg.text}
          </span>
        )}
      </div>
    </section>
  );
}

/** Cached art of a platform design; an empty tile while it loads or without design. */
export function DesignThumb({ id, className = "" }: { id: string | null; className?: string }) {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    setSrc(null);
    if (id) void getDesignThumb(id).then((s) => alive && setSrc(s), () => undefined);
    return () => {
      alive = false;
    };
  }, [id]);
  return src ? <img className={`op-thumb ${className}`} src={src} alt="" /> : <span className={`op-thumb op-thumb-empty ${className}`} aria-hidden="true" />;
}

interface PickerProps {
  t: TFunction;
  event: EventRecord;
  /** Called with the updated event after assigning or clearing a design. */
  onAssigned: (event: EventRecord) => void;
  /** Extra buttons of the toolbar. */
  actions?: ReactNode;
}

/** Gallery of platform designs (cached tiles work offline), assign-to-event and "generate new design". */
export function DesignPicker({ t, event, onAssigned, actions }: PickerProps) {
  const [query, setQuery] = useState("");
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
      <p className="sh-muted">{event.designRemoteId ? t("designAssigned", { name: items.find((i) => i.id === event.designRemoteId)?.name ?? event.designRemoteId }) : t("designNone")}</p>
      {offline && <p role="status"><StatusChip tone="pending" label={t("designOfflineBadge")} /></p>}
      <div className="sh-actions">
        <input type="search" className="sh-input" aria-label={t("opSearch")} placeholder={t("opSearch")} value={query} onChange={(e) => setQuery(e.target.value)} />
        <Pill disabled={generating} onClick={() => setShowForm(!showForm)} aria-expanded={showForm}>
          {t("designGenerateOpen")}
        </Pill>
        {actions}
        <Pill disabled={loading || generating} onClick={() => void load()}>
          {t("designRefresh")}
        </Pill>
        {event.designRemoteId && (
          <Pill onClick={() => void assign(null)}>
            {t("designClear")}
          </Pill>
        )}
        {msg && (
          <span role="status" className={msg.ok ? "op-ok-text" : "op-error-text"}>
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
            <Pill variant="solid" disabled={generating} onClick={() => void generate()}>
              {t("designGenerate")}
            </Pill>
            {generating && (
              <Pill onClick={() => void cancelGeneration()}>
                {t("designCancelGeneration")}
              </Pill>
            )}
            {generating && <span role="status">{progressText}</span>}
          </div>
        </div>
      )}
      {loading && <p>{t("designLoading")}</p>}
      {!loading && items.length === 0 && <p>{t("designGalleryEmpty")}</p>}
      <ul className="op-gallery">
        {items
          .filter((d) => `${d.name} ${d.theme} ${d.category ?? ""}`.toLowerCase().includes(query.trim().toLowerCase()))
          .map((d) => {
            const assigned = d.id === event.designRemoteId;
            return (
              <li key={d.id}>
                {/* Choosing an assigned but outdated design downloads the new version. */}
                <button type="button" className="sh-design-tile" aria-pressed={assigned} disabled={generating} onClick={() => (!assigned || d.stale) && void assign(d.id)}>
                  <DesignThumb id={d.id} />
                  <strong>{d.name}</strong>
                  <span>{[d.theme, d.date].filter(Boolean).join(" - ")}</span>
                  {assigned && <StatusChip tone="done" label={t("designAssignedBadge")} />}
                  {d.cached && <StatusChip tone="neutral" label={t("designCached")} />}
                  {d.stale && <StatusChip tone="pending" label={t("designStale")} />}
                </button>
              </li>
            );
          })}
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
      <Pill disabled={busy} onClick={() => void run()}>
        {busy ? t("checkRunning") : t("checkRun")}
      </Pill>
      {error && <span role="status" className="op-error-text">{error}</span>}
      {list && (
        <div role="status">
          <p className={list.ready ? "op-ok-text" : "op-error-text"}>{list.ready ? t("checkReady") : t("checkNotReady")}</p>
          <ul className="op-checks">
            {list.items.map((i) => {
              const params = i.id === "disk" && i.detail ? { gb: formatGb(Number(i.detail)) } : undefined;
              return (
                <li key={i.id}>
                  <StatusChip tone={i.level === "ok" ? "done" : i.level === "warn" ? "pending" : "error"} label={t(CHECK_LABEL_KEYS[i.id])} />
                  <span>{t(checkReasonKey(i), params)}</span>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}
