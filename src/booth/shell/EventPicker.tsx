import { useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import type { EventRecord } from "../../lib/booth/events";
import type { Language } from "../../lib/booth/settings";
import type { AppMode } from "../../lib/mirror/settings";
import { DesignThumb } from "../DesignPanels";
import { dateBlock, eventBadge, searchEvents, timeRange } from "./eventFlow";
import { BADGE_KEYS, TYPE_KEYS } from "./labels";
import Title from "./Title";

interface Props {
  t: TFunction;
  lang: Language;
  mode: AppMode;
  /** null while loading. */
  events: EventRecord[] | null;
  busy: boolean;
  onPick: (event: EventRecord) => void;
  onCreate: () => void;
  onBack: () => void;
}

/** "Which event?": searchable list with date, hours, design art and status. */
export default function EventPicker({ t, lang, mode, events, busy, onPick, onCreate, onBack }: Props) {
  const [query, setQuery] = useState("");
  const typeLabel = (type: string) => (type in TYPE_KEYS ? t(TYPE_KEYS[type as keyof typeof TYPE_KEYS]) : type);
  const found = events ? searchEvents(events, query, typeLabel) : [];

  return (
    <main className="sh-page sh-events">
      <button type="button" className="ui-pill sh-back" onClick={onBack}>
        ← {t("opChangeMode", { mode: t(mode === "mirror" ? "opModeMirror" : "opModeBooth") })}
      </button>
      <div className="sh-events-head">
        <Title text={t("opPickTitle")} mark={t("opPickTitleMark")} />
        <button type="button" className="ui-pill accent sh-big" onClick={onCreate}>
          {t("opCreateEvent")}
        </button>
      </div>
      <input
        type="search"
        className="sh-input sh-search"
        aria-label={t("opSearch")}
        placeholder={t("opSearch")}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      {events === null && <p role="status">{t("manualLoading")}</p>}
      {events && events.length === 0 && <p className="sh-muted">{t("eventsEmpty")}</p>}
      {events && events.length > 0 && found.length === 0 && <p className="sh-muted">{t("opNoMatches")}</p>}
      <ul className="sh-event-list">
        {found.map((e) => {
          const badge = eventBadge(e);
          const date = dateBlock(e.startsAt, lang);
          const detail = [e.eventType ? typeLabel(e.eventType) : e.clientName, timeRange(e.startsAt, e.endsAt, lang)].filter(Boolean).join(", ");
          return (
            <li key={e.id}>
              <button type="button" className="sh-event" disabled={busy} onClick={() => onPick(e)}>
                <span className="sh-date">
                  {date ? (
                    <>
                      <span className="ui-display">{date.day}</span>
                      <small>{date.month}</small>
                    </>
                  ) : (
                    <small>{t("opNoDate")}</small>
                  )}
                </span>
                <DesignThumb id={e.designRemoteId} className="sh-event-art" />
                <span className="sh-event-text">
                  <strong>{e.name}</strong>
                  <span>{detail}</span>
                </span>
                <span className={`sh-badge ${badge}`}>{t(BADGE_KEYS[badge])}</span>
              </button>
            </li>
          );
        })}
      </ul>
    </main>
  );
}
