import { useState } from "react";
import type { TFunction, TKey } from "../../lib/booth/i18n";
import { closeEvent, deleteEvent, EVENT_TYPES, type EventForm, type EventRecord } from "../../lib/booth/events";
import ConfirmDialog from "./ConfirmDialog";
import { eventBadge } from "./eventFlow";
import { BADGE_KEYS, errorText, TYPE_KEYS } from "./labels";
import { useEventForm } from "./useEventForm";

interface Props {
  t: TFunction;
  event: EventRecord;
  events: EventRecord[];
  onEventChanged: (e: EventRecord) => void;
  onDirty: (d: boolean) => void;
  onReload: () => void;
  /** The current event was finished: back to "which event?". */
  onClosed: () => void;
  onOpenEvent: (e: EventRecord) => void;
  onStats: () => void;
}

function EventData({ t, event, onEventChanged, onDirty }: Pick<Props, "t" | "event" | "onEventChanged" | "onDirty">) {
  const { form, set, error, dirty, status, save } = useEventForm(t, event, onEventChanged, onDirty);
  const input = (key: keyof EventForm & string, label: TKey, type = "text") => (
    <label className="sh-row">
      <strong>{t(label)}</strong>
      <input type={type} className="sh-input" value={String(form[key])} aria-invalid={!!error(key)} onChange={(e) => set(key, e.target.value)} />
      {error(key) && <span className="sh-error">{error(key)}</span>}
    </label>
  );
  return (
    <section className="sh-card">
      <h2>{t("opEventData")}</h2>
      {input("name", "eventName")}
      {input("clientName", "clientName")}
      <label className="sh-row">
        <strong>{t("opType")}</strong>
        <select className="sh-input" value={form.eventType} onChange={(e) => set("eventType", e.target.value)}>
          <option value="">–</option>
          {EVENT_TYPES.map((v) => (
            <option key={v} value={v}>
              {t(TYPE_KEYS[v])}
            </option>
          ))}
        </select>
      </label>
      {input("startsAt", "startsAt", "datetime-local")}
      {input("endsAt", "endsAt", "datetime-local")}
      <div className="sh-actions">
        <button type="button" className="ui-pill accent" disabled={!dirty} onClick={() => void save()}>
          {t("opSave")}
        </button>
        <span role="status">{status}</span>
      </div>
    </section>
  );
}

export default function EventsModule(props: Props) {
  const { t, event, events, onReload, onClosed, onOpenEvent, onStats } = props;
  const [confirm, setConfirm] = useState<{ kind: "close" } | { kind: "delete"; target: EventRecord } | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  async function run(action: () => Promise<unknown>, after: () => void) {
    setConfirm(null);
    setStatus(null);
    try {
      await action();
      after();
    } catch (e) {
      setStatus(errorText(e));
    }
  }

  return (
    <div className="sh-module">
      <header>
        <h1 className="ui-display sh-h1" tabIndex={-1}>
          {t("eventsTitle")}
        </h1>
      </header>
      {status && (
        <p className="sh-error" role="alert">
          {status}
        </p>
      )}
      {event.status !== "closed" && <EventData {...props} />}
      {event.driveFolderUrl && (
        <p className="sh-muted sh-url">
          {t("driveFolder")}: {event.driveFolderUrl}
        </p>
      )}
      {event.status === "active" && (
        <div className="sh-actions">
          <button type="button" className="ui-pill" onClick={() => setConfirm({ kind: "close" })}>
            {t("closeEvent")}
          </button>
        </div>
      )}
      <section className="sh-card">
        <h2>{t("opAllEvents")}</h2>
        <ul className="sh-rows">
          {events.map((e) => (
            <li key={e.id}>
              <strong>{e.name}</strong>
              <span className={`sh-badge ${eventBadge(e)}`}>{t(BADGE_KEYS[eventBadge(e)])}</span>
              {e.id === event.id ? (
                <button type="button" className="ui-pill" onClick={onStats}>
                  {t("eventStats")}
                </button>
              ) : (
                <button type="button" className="ui-pill" aria-label={`${t("opOpenEvent")}: ${e.name}`} onClick={() => onOpenEvent(e)}>
                  {t("opOpenEvent")}
                </button>
              )}
              {e.status !== "active" && !e.hasData && (
                <button type="button" className="ui-pill" aria-label={`${t("deleteEvent")}: ${e.name}`} onClick={() => setConfirm({ kind: "delete", target: e })}>
                  {t("deleteEvent")}
                </button>
              )}
            </li>
          ))}
        </ul>
      </section>
      {confirm && (
        <ConfirmDialog
          title={confirm.kind === "close" ? t("closeEvent") : t("deleteEvent")}
          body={confirm.kind === "close" ? t("opCloseEventBody") : t("opDeleteEventBody", { name: confirm.target.name })}
          cancelLabel={t("opCancel")}
          onCancel={() => setConfirm(null)}
          actions={[
            confirm.kind === "close"
              ? { label: t("confirmClose"), danger: true, onClick: () => void run(() => closeEvent(event.id), onClosed) }
              : {
                  label: t("confirmDelete"),
                  danger: true,
                  onClick: () => void run(() => deleteEvent(confirm.target.id), confirm.target.id === event.id ? onClosed : onReload),
                },
          ]}
        />
      )}
    </div>
  );
}
