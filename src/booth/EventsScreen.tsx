import { useCallback, useEffect, useState, type ReactNode } from "react";
import type { TFunction, TKey } from "../lib/booth/i18n";
import {
  activateEvent,
  closeEvent,
  createEvent,
  deleteEvent,
  emptyForm,
  eventToForm,
  formToInput,
  listEvents,
  updateEvent,
  validateEventForm,
  type EventForm,
  type EventRecord,
  type EventStatus,
  type FormErrors,
} from "../lib/booth/events";
import { MAX_TEXT_CHARS } from "../lib/booth/settings";
import { listLayouts, type LayoutInfo } from "../lib/compositor";
import { ApiSettings, DesignPicker, PreEventCheck } from "./DesignPanels";
import EmptyState from "../ui/EmptyState";
import Pill from "../ui/Pill";
import StatusChip, { type ChipTone } from "../ui/StatusChip";
import TopBar from "../ui/TopBar";

interface Props {
  t: TFunction;
  /** Called after anything that can change the effective settings (activate, close, edit). */
  onChanged: () => void;
  onOpenStats: (eventId: number) => void;
  onClose: () => void;
}

type UploadFlag = "uploadStrips" | "uploadRawPhotos" | "uploadMedia" | "uploadSessionVideo";
type TextKey = Exclude<keyof EventForm, UploadFlag>;

const STATUS_KEY: Record<EventStatus, TKey> = { draft: "statusDraft", active: "statusActive", closed: "statusClosed" };
const STATUS_TONE: Record<EventStatus, ChipTone> = { draft: "pending", active: "active", closed: "done" };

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

interface Editing {
  id: number | null;
  form: EventForm;
}

