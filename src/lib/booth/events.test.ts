import { describe, expect, it } from "vitest";
import {
  emptyForm,
  eventToForm,
  formToInput,
  limitCodeFromError,
  limitMessageKey,
  localInputToMs,
  msToLocalInput,
  parseEffectiveSettings,
  validateEventForm,
  type EventForm,
  type EventRecord,
} from "./events";
import { dictionaries } from "./i18n";
import { DEFAULT_SETTINGS } from "./settings";
import { VEKO_THEME } from "./theme";

const valid = (over: Partial<EventForm> = {}): EventForm => ({ ...emptyForm("10X15-1"), name: "Boda Ana", ...over });

describe("event form validation", () => {
  it("accepts a minimal form and a fully filled one", () => {
    expect(validateEventForm(valid())).toEqual({});
    const full = valid({
      clientName: "Ana",
      startsAt: "2026-05-01T20:00",
      endsAt: "2026-05-02T04:00",
      shotsPerSession: "6",
      countdownSeconds: "5",
      copies: "2",
      maxPrints: "300",
      maxSessions: "150",
      accentColor: "#ff00aa",
      hardStop: "2026-05-02T03:30",
    });
    expect(validateEventForm(full)).toEqual({});
  });

  it("requires name and layout", () => {
    const e = validateEventForm(valid({ name: "  ", layoutId: "" }));
    expect(e.name?.key).toBe("errRequired");
    expect(e.layoutId?.key).toBe("errRequired");
  });

  it("checks numeric ranges and integers, reporting the bounds", () => {
    const e = validateEventForm(valid({ shotsPerSession: "9", countdownSeconds: "0", copies: "1.5", maxPrints: "0", maxSessions: "abc" }));
    expect(e.shotsPerSession).toEqual({ key: "errRange", params: { min: 1, max: 8 } });
    expect(e.countdownSeconds?.key).toBe("errRange");
    expect(e.copies?.key).toBe("errRange");
    expect(e.maxPrints?.key).toBe("errRange");
    expect(e.maxSessions?.key).toBe("errRange");
  });

  it("checks the guest flow ranges", () => {
    const e = validateEventForm(valid({ printShowSeconds: "4", photoSlideSeconds: "16", delayBetweenShotsMs: "10001", startText: "x".repeat(81) }));
    expect([e.printShowSeconds?.key, e.photoSlideSeconds?.key, e.delayBetweenShotsMs?.key, e.startText?.key]).toEqual(["errRange", "errRange", "errRange", "errTooLong"]);
  });

  it("rejects impossible dates and an end before the start", () => {
    expect(validateEventForm(valid({ startsAt: "2026-02-31T10:00" })).startsAt?.key).toBe("errDate");
    expect(validateEventForm(valid({ endsAt: "mañana" })).endsAt?.key).toBe("errDate");
    const e = validateEventForm(valid({ startsAt: "2026-05-02T10:00", endsAt: "2026-05-01T10:00" }));
    expect(e.endsAt?.key).toBe("errEndBeforeStart");
  });

  it("rejects bad colors and over-long texts (by characters, not bytes)", () => {
    expect(validateEventForm(valid({ accentColor: "red" })).accentColor?.key).toBe("errColor");
    expect(validateEventForm(valid({ phoneText: "ñ".repeat(80) })).phoneText).toBeUndefined();
    expect(validateEventForm(valid({ phoneText: "ñ".repeat(81) })).phoneText?.key).toBe("errTooLong");
    expect(validateEventForm(valid({ name: "x".repeat(81) })).name?.key).toBe("errTooLong");
  });

  it("every validation message key exists in both languages", () => {
    for (const k of ["errRequired", "errRange", "errTooLong", "errDate", "errEndBeforeStart", "errColor"] as const) {
      expect(dictionaries.es[k]).toBeTruthy();
      expect(dictionaries.en[k]).toBeTruthy();
    }
  });
});

