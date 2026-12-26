import { useEffect, useState, type FormEvent } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import { listRemoteDesigns, type GalleryItem } from "../../lib/booth/design";
import { EVENT_TYPES, MAX_NAME_CHARS, type EventInput, type EventRecord } from "../../lib/booth/events";
import { listLayouts } from "../../lib/compositor";
import { DesignThumb } from "../DesignPanels";
import { buildNewEvent, eventTypeForCategory } from "./eventFlow";
import { TYPE_KEYS } from "./labels";
import Title from "./Title";

interface Props {
  t: TFunction;
  events: EventRecord[];
  defaultLayoutId: string;
  busy: boolean;
  error: string | null;
  onCreate: (input: EventInput, designId: string | null) => void;
  onBack: () => void;
}

/** Beyond this many events the "copy from" pills become a list. */
const MAX_COPY_PILLS = 5;

/** New event: only the name is required. */
export default function CreateEvent({ t, events, defaultLayoutId, busy, error, onCreate, onBack }: Props) {
  const [name, setName] = useState("");
  const [eventType, setEventType] = useState("");
  const [sourceId, setSourceId] = useState<number | null>(null);
  const [design, setDesign] = useState<string | null>(null);
  const [designs, setDesigns] = useState<GalleryItem[]>([]);
  const [layoutId, setLayoutId] = useState(defaultLayoutId);
  const [date, setDate] = useState("");
  const [from, setFrom] = useState("21:00");
  const [to, setTo] = useState("03:00");
  const [missingName, setMissingName] = useState(false);

  useEffect(() => {
    // Offline or unconfigured: the gallery is simply empty and the design can be picked later.
    void listRemoteDesigns().then((r) => setDesigns(r?.items ?? []), () => undefined);
    void listLayouts().then(
      (l) => l?.length && setLayoutId((id) => (l.some((x) => x.id === id) ? id : l[0].id)),
      () => undefined,
    );
  }, []);

  function pickDesign(d: GalleryItem) {
    if (design === d.id) return setDesign(null);
    setDesign(d.id);
    setName((n) => n || d.name.slice(0, MAX_NAME_CHARS));
    setEventType((v) => v || eventTypeForCategory(d.category));
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    if (name.trim() === "") return setMissingName(true);
    const source = events.find((x) => x.id === sourceId) ?? null;
    onCreate(buildNewEvent({ name, eventType, date, from, to, layoutId, source }), design);
  }

  const pill = (label: string, pressed: boolean, onClick: () => void, key?: string | number) => (
    <button key={key} type="button" className="sh-choice" aria-pressed={pressed} onClick={onClick}>
      {label}
    </button>
  );

  return (
    <main className="sh-page sh-create">
      <button type="button" className="ui-pill sh-back" onClick={onBack}>
        ← {t("opBackToEvents")}
      </button>
      <Title text={t("opNewTitle")} mark={t("opNewTitleMark")} />
      <form className="sh-card sh-form" onSubmit={submit} noValidate>
        <label className="sh-row">
          <strong>{t("opName")}</strong>
          <input
            className="sh-input"
            value={name}
            maxLength={MAX_NAME_CHARS}
            placeholder={t("opNamePlaceholder")}
            aria-invalid={missingName}
            aria-describedby={missingName ? "new-name-error" : undefined}
            autoFocus
            onChange={(e) => {
              setName(e.target.value);
              setMissingName(false);
            }}
          />
        </label>
        {missingName && (
          <p id="new-name-error" className="sh-error">
            {t("errRequired")}
          </p>
        )}
        <fieldset className="sh-row stack">
          <legend>{t("opType")}</legend>
          <div className="sh-choices">
            {EVENT_TYPES.map((v) => pill(t(TYPE_KEYS[v]), eventType === v, () => setEventType(eventType === v ? "" : v), v))}
          </div>
        </fieldset>
        {events.length > 0 && events.length <= MAX_COPY_PILLS && (
          <fieldset className="sh-row">
            <legend>{t("opCopyFrom")}</legend>
            <div className="sh-choices">
              {pill(t("opFactory"), sourceId === null, () => setSourceId(null))}
              {events.map((e) => pill(e.name, sourceId === e.id, () => setSourceId(e.id), e.id))}
            </div>
          </fieldset>
        )}
        {events.length > MAX_COPY_PILLS && (
          <label className="sh-row">
            <strong>{t("opCopyFrom")}</strong>
            <select className="sh-input" value={sourceId ?? ""} onChange={(e) => setSourceId(e.target.value === "" ? null : Number(e.target.value))}>
              <option value="">{t("opFactory")}</option>
              {events.map((e) => (
                <option key={e.id} value={e.id}>
                  {e.name}
                </option>
              ))}
            </select>
          </label>
        )}
        {designs.length > 0 && (
          <fieldset className="sh-row stack">
            <legend>{t("designSection")}</legend>
            <p className="sh-muted">{t("opDesignHint")}</p>
            <div className="sh-design-strip">
              {designs.map((d) => (
                <button key={d.id} type="button" className="sh-design-tile" aria-pressed={design === d.id} onClick={() => pickDesign(d)}>
                  <DesignThumb id={d.id} />
                  <span>{d.name}</span>
                </button>
              ))}
            </div>
          </fieldset>
        )}
        <label className="sh-row">
          <strong>{t("opDate")}</strong>
          <input type="date" className="sh-input" value={date} onChange={(e) => setDate(e.target.value)} />
        </label>
        <div className="sh-row">
          <strong>{t("opHours")}</strong>
          <span className="sh-hours">
            <input type="time" className="sh-input" aria-label={t("opHoursFromLabel")} value={from} onChange={(e) => setFrom(e.target.value)} />
            <span>{t("opHoursTo")}</span>
            <input type="time" className="sh-input" aria-label={t("opHoursToLabel")} value={to} onChange={(e) => setTo(e.target.value)} />
          </span>
        </div>
        {error && (
          <p className="sh-error" role="alert">
            {error}
          </p>
        )}
        <button type="submit" className="ui-pill accent sh-big" disabled={busy}>
          {t("opCreateSubmit")}
        </button>
      </form>
    </main>
  );
}
