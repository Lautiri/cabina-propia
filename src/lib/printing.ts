import { Channel, invoke } from "@tauri-apps/api/core";

export type PrinterStatus =
  | "ready"
  | "offline"
  | "paperOut"
  | "paperJam"
  | "doorOpen"
  | "lowInk"
  | "error"
  | "unknown";

export interface PrinterInfo {
  name: string;
  is_default: boolean;
  status: PrinterStatus;
}

export type JobState = "queued" | "printing" | "done" | "failed" | "cancelled";

export interface PrintJob {
  id: number;
  composition_id: number | null;
  printer: string;
  copies: number;
  state: JobState;
  attempts: number;
  last_error: string | null;
  next_attempt_at: number | null;
  enqueued_at: number;
  created_at: string;
  updated_at: string;
}

export type PrintEvent =
  | { type: "job"; job: PrintJob }
  | { type: "printer"; printer: string; status: PrinterStatus };

export interface EnqueueResult {
  job: PrintJob;
  deduplicated: boolean;
}

export const listPrinters = () => invoke<PrinterInfo[]>("list_printers");

export const printerStatus = (name: string) => invoke<PrinterStatus>("printer_status", { name });

export const enqueuePrint = (args: { compositionId: number; printer?: string; copies: number }) =>
  invoke<EnqueueResult>("enqueue_print", args);

export const cancelPrint = (jobId: number) => invoke<PrintJob>("cancel_print", { jobId });

export const retryPrint = (jobId: number) => invoke<PrintJob>("retry_print", { jobId });

export const listPrintJobs = (limit: number) => invoke<PrintJob[]>("list_print_jobs", { limit });

/** Queue and printer-status changes are pushed over a Tauri channel; no polling. */
export async function subscribePrintEvents(onEvent: (event: PrintEvent) => void): Promise<void> {
  const channel = new Channel<PrintEvent>();
  channel.onmessage = onEvent;
  await invoke("subscribe_print_events", { onEvent: channel });
}

export interface PrintViewState {
  /** Newest first. */
  jobs: PrintJob[];
  statuses: Record<string, PrinterStatus>;
}

export function applyPrintEvent(state: PrintViewState, event: PrintEvent): PrintViewState {
  if (event.type === "printer") {
    return { ...state, statuses: { ...state.statuses, [event.printer]: event.status } };
  }
  const exists = state.jobs.some((j) => j.id === event.job.id);
  const jobs = exists
    ? state.jobs.map((j) => (j.id === event.job.id ? event.job : j))
    : [event.job, ...state.jobs];
  return { ...state, jobs };
}

const STATUS_LABELS: Record<PrinterStatus, string> = {
  ready: "Lista",
  offline: "Desconectada",
  paperOut: "Sin papel",
  paperJam: "Papel atascado",
  doorOpen: "Tapa abierta",
  lowInk: "Poca tinta",
  error: "Error",
  unknown: "Estado desconocido",
};

export const statusLabel = (s: PrinterStatus) => STATUS_LABELS[s];

const STATE_LABELS: Record<JobState, string> = {
  queued: "En cola",
  printing: "Imprimiendo",
  done: "Lista",
  failed: "Falló",
  cancelled: "Cancelada",
};

export const jobStateLabel = (s: JobState) => STATE_LABELS[s];