export default function EventsScreen({ t, onChanged, onOpenStats, onClose }: Props) {
  const [events, setEvents] = useState<EventRecord[]>([]);
  const [layouts, setLayouts] = useState<LayoutInfo[]>([]);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [errors, setErrors] = useState<FormErrors>({});
  const [status, setStatus] = useState<string | null>(null);
  /** Two-step destructive actions: `close:<id>` / `delete:<id>`. */
  const [confirming, setConfirming] = useState<string | null>(null);
  const [showApi, setShowApi] = useState(false);

  const reload = useCallback(async () => {
    try {
      setEvents(await listEvents());
    } catch (e) {
      setStatus(msg(e));
    }
  }, []);

  useEffect(() => {
    void reload();
    void listLayouts().then(setLayouts, () => undefined);
  }, [reload]);

  const active = events.find((e) => e.status === "active");
  const errText = (k: keyof EventForm) => {
    const issue = errors[k];
    return issue ? t(issue.key, issue.params) : undefined;
  };

  async function run(action: () => Promise<unknown>) {
    setStatus(null);
    setConfirming(null);
    try {
      await action();
      await reload();
      onChanged();
    } catch (e) {
      setStatus(msg(e));
    }
  }

  async function save() {
    if (!editing) return;
    const found = validateEventForm(editing.form);
    setErrors(found);
    if (Object.keys(found).length > 0) return setStatus(t("settingsInvalid"));
    const input = formToInput(editing.form);
    await run(async () => {
      if (editing.id === null) await createEvent(input);
      else await updateEvent(editing.id, input);
      setEditing(null);
      setStatus(t("eventSaved"));
    });
  }

  const startNew = () => {
    setErrors({});
    setEditing({ id: null, form: emptyForm(layouts[0]?.id ?? "10X15-1") });
  };

  if (editing) {
    const form = editing.form;
    const set = (key: TextKey) => (e: { target: { value: string } }) =>
      setEditing({ ...editing, form: { ...form, [key]: e.target.value } });
    const text = (key: TextKey, label: TKey, type = "text") => (
      <Field label={t(label)} error={errText(key)}>
        <input type={type} maxLength={type === "text" ? 120 : undefined} value={form[key]} onChange={set(key)} />
      </Field>
    );
    const limited = (key: TextKey, label: TKey) => (
      <Field label={t(label)} error={errText(key)}>
        <input type="number" min={1} step={1} value={form[key]} onChange={set(key)} />
      </Field>
    );
    const overrideText = (key: TextKey, label: TKey) => (
      <Field label={t(label)} error={errText(key)}>
        <input type="text" maxLength={MAX_TEXT_CHARS} value={form[key]} onChange={set(key)} />
      </Field>
    );
    return (
      <main className="settings op-settings">
        <TopBar
          eyebrow={t("eventsTitle")}
          title={editing.id === null ? t("newEvent") : t("editEvent")}
          backLabel={t("formCancel")}
          onBack={() => setEditing(null)}
          actions={
            <>
              {status && <span role="status">{status}</span>}
              <Pill variant="solid" onClick={() => void save()}>
                {t("settingsSave")}
              </Pill>
              <Pill onClick={() => setEditing(null)}>{t("formCancel")}</Pill>
            </>
          }
        />
        <div className="op-grid">
        <section>
          <h2>{t("sectionEventData")}</h2>
          {text("name", "eventName")}
          {text("clientName", "clientName")}
          {text("startsAt", "startsAt", "datetime-local")}
          {text("endsAt", "endsAt", "datetime-local")}
          <Field label={t("layout")} error={errText("layoutId")}>
            <select value={form.layoutId} onChange={set("layoutId")}>
              {layouts.length === 0 && <option value={form.layoutId}>{form.layoutId}</option>}
              {layouts.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name} ({l.photo_count})
                </option>
              ))}
            </select>
          </Field>
        </section>
        {editing.id === null ? (
          <p className="notice op-wide">{t("designSaveFirst")}</p>
        ) : (
          (() => {
            const current = events.find((e) => e.id === editing.id);
            return current ? <DesignPicker t={t} event={current} onAssigned={() => void reload()} /> : null;
          })()
        )}
        <section>
          <h2>{t("sectionOverrides")}</h2>
          <p className="notice">{t("overridesHint")}</p>
          <Field label={t("eventMode")}>
            <select value={form.mode} onChange={set("mode")}>
              <option value="">{t("modeEventDefault")}</option>
              <option value="booth">{t("modeBooth")}</option>
              <option value="mirror">{t("modeMirror")}</option>
            </select>
          </Field>
          <Field label={t("eventExperience")}>
            <select value={form.experience} onChange={set("experience")}>
              <option value="">{t("modeEventDefault")}</option>
              <option value="strip">{t("experienceStrip")}</option>
              <option value="video">{t("experienceVideo")}</option>
              <option value="gif">{t("experienceGif")}</option>
              <option value="boomerang">{t("experienceBoomerang")}</option>
            </select>
          </Field>
          {limited("videoSeconds", "videoSeconds")}
          {limited("shotsPerSession", "shotsPerSession")}
          {limited("countdownSeconds", "countdownSeconds")}
          {limited("copies", "copies")}
          {overrideText("welcomeText", "welcomeText")}
          {overrideText("thanksText", "thanksText")}
          {overrideText("phoneText", "phoneText")}
          {overrideText("brandingTitle", "brandingTitle")}
          {text("accentColor", "accentColor")}
        </section>
        <section>
          <h2>{t("sectionUploads")}</h2>
          {(["uploadStrips", "uploadRawPhotos", "uploadMedia"] as const).map((key) => (
            <label key={key} className="check">
              <input type="checkbox" checked={form[key]} onChange={(e) => setEditing({ ...editing, form: { ...form, [key]: e.target.checked } })} />
              {t(key)}
            </label>
          ))}
        </section>
        <section>
          <h2>{t("sectionLimits")}</h2>
          {limited("maxPrints", "maxPrints")}
          {limited("maxSessions", "maxSessions")}
          {text("hardStop", "hardStop", "datetime-local")}
        </section>
        </div>
      </main>
    );
  }

  return (
    <main className="settings op-settings">
      <TopBar
        eyebrow={t("sectionEventData")}
        title={t("eventsTitle")}
        backLabel={t("backToSettings")}
        onBack={onClose}
        actions={
          <>
            {status && <span role="status">{status}</span>}
            <Pill variant="solid" onClick={startNew}>
              {t("newEvent")}
            </Pill>
            <Pill onClick={() => setShowApi(!showApi)} aria-expanded={showApi}>
              {t("sectionDesignApi")}
            </Pill>
          </>
        }
      />
      {showApi && (
        <div className="op-grid">
          <ApiSettings t={t} />
        </div>
      )}
      <p className="notice op-active-line">{active ? t("activeEventLine", { name: active.name }) : t("noActiveEvent")}</p>
      {events.length === 0 && <EmptyState title={t("eventsEmpty")} actionLabel={t("newEvent")} onAction={startNew} />}
      <ul className="op-events">
        {events.map((e) => (
          <li key={e.id} className={`ui-card op-event${e.status === "active" ? " is-active" : ""}`}>
            <div className="op-event-head">
              <strong className="ui-display op-event-name">{e.name}</strong>
              <StatusChip tone={STATUS_TONE[e.status]} label={t(STATUS_KEY[e.status])} />
            </div>
            <div className="op-event-meta">
              <span>{[e.clientName, e.startsAt?.replace("T", " ")].filter(Boolean).join(" - ")}</span>
              {e.driveFolderUrl && (
                <span className="op-event-drive">
                  {t("driveFolder")}: {e.driveFolderUrl}
                </span>
              )}
            </div>
            <div className="settings-actions">
              {e.status !== "closed" && (
                <Pill onClick={() => { setErrors({}); setEditing({ id: e.id, form: eventToForm(e) }); }}>
                  {t("editEvent")}
                </Pill>
              )}
              {e.status === "draft" && (
                <Pill variant="solid" onClick={() => void run(() => activateEvent(e.id))}>
                  {t("activateEvent")}
                </Pill>
              )}
              {e.status === "active" && (
                <Pill
                  variant="accent"
                  onClick={() => (confirming === `close:${e.id}` ? void run(() => closeEvent(e.id)) : setConfirming(`close:${e.id}`))}
                >
                  {confirming === `close:${e.id}` ? t("confirmClose") : t("closeEvent")}
                </Pill>
              )}
              <Pill onClick={() => onOpenStats(e.id)}>{t("eventStats")}</Pill>
              {e.status !== "active" && (
                <Pill
                  variant={confirming === `delete:${e.id}` ? "accent" : "plain"}
                  onClick={() => (confirming === `delete:${e.id}` ? void run(() => deleteEvent(e.id)) : setConfirming(`delete:${e.id}`))}
                >
                  {confirming === `delete:${e.id}` ? t("confirmDelete") : t("deleteEvent")}
                </Pill>
              )}
            </div>
            {e.status !== "closed" && <PreEventCheck t={t} eventId={e.id} />}
          </li>
        ))}
      </ul>
    </main>
  );
}
