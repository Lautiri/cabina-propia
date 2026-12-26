import { describe, expect, it } from "vitest";
import type { EventRecord } from "../../lib/booth/events";
import { emptyForm, formToInput } from "../../lib/booth/events";
import {
  activeEvent,
  buildNewEvent,
  choiceFor,
  dateBlock,
  eventBadge,
  eventTypeForCategory,
  searchEvents,
  timeRange,
} from "./eventFlow";

export function makeEvent(patch: Partial<EventRecord> = {}): EventRecord {
  return {
    ...formToInput({ ...emptyForm("10X15-1"), name: "Fiesta" }),
    id: 1,
    status: "draft",
    designRemoteId: null,
    designOverlayPath: null,
    driveFolderId: null,
    driveFolderUrl: null,
    theme: null,
    createdAt: "2026-01-01 00:00:00",
    updatedAt: "2026-01-01 00:00:00",
    ...patch,
  };
}

describe("choiceFor", () => {
  const draft = makeEvent({ id: 2 });
  const active = makeEvent({ id: 3, status: "active" });

  it("opens the active event and shows a closed one read-only", () => {
    expect(choiceFor(active, [active, draft])).toEqual({ kind: "open" });
    expect(choiceFor(makeEvent({ status: "closed" }), [active])).toEqual({ kind: "readonly" });
  });

  it("activates a draft when nothing else is active", () => {
    expect(choiceFor(draft, [draft])).toEqual({ kind: "activate" });
  });

  it("reports the event in the way, because only one can be active", () => {
    expect(choiceFor(draft, [active, draft])).toEqual({ kind: "conflict", active });
    expect(activeEvent([draft, active])).toBe(active);
    expect(activeEvent([draft])).toBeNull();
  });
});

describe("eventBadge", () => {
  it("is finished, open, missing design or ready", () => {
    expect(eventBadge(makeEvent({ status: "closed", designRemoteId: "d" }))).toBe("finished");
    expect(eventBadge(makeEvent({ status: "active" }))).toBe("open");
    expect(eventBadge(makeEvent())).toBe("missingDesign");
    expect(eventBadge(makeEvent({ designRemoteId: "d" }))).toBe("ready");
  });
});

describe("searchEvents", () => {
  const events = [
    makeEvent({ id: 1, name: "Sin fecha" }),
    makeEvent({ id: 2, name: "Boda Ana", startsAt: "2027-02-13T21:00", eventType: "casamiento" }),
    makeEvent({ id: 3, name: "Fin de año", startsAt: "2026-12-31T22:00", clientName: "Acme" }),
    makeEvent({ id: 4, name: "Viejo", status: "closed", startsAt: "2026-01-01T20:00" }),
  ];
  const ids = (q: string) => searchEvents(events, q, (k) => (k === "casamiento" ? "Casamiento" : k)).map((e) => e.id);

  it("puts upcoming events first by date, undated after, finished last", () => {
    expect(ids("")).toEqual([3, 2, 1, 4]);
  });

  it("matches name, client or type ignoring case and accents", () => {
    expect(ids("ano")).toEqual([3]);
    expect(ids("CASAM")).toEqual([2]);
    expect(ids("acme")).toEqual([3]);
    expect(ids("zzz")).toEqual([]);
  });
});

describe("date helpers", () => {
  it("splits the date block and formats the hour range", () => {
    expect(dateBlock("2026-12-31T22:00", "es")).toEqual({ day: "31", month: "DIC 2026" });
    expect(dateBlock(null, "es")).toBeNull();
    expect(timeRange("2026-12-31T22:00", "2027-01-01T05:00", "es")).toBe("22:00 a 05:00");
    expect(timeRange("2026-12-31T22:00", null, "en")).toBe("22:00");
    expect(timeRange(null, null, "es")).toBe("");
  });
});

describe("eventTypeForCategory", () => {
  it("maps platform categories onto event types", () => {
    expect(eventTypeForCategory("casamiento")).toBe("casamiento");
    expect(eventTypeForCategory("cumple-50")).toBe("cumpleanos");
    expect(eventTypeForCategory("18anos")).toBe("cumpleanos");
    expect(eventTypeForCategory("baby-shower")).toBe("otro");
    expect(eventTypeForCategory(null)).toBe("");
  });
});

describe("buildNewEvent", () => {
  const base = { name: "  Fiesta  ", eventType: "", date: "", from: "21:00", to: "03:00", layoutId: "10X15-1", source: null };

  it("only needs a name", () => {
    const input = buildNewEvent(base);
    expect(input).toMatchObject({ name: "Fiesta", eventType: null, startsAt: null, endsAt: null, layoutId: "10X15-1" });
    expect(input.overrides.countdownSeconds).toBeNull();
  });

  it("ends on the next day when the end hour is earlier than the start", () => {
    const input = buildNewEvent({ ...base, date: "2026-12-31" });
    expect(input.startsAt).toBe("2026-12-31T21:00");
    expect(input.endsAt).toBe("2027-01-01T03:00");
  });

  it("copies settings and limits from another event but not its identity or hard stop", () => {
    const source = makeEvent({
      name: "Otro",
      clientName: "Acme",
      layoutId: "10X15-7",
      maxPrints: 100,
      hardStopAt: 5_000_000,
      overrides: { ...makeEvent().overrides, countdownSeconds: 5, welcomeText: "Hola" },
    });
    const input = buildNewEvent({ ...base, source });
    expect(input).toMatchObject({ name: "Fiesta", clientName: "", layoutId: "10X15-7", maxPrints: 100, hardStopAt: null });
    expect(input.overrides).toMatchObject({ countdownSeconds: 5, welcomeText: "Hola" });
  });
});
