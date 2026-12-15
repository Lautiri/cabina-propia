import { invoke } from "@tauri-apps/api/core";
import { type BoothSettings, parseSettings, validateSettings, type ValidationResult } from "./settings";

export async function loadSettings(): Promise<BoothSettings> {
  return parseSettings(await invoke<unknown>("get_booth_settings"));
}

/** Validates locally first for instant field errors; Rust validates again as the source of truth. */
export async function saveSettings(settings: BoothSettings): Promise<ValidationResult> {
  const local = validateSettings(settings);
  if (!local.ok) return local;
  const saved = await invoke<BoothSettings>("save_booth_settings", { settings });
  return { ok: true, value: parseSettings(saved) };
}

export const verifyOperatorPin = (pin: string) => invoke<boolean>("verify_operator_pin", { pin });

export const changeOperatorPin = (current: string, newPin: string) =>
  invoke<void>("change_operator_pin", { current, new: newPin });

export const operatorPinIsDefault = () => invoke<boolean>("operator_pin_is_default");

export const printTestPage = (args: { printer: string; overscanPct: number; offsetXPct: number; offsetYPct: number }) =>
  invoke<void>("print_test_page", args);

/** Blob URL of a small JPEG of a saved capture. Caller revokes it. */
export async function captureThumbnailUrl(captureId: number, maxEdge = 640): Promise<string> {
  const bytes = await invoke<ArrayBuffer>("capture_thumbnail", { captureId, maxEdge });
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
}
