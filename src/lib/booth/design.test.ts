import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, FakeChannel } = vi.hoisted(() => {
  class FakeChannel {
    onmessage: ((data: unknown) => void) | undefined;
  }
  return { invoke: vi.fn(), FakeChannel };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: FakeChannel }));

import {
  CATEGORY_IDS,
  CATEGORY_KEYS,
  CHECK_LABEL_KEYS,
  apiErrorKey,
  checkReasonKey,
  emptyGenerateForm,
  formatGb,
  formToParams,
  generateDesign,
  parseApiError,
  setApiConfig,
  validateGenerateForm,
} from "./design";
import { dictionaries } from "./i18n";

beforeEach(() => invoke.mockReset());

describe("parseApiError", () => {
  it("splits the stable code from the server message", () => {
    expect(parseApiError("[unauthorized] Clave de servicio inválida o revocada.")).toEqual({
      code: "unauthorized",
      message: "Clave de servicio inválida o revocada.",
    });
  });
  it("accepts Error objects and falls back to internal", () => {
    expect(parseApiError(new Error("[timeout] request timed out")).code).toBe("timeout");
    expect(parseApiError("boom")).toEqual({ code: "internal", message: "boom" });
    expect(parseApiError("[weird_code] x").code).toBe("internal");
  });
  it("every code has a translation in both languages", () => {
    for (const code of ["not_configured", "unauthorized", "rate_limited", "network", "timeout", "busy", "bad_url", "internal"] as const) {
      const key = apiErrorKey(code);
      expect(dictionaries.es[key]).toBeTruthy();
      expect(dictionaries.en[key]).toBeTruthy();
    }
  });
});

describe("generate form", () => {
  it("requires name, age, date and theme; category is optional", () => {
    expect(Object.keys(validateGenerateForm(emptyGenerateForm())).sort()).toEqual(["age", "date", "name", "theme"]);
    const ok = { name: "Ana", age: "15", date: "2026-05-01", theme: "flores", category: "" };
    expect(validateGenerateForm(ok)).toEqual({});
    expect(validateGenerateForm({ ...ok, category: "quinceanos" })).toEqual({});
    expect(validateGenerateForm({ ...ok, category: "nope" })).toEqual({ category: true });
    expect(validateGenerateForm({ ...ok, name: "   " })).toEqual({ name: true });
  });
  it("trims values and maps an empty category to null", () => {
    expect(formToParams({ name: " Ana ", age: "15", date: "d", theme: " t ", category: "" })).toEqual({
      name: "Ana",
      age: "15",
      date: "d",
      theme: "t",
      category: null,
    });
  });
  it("has a label for every category", () => {
    for (const id of CATEGORY_IDS) expect(dictionaries.es[CATEGORY_KEYS[id]]).toBeTruthy();
  });
});

describe("checklist keys", () => {
  it("maps id+reason to a translated text, falling back for unknown reasons", () => {
    expect(checkReasonKey({ id: "printer", reason: "paper_out" })).toBe("checkPrinterPaperOut");
    expect(checkReasonKey({ id: "design", reason: "none_assigned" })).toBe("checkDesignNoneAssigned");
    expect(checkReasonKey({ id: "disk", reason: "weird" })).toBe("checkReasonUnknown");
  });
  it("covers every reason the backend can emit", () => {
    const reasons = {
      design: ["cached", "none_assigned", "not_cached"],
      layout: ["valid", "not_found", "invalid"],
      printer: ["ready", "not_selected", "unreachable", "offline", "paper_out", "paper_jam", "door_open", "error", "low_ink", "unknown"],
      camera: ["present", "configured_missing", "none_found", "error"],
      disk: ["enough", "low", "critical", "unknown"],
    } as const;
    for (const [id, list] of Object.entries(reasons)) {
      expect(dictionaries.es[CHECK_LABEL_KEYS[id as keyof typeof reasons]]).toBeTruthy();
      for (const reason of list) {
        expect(checkReasonKey({ id: id as keyof typeof reasons, reason }), `${id}/${reason}`).not.toBe("checkReasonUnknown");
      }
    }
  });
  it("formats bytes as GB", () => {
    expect(formatGb(3 * 1024 ** 3)).toBe("3.0");
  });
});

describe("tauri calls", () => {
  it("never sends the key unless provided and passes camelCase args", async () => {
    invoke.mockResolvedValue({ baseUrl: "u", keyLabel: "l", hasKey: true });
    await setApiConfig("https://x.app", "lobby", null);
    expect(invoke).toHaveBeenCalledWith("set_api_config", { baseUrl: "https://x.app", keyLabel: "lobby", apiKey: null });
  });
  it("streams progress through a channel", async () => {
    invoke.mockImplementation(async (...call: unknown[]) => {
      const args = call[1] as { onProgress: InstanceType<typeof FakeChannel> };
      args?.onProgress.onmessage?.({ stage: "waiting", elapsedSecs: 4 });
      return { id: "g1", entry: {} };
    });
    const seen: unknown[] = [];
    const r = await generateDesign({ name: "A", age: "1", date: "d", theme: "t", category: null }, (p) => seen.push(p));
    expect(r.id).toBe("g1");
    expect(seen).toEqual([{ stage: "waiting", elapsedSecs: 4 }]);
    expect(invoke.mock.calls[0][0]).toBe("generate_design");
  });
});
