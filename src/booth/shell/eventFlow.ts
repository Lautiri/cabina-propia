/** Pure rules of the "which event?" step: activation, list badges, search and the create form. */
import { emptyForm, eventToForm, formToInput, type EventInput, type EventRecord, type EventType } from "../../lib/booth/events";
import type { Language } from "../../lib/booth/settings";

export type EventChoice =
  | { kind: "open" }
  | { kind: "readonly" }
  | { kind: "activate" }
  | { kind: "conflict"; active: EventRecord };

export const activeEvent = (events: EventRecord[]): EventRecord | null => events.find((e) => e.status === "active") ?? null;

/** What picking an event means: only one can be active and a closed one can never be reopened. */
export function choiceFor(event: EventRecord, events: EventRecord[]): EventChoice {
  if (event.status === "active") return { kind: "open" };
  if (event.status === "closed") return { kind: "readonly" };
  const active = activeEvent(events);
  return active ? { kind: "conflict", active } : { kind: "activate" };
}

export type EventBadge = "finished" | "open" | "missingDesign" | "ready";

export function eventBadge(e: EventRecord): EventBadge {
  if (e.status === "closed") return "finished";
  if (e.status === "active") return "open";
  return e.designRemoteId ? "ready" : "missingDesign";
}

const fold = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

/** Upcoming first (by date, undated after), finished last. Matches name, client or type label. */
export function searchEvents(events: EventRecord[], query: string, typeLabel: (type: string) => string): EventRecord[] {
  const q = fold(query.trim());
  const rank = (e: EventRecord) => (e.status === "closed" ? 2 : e.startsAt ? 0 : 1);
  return events
    .filter((e) => q === "" || [e.name, e.clientName, e.eventType ? typeLabel(e.eventType) : ""].some((s) => fold(s).includes(q)))
    .sort((a, b) => rank(a) - rank(b) || (a.startsAt ?? "").localeCompare(b.startsAt ?? "") || b.id - a.id);
}

const locale = (lang: Language) => (lang === "es" ? "es-AR" : "en-US");

/** Wall-clock strings carry no zone, so they are read as local time. */
function parseWallClock(value: string | null): Date | null {
  if (!value) return null;
  const d = new Date(value);
  return Number.isNaN(d.getTime()) ? null : d;
}

export function dateBlock(value: string | null, lang: Language): { day: string; month: string } | null {
  const d = parseWallClock(value);
  if (!d) return null;
  const month = d.toLocaleDateString(locale(lang), { month: "short" }).replace(".", "");
  return { day: String(d.getDate()), month: `${month} ${d.getFullYear()}`.toUpperCase() };
}

const hour = (value: string | null) => (value && value.length >= 16 ? value.slice(11, 16) : "");

export function timeRange(start: string | null, end: string | null, lang: Language): string {
  return [hour(start), hour(end)].filter(Boolean).join(lang === "es" ? " a " : " to ");
}

export function longDate(value: string | null, lang: Language): string {
  const d = parseWallClock(value);
  if (!d) return "";
  const text = d.toLocaleDateString(locale(lang), { weekday: "long", day: "numeric", month: "long" }).replace(",", "");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function eventTypeForCategory(category: string | null): EventType | "" {
  if (!category) return "";
  if (category === "casamiento" || category === "quinceanos" || category === "egresados") return category;
  if (category.startsWith("cumple") || category === "18anos") return "cumpleanos";
  return "otro";
}

export interface NewEvent {
  name: string;
  eventType: string;
  /** `YYYY-MM-DD` or "". */
  date: string;
  from: string;
  to: string;
  layoutId: string;
  /** Event whose settings are copied; null starts from the factory defaults. */
  source: EventRecord | null;
}

function nextDay(date: string): string {
  const [y, m, d] = date.split("-").map(Number);
  const n = new Date(y, m - 1, d + 1);
  const pad = (v: number) => String(v).padStart(2, "0");
  return `${n.getFullYear()}-${pad(n.getMonth() + 1)}-${pad(n.getDate())}`;
}

export function buildNewEvent({ name, eventType, date, from, to, layoutId, source }: NewEvent): EventInput {
  const copied = source
    ? { ...eventToForm(source), clientName: "", hardStop: "", startsAt: "", endsAt: "" }
    : emptyForm(layoutId);
  const startsAt = date && from ? `${date}T${from}` : "";
  const endsAt = date && to ? `${from && to < from ? nextDay(date) : date}T${to}` : "";
  return formToInput({ ...copied, name, eventType, startsAt, endsAt });
}
