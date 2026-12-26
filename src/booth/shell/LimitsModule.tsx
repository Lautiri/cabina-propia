import type { TFunction, TKey } from "../../lib/booth/i18n";
import type { EventRecord } from "../../lib/booth/events";
import { useEventForm } from "./useEventForm";

interface Props {
  t: TFunction;
  event: EventRecord;
  onEventChanged: (e: EventRecord) => void;
  onDirty: (d: boolean) => void;
}

export default function LimitsModule({ t, event, onEventChanged, onDirty }: Props) {
  const { form, set, error, dirty, status, save } = useEventForm(t, event, onEventChanged, onDirty);
  const input = (key: "maxPrints" | "maxSessions" | "hardStop", label: TKey, type: string) => (
    <label className="sh-row">
      <strong>{t(label)}</strong>
      <input type={type} className="sh-input" min={type === "number" ? 1 : undefined} value={form[key]} aria-invalid={!!error(key)} onChange={(e) => set(key, e.target.value)} />
      {error(key) && <span className="sh-error">{error(key)}</span>}
    </label>
  );
  return (
    <div className="sh-module">
      <header>
        <h1 className="ui-display sh-h1" tabIndex={-1}>
          {t("sectionLimits")}
        </h1>
        <p className="sh-muted">{t("opScopeEventHint")}</p>
      </header>
      <section className="sh-card">
        <h2>{t("opEventCard")}</h2>
        {input("maxPrints", "maxPrints", "number")}
        {input("maxSessions", "maxSessions", "number")}
        {input("hardStop", "hardStop", "datetime-local")}
      </section>
      <div className="sh-savebar">
        <span role="status">{status ?? (dirty ? t("opUnsaved") : "")}</span>
        <button type="button" className="ui-pill accent" disabled={!dirty} onClick={() => void save()}>
          {t("opSave")}
        </button>
      </div>
    </div>
  );
}
