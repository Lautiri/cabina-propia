import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { DEFAULT_SETTINGS } from "./settings";
import { changeOperatorPin, loadSettings, printTestPage, saveSettings, verifyOperatorPin } from "./api";

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(undefined);
});

describe("booth api", () => {
  it("normalizes stored settings through parseSettings", async () => {
    invoke.mockResolvedValueOnce({ countdownSeconds: 6 });
    const s = await loadSettings();
    expect(invoke).toHaveBeenCalledWith("get_booth_settings");
    expect(s.countdownSeconds).toBe(6);
    expect(s.copies).toBe(DEFAULT_SETTINGS.copies);
  });

  it("validates before saving and never calls the backend with invalid data", async () => {
    const r = await saveSettings({ ...DEFAULT_SETTINGS, copies: 0 });
    expect(r.ok).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("saves valid settings under `settings`", async () => {
    invoke.mockResolvedValueOnce(DEFAULT_SETTINGS);
    const r = await saveSettings(DEFAULT_SETTINGS);
    expect(r).toEqual({ ok: true, value: DEFAULT_SETTINGS });
    expect(invoke).toHaveBeenCalledWith("save_booth_settings", { settings: DEFAULT_SETTINGS });
  });

  it("pin and test-print commands use camelCase args", async () => {
    invoke.mockResolvedValueOnce(true);
    expect(await verifyOperatorPin("1234")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("verify_operator_pin", { pin: "1234" });
    await changeOperatorPin("0000", "4821");
    expect(invoke).toHaveBeenCalledWith("change_operator_pin", { current: "0000", new: "4821" });
    await printTestPage({ printer: "P", overscanPct: 2, offsetXPct: 0.5, offsetYPct: -0.5 });
    expect(invoke).toHaveBeenCalledWith("print_test_page", { printer: "P", overscanPct: 2, offsetXPct: 0.5, offsetYPct: -0.5 });
  });
});
