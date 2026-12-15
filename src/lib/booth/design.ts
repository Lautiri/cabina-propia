/** Design platform client on the frontend: types, error codes, generate-form validation and Tauri calls. */
import { Channel, invoke } from "@tauri-apps/api/core";
import { dictionaries, type TKey } from "./i18n";
import type { EventRecord } from "./events";

export interface ApiConfigView {
  baseUrl: string;
  keyLabel: string;
  hasKey: boolean;
}

export interface DesignSummary {
  id: string;
  name: string;
  age: string;
  date: string;
  theme: string;
  category: string | null;
  createdAt: string;
  version: number;
}

export interface GalleryItem extends DesignSummary {
  cached: boolean;
  stale: boolean;
}

export interface RemoteList {
  items: GalleryItem[];
  /** The list comes from the local cache. */
  offline: boolean;
}

export interface CachedEntry {
  remoteId: string;
  version: number;
  path: string;
  size: number;
  lastUsedAt: number;
}

export type Progress = { stage: "submitting" } | { stage: "waiting"; elapsedSecs: number } | { stage: "saving" };

export interface GeneratedDesign {
  id: string;
  entry: CachedEntry;
}

export interface GenerateParams {
  name: string;
  age: string;
  date: string;
  theme: string;
  category: string | null;
}

/** Category ids accepted by the platform (`lib/ai/eventCategory.ts`). */
export const CATEGORY_IDS = [
  "quinceanos",
  "casamiento",
  "18anos",
  "cumple-infantil",
  "cumpleanos",
  "aniversario",
  "cumple-50",
  "bautismo",
  "egresados",
  "baby-shower",
] as const;
export type CategoryId = (typeof CATEGORY_IDS)[number];

export const CATEGORY_KEYS: Record<CategoryId, TKey> = {
  quinceanos: "catQuinceanos",
  casamiento: "catCasamiento",
  "18anos": "cat18anos",
  "cumple-infantil": "catCumpleInfantil",
  cumpleanos: "catCumpleanos",
  aniversario: "catAniversario",
  "cumple-50": "catCumple50",
  bautismo: "catBautismo",
  egresados: "catEgresados",
  "baby-shower": "catBabyShower",
};

export type ChecklistLevel = "ok" | "warn" | "fail";
export interface CheckItem {
  id: "design" | "layout" | "printer" | "camera" | "disk";
  level: ChecklistLevel;
  reason: string;
  detail: string | null;
}
export interface Checklist {
  items: CheckItem[];
  ready: boolean;
}

export type PrefetchOutcome =
  | { status: "noDesign" }
  | { status: "fresh" | "downloaded" | "offlineCache"; path: string }
  | { status: "missing"; reason: string };

// ---- errors ------------------------------------------------------------------------------

export type ApiErrorCode =
  | "not_configured"
  | "unauthorized"
  | "rate_limited"
  | "not_found"
  | "bad_request"
  | "server"
  | "network"
  | "timeout"
  | "malformed"
  | "cancelled"
  | "busy"
  | "bad_url"
  | "internal";

export interface ParsedApiError {
  code: ApiErrorCode;
  /** The server's own (Spanish) text, when it sent one. */
  message: string;
}

const CODE_KEYS: Record<ApiErrorCode, TKey> = {
  not_configured: "apiErrNotConfigured",
  unauthorized: "apiErrUnauthorized",
  rate_limited: "apiErrRateLimited",
  not_found: "apiErrNotFound",
  bad_request: "apiErrBadRequest",
  server: "apiErrServer",
  network: "apiErrNetwork",
  timeout: "apiErrTimeout",
  malformed: "apiErrMalformed",
  cancelled: "apiErrCancelled",
  busy: "apiErrBusy",
  bad_url: "apiErrBadUrl",
  internal: "apiErrInternal",
};

/** Backend errors look like `[code] message`. Anything else is reported as `internal`. */
export function parseApiError(err: unknown): ParsedApiError {
  const text = err instanceof Error ? err.message : String(err);
  const m = /^\[(\w+)\]\s*(.*)$/s.exec(text);
  if (m && m[1] in CODE_KEYS) return { code: m[1] as ApiErrorCode, message: m[2] };
  return { code: "internal", message: text };
}

export const apiErrorKey = (code: ApiErrorCode): TKey => CODE_KEYS[code];

// ---- generate form -----------------------------------------------------------------------

export interface GenerateForm {
  name: string;
  age: string;
  date: string;
  theme: string;
  category: string;
}

export const emptyGenerateForm = (): GenerateForm => ({ name: "", age: "", date: "", theme: "", category: "" });

export type GenerateErrors = Partial<Record<keyof GenerateForm, true>>;

/** Mirrors the platform: name, age, date and theme are required; category is optional. */
export function validateGenerateForm(f: GenerateForm): GenerateErrors {
  const errors: GenerateErrors = {};
  for (const k of ["name", "age", "date", "theme"] as const) if (f[k].trim() === "") errors[k] = true;
  if (f.category && !(CATEGORY_IDS as readonly string[]).includes(f.category)) errors.category = true;
  return errors;
}

export const formToParams = (f: GenerateForm): GenerateParams => ({
  name: f.name.trim(),
  age: f.age.trim(),
  date: f.date.trim(),
  theme: f.theme.trim(),
  category: f.category || null,
});

// ---- checklist helpers -------------------------------------------------------------------

export const CHECK_LABEL_KEYS: Record<CheckItem["id"], TKey> = {
  design: "checkDesign",
  layout: "checkLayout",
  printer: "checkPrinter",
  camera: "checkCamera",
  disk: "checkDisk",
};

/** `design` + `none_assigned` -> `checkDesignNoneAssigned`; unknown reasons fall back to a generic text. */
export function checkReasonKey(item: Pick<CheckItem, "id" | "reason">): TKey {
  const camel = item.reason.replace(/(^|_)(\w)/g, (_, __, c: string) => c.toUpperCase());
  const key = `check${item.id[0].toUpperCase()}${item.id.slice(1)}${camel}`;
  return (key in dictionaries.es ? key : "checkReasonUnknown") as TKey;
}

/** Disk detail is raw bytes; show it in GB with one decimal. */
export const formatGb = (bytes: number) => (bytes / 1024 ** 3).toFixed(1);

// ---- Tauri calls -------------------------------------------------------------------------

export const getApiConfig = () => invoke<ApiConfigView>("get_api_config");
export const setApiConfig = (baseUrl: string, keyLabel: string, apiKey: string | null) =>
  invoke<ApiConfigView>("set_api_config", { baseUrl, keyLabel, apiKey });
export const testApiConnection = () => invoke<{ designCount: number }>("test_api_connection");
export const listRemoteDesigns = () => invoke<RemoteList>("list_remote_designs");
export const getDesignThumb = (remoteId: string) => invoke<string | null>("get_design_thumb", { remoteId });
export const cacheDesign = (remoteId: string, version: number | null = null) => invoke<CachedEntry>("cache_design", { remoteId, version });
export const getCachedDesign = (remoteId: string) => invoke<CachedEntry | null>("get_cached_design", { remoteId });
export const assignEventDesign = (eventId: number, remoteId: string | null) =>
  invoke<EventRecord>("assign_event_design", { eventId, remoteId });
export const cancelGeneration = () => invoke<boolean>("cancel_generation");
export const preEventCheck = (eventId: number | null = null) => invoke<Checklist>("pre_event_check", { eventId });

export function generateDesign(params: GenerateParams, onProgress: (p: Progress) => void): Promise<GeneratedDesign> {
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return invoke<GeneratedDesign>("generate_design", { params, onProgress: channel });
}
