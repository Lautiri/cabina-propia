import { useEffect, useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import { eventToForm, formToInput, updateEvent, validateEventForm, type EventForm, type EventRecord } from "../../lib/booth/events";
import { errorText } from "./labels";

/** Editing of the event's own data (identity, dates, template, limits). */
export function useEventForm(t: TFunction, event: EventRecord, onEventChanged: (e: EventRecord) => void, onDirty: (d: boolean) => void) {
  const [base, setBase] = useState<EventForm>(() => eventToForm(event));
  const [form, setForm] = useState<EventForm>(base);
  const [status, setStatus] = useState<string | null>(null);
  const issues = validateEventForm(form);
  const dirty = JSON.stringify(form) !== JSON.stringify(base);
  useEffect(() => {
    onDirty(dirty);
  }, [dirty, onDirty]);

  const set = (key: keyof EventForm, value: string) => {
    setStatus(null);
    setForm((f) => ({ ...f, [key]: value }));
  };
  const error = (key: keyof EventForm) => {
    const issue = issues[key];
    return issue ? t(issue.key, issue.params) : undefined;
  };

  async function save() {
    if (Object.keys(issues).length > 0) return setStatus(t("settingsInvalid"));
    try {
      // Overrides are edited elsewhere: send the stored ones, not a stale copy.
      const updated = await updateEvent(event.id, { ...formToInput(form), overrides: event.overrides });
      onEventChanged(updated);
      setBase(form);
      setStatus(t("eventSaved"));
    } catch (e) {
      setStatus(errorText(e));
    }
  }

  return { form, set, error, dirty, status, save };
}
