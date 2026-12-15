/** Tauri side of the triggers: one Channel for everything the sources push (no polling). */
import { Channel, invoke } from "@tauri-apps/api/core";
import type { TriggerKind } from "./settings";

export type TriggerMessage =
  | { type: "trigger"; source: TriggerKind; at: number; detail: string | null }
  | { type: "score"; score: number; present: boolean }
  | { type: "link"; source: TriggerKind; connected: boolean; detail: string | null };

/** Starts the sources configured in the effective settings. Resolves to a function that stops them. */
export async function startTriggers(onMessage: (m: TriggerMessage) => void): Promise<() => Promise<void>> {
  const channel = new Channel<TriggerMessage>();
  channel.onmessage = onMessage;
  await invoke("start_triggers", { onEvent: channel });
  return () => invoke<void>("stop_triggers");
}

/** Forwards a key press; matching and debouncing happen in Rust. */
export const triggerKey = (key: string) => invoke<boolean>("trigger_key", { key });

export const setTriggerDiagnostics = (on: boolean) => invoke<void>("set_trigger_diagnostics", { on });

export const listSerialPorts = () => invoke<string[]>("list_serial_ports");

/**
 * Key presses worth forwarding: not auto-repeat (a held button is one press) and not part of a shortcut
 * (Ctrl+Shift+O opens the operator area).
 */
export function shouldForwardKey(e: { key: string; repeat: boolean; ctrlKey: boolean; altKey: boolean; metaKey: boolean }): boolean {
  return !e.repeat && !e.ctrlKey && !e.altKey && !e.metaKey && e.key !== "Shift" && e.key !== "Control" && e.key !== "Alt";
}

/** The operator types "a, Enter, Space" in one field; Rust gets one key per entry. */
export function parseKeyList(text: string): string[] {
  return text
    .split(",")
    .map((k) => k.trim())
    .filter((k) => k !== "")
    .map((k) => (k.toLowerCase() === "space" ? " " : k));
}

export const formatKeyList = (keys: string[]): string => keys.map((k) => (k === " " ? "Space" : k)).join(", ");