describe("form <-> input conversion", () => {
  it("empty optional fields become null and numbers are parsed", () => {
    const input = formToInput(valid({ copies: "2", maxPrints: "300", welcomeText: "Hola" }));
    expect(input.overrides.copies).toBe(2);
    expect(input.overrides.shotsPerSession).toBeNull();
    expect(input.overrides.welcomeText).toBe("Hola");
    expect(input.overrides.thanksText).toBeNull();
    expect(input.maxPrints).toBe(300);
    expect(input.maxSessions).toBeNull();
    expect(input.startsAt).toBeNull();
    expect(input.hardStopAt).toBeNull();
  });

  it("round-trips through an event record", () => {
    const form = valid({ clientName: "Ana", startsAt: "2026-05-01T20:00", shotsPerSession: "6", brandingTitle: "Boda", accentColor: "#112233", maxPrints: "50", hardStop: "2026-05-02T03:30" });
    const rec = { ...formToInput(form), id: 1, status: "draft" } as EventRecord;
    expect(eventToForm(rec)).toEqual(form);
  });

  it("the event mode is optional and round-trips", () => {
    expect(formToInput(valid()).overrides.mode).toBeNull();
    expect(formToInput(valid({ mode: "mirror" })).overrides.mode).toBe("mirror");
    expect(formToInput(valid({ mode: "garbage" })).overrides.mode).toBeNull();
    const form = valid({ mode: "mirror" });
    const rec = { ...formToInput(form), id: 1, status: "draft" } as EventRecord;
    expect(eventToForm(rec)).toEqual(form);
    const legacy = { ...rec, overrides: { ...rec.overrides, mode: undefined } } as unknown as EventRecord;
    expect(eventToForm(legacy).mode).toBe("");
  });

  it("upload choices default to strips only and survive the round trip", () => {
    expect(formToInput(valid()).overrides.upload).toEqual({ strips: true, rawPhotos: false, media: false, sessionVideo: true });
    const form = valid({ uploadStrips: false, uploadRawPhotos: true, uploadMedia: true, uploadSessionVideo: false });
    const rec = { ...formToInput(form), id: 1, status: "draft" } as EventRecord;
    expect(eventToForm(rec)).toEqual(form);
  });

  it("records stored before upload choices existed fall back to the defaults", () => {
    const rec = { ...formToInput(valid()), id: 1, status: "draft" } as EventRecord;
    const legacy = { ...rec, overrides: { ...rec.overrides, upload: undefined } } as unknown as EventRecord;
    const f = eventToForm(legacy);
    expect([f.uploadStrips, f.uploadRawPhotos, f.uploadMedia, f.uploadSessionVideo]).toEqual([true, false, false, true]);
  });

  it("the event type and guest flow overrides are optional and round-trip", () => {
    const blank = formToInput(valid());
    expect(blank.eventType).toBeNull();
    for (const k of ["startText", "printShowSeconds", "photoSlideSeconds", "sessionVideo", "themeSource", "delayBetweenShotsMs"] as const) {
      expect(blank.overrides[k]).toBeNull();
    }
    const form = valid({ eventType: "casamiento", startText: "Dale", printShowSeconds: "20", photoSlideSeconds: "3", sessionVideo: "off", themeSource: "veko", delayBetweenShotsMs: "500" });
    const input = formToInput(form);
    expect(input.eventType).toBe("casamiento");
    expect(input.overrides).toMatchObject({ startText: "Dale", printShowSeconds: 20, photoSlideSeconds: 3, sessionVideo: false, themeSource: "veko", delayBetweenShotsMs: 500 });
    expect(eventToForm({ ...input, id: 1, status: "draft" } as EventRecord)).toEqual(form);
    expect(formToInput(valid({ eventType: "bautismo" })).eventType).toBeNull();
  });

  it("records stored before the guest flow settings existed still open", () => {
    const rec = { ...formToInput(valid()), id: 1, status: "draft", eventType: undefined, overrides: { branding: { title: null, accentColor: null } } } as unknown as EventRecord;
    const f = eventToForm(rec);
    expect([f.eventType, f.startText, f.printShowSeconds, f.sessionVideo, f.themeSource, f.delayBetweenShotsMs, f.shotsPerSession]).toEqual(["", "", "", "", "", "", ""]);
  });

  it("local datetime <-> ms is symmetric", () => {
    const ms = localInputToMs("2026-05-02T03:30");
    expect(ms).not.toBeNull();
    expect(msToLocalInput(ms as number)).toBe("2026-05-02T03:30");
    expect(localInputToMs("2026-02-30T10:00")).toBeNull();
    expect(localInputToMs("nope")).toBeNull();
  });
});

describe("limit codes", () => {
  it("finds the stable code in a command error and maps it to a message", () => {
    expect(limitCodeFromError("event_print_limit")).toBe("event_print_limit");
    expect(limitCodeFromError(new Error("invoke failed: event_session_limit"))).toBe("event_session_limit");
    expect(limitCodeFromError("something else")).toBeNull();
    expect(dictionaries.es[limitMessageKey("event_print_limit")]).toBe("Se alcanzó el límite de impresiones del evento");
    expect(dictionaries.es[limitMessageKey("event_hard_stop")]).toBeTruthy();
  });
});

describe("effective settings parsing", () => {
  it("keeps booth settings and exposes event extras", () => {
    const e = parseEffectiveSettings({ ...DEFAULT_SETTINGS, copies: 3, eventId: 4, eventName: "Boda", phoneText: "WA 555", branding: { title: "Ana", accentColor: "#112233" } });
    expect(e.copies).toBe(3);
    expect(e.eventId).toBe(4);
    expect(e.phoneText).toBe("WA 555");
    expect(e.branding).toEqual({ title: "Ana", accentColor: "#112233" });
  });

  it("falls back to defaults without an event", () => {
    const e = parseEffectiveSettings(null);
    expect(e.copies).toBe(DEFAULT_SETTINGS.copies);
    expect(e.eventId).toBeNull();
    expect(e.branding).toEqual({ title: null, accentColor: null });
    expect([e.eventType, e.designRemoteId, e.theme]).toEqual([null, null, null]);
  });

  it("exposes the event type, design and a valid theme only", () => {
    const e = parseEffectiveSettings({ ...DEFAULT_SETTINGS, eventType: "empresa", designRemoteId: "d1", theme: VEKO_THEME });
    expect([e.eventType, e.designRemoteId, e.theme]).toEqual(["empresa", "d1", VEKO_THEME]);
    expect(parseEffectiveSettings({ theme: { bg: "red" } }).theme).toBeNull();
  });
});
