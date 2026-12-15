import { beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, FakeChannel } = vi.hoisted(() => {
  class FakeChannel<T> {
    onmessage: ((data: T) => void) | undefined;
  }
  return { invoke: vi.fn(), FakeChannel };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: FakeChannel }));

import {
  applyPrintEvent,
  cancelPrint,
  enqueuePrint,
  listPrinters,
  listPrintJobs,
  printerStatus,
  retryPrint,
  statusLabel,
  subscribePrintEvents,
  type PrintJob,
  type PrintViewState,
} from "./printing";

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(undefined);
});

const job = (id: number, state: PrintJob["state"] = "queued"): PrintJob => ({
  id,
  composition_id: 1,
  printer: "P",
  copies: 1,
  state,
  attempts: 0,
  last_error: null,
  next_attempt_at: null,
  enqueued_at: 0,
  created_at: "",
  updated_at: "",
});

describe("printing api", () => {
  it("maps commands and arguments", async () => {
    await listPrinters();
    expect(invoke).toHaveBeenLastCalledWith("list_printers");
    await printerStatus("P");
    expect(invoke).toHaveBeenLastCalledWith("printer_status", { name: "P" });
    await enqueuePrint({ compositionId: 7, printer: "P", copies: 2 });
    expect(invoke).toHaveBeenLastCalledWith("enqueue_print", { compositionId: 7, printer: "P", copies: 2 });
    await cancelPrint(3);
    expect(invoke).toHaveBeenLastCalledWith("cancel_print", { jobId: 3 });
    await retryPrint(3);
    expect(invoke).toHaveBeenLastCalledWith("retry_print", { jobId: 3 });
    await listPrintJobs(20);
    expect(invoke).toHaveBeenLastCalledWith("list_print_jobs", { limit: 20 });
  });

  it("subscribes with a channel and forwards events", async () => {
    const seen: unknown[] = [];
    await subscribePrintEvents((e) => seen.push(e));
    const [cmd, args] = invoke.mock.calls[0];
    expect(cmd).toBe("subscribe_print_events");
    args.onEvent.onmessage({ type: "printer", printer: "P", status: "ready" });
    expect(seen).toEqual([{ type: "printer", printer: "P", status: "ready" }]);
  });
});

describe("applyPrintEvent", () => {
  const empty: PrintViewState = { jobs: [], statuses: {} };

  it("inserts new jobs newest first and updates existing ones in place", () => {
    let s = applyPrintEvent(empty, { type: "job", job: job(1) });
    s = applyPrintEvent(s, { type: "job", job: job(2) });
    expect(s.jobs.map((j) => j.id)).toEqual([2, 1]);
    s = applyPrintEvent(s, { type: "job", job: job(1, "done") });
    expect(s.jobs.map((j) => [j.id, j.state])).toEqual([[2, "queued"], [1, "done"]]);
  });

  it("records printer status without touching jobs", () => {
    const s = applyPrintEvent({ jobs: [job(1)], statuses: {} }, { type: "printer", printer: "P", status: "paperOut" });
    expect(s.statuses).toEqual({ P: "paperOut" });
    expect(s.jobs).toHaveLength(1);
  });
});

describe("statusLabel", () => {
  it("uses Spanish voseo-friendly labels", () => {
    expect(statusLabel("paperOut")).toBe("Sin papel");
    expect(statusLabel("ready")).toBe("Lista");
    expect(statusLabel("offline")).toBe("Desconectada");
  });
});
