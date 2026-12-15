import { useCallback, useEffect, useState } from "react";
import { listRecentCompositions } from "./lib/compositor";
import {
  applyPrintEvent,
  cancelPrint,
  enqueuePrint,
  jobStateLabel,
  listPrinters,
  listPrintJobs,
  retryPrint,
  statusLabel,
  subscribePrintEvents,
  type PrinterInfo,
  type PrintViewState,
} from "./lib/printing";

/** Prueba mínima de impresión: elegí impresora, mirá el estado y la cola en vivo. */
export default function PrintTest() {
  const [printers, setPrinters] = useState<PrinterInfo[]>([]);
  const [printer, setPrinter] = useState("");
  const [copies, setCopies] = useState(1);
  const [view, setView] = useState<PrintViewState>({ jobs: [], statuses: {} });
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    void (async () => {
      try {
        // Subscribe first so nothing that happens between the snapshot and the listener is lost.
        await subscribePrintEvents((e) => alive && setView((v) => applyPrintEvent(v, e)));
        const [ps, jobs] = await Promise.all([listPrinters(), listPrintJobs(50)]);
        if (!alive) return;
        setPrinters(ps);
        const def = ps.find((p) => p.is_default) ?? ps[0];
        if (def) setPrinter(def.name);
        setView((v) => ({
          jobs: jobs,
          statuses: { ...Object.fromEntries(ps.map((p) => [p.name, p.status])), ...v.statuses },
        }));
      } catch (e) {
        if (alive) setMessage(String(e));
      }
    })();
    return () => {
      alive = false;
    };
  }, []);

  const status = view.statuses[printer];

  const onPrintLatest = useCallback(async () => {
    setMessage(null);
    try {
      const [latest] = await listRecentCompositions(1);
      if (!latest) throw new Error("Todavía no hay composiciones. Armá una primero.");
      const r = await enqueuePrint({ compositionId: latest.id, printer: printer || undefined, copies });
      if (r.deduplicated) setMessage("Ya estaba en la cola, no se duplicó.");
    } catch (e) {
      setMessage(String(e instanceof Error ? e.message : e));
    }
  }, [printer, copies]);

  const act = (fn: (id: number) => Promise<unknown>, id: number) =>
    fn(id).catch((e) => setMessage(String(e instanceof Error ? e.message : e)));

  return (
    <main>
      <h1>Prueba de impresión</h1>
      <label>
        Impresora:{" "}
        <select value={printer} onChange={(e) => setPrinter(e.target.value)}>
          {printers.map((p) => (
            <option key={p.name} value={p.name}>
              {p.name}
              {p.is_default ? " (predeterminada)" : ""}
            </option>
          ))}
        </select>
      </label>{" "}
      <span data-testid="status-badge">{status ? statusLabel(status) : "—"}</span>{" "}
      <label>
        Copias:{" "}
        <input type="number" min={1} value={copies} onChange={(e) => setCopies(Math.max(1, Number(e.target.value) || 1))} />
      </label>{" "}
      <button onClick={() => void onPrintLatest()} disabled={!printer}>
        Imprimir última composición
      </button>
      {message && <p role="alert">{message}</p>}
      <h2>Cola</h2>
      {view.jobs.length === 0 ? (
        <p>No hay trabajos.</p>
      ) : (
        <ul>
          {view.jobs.map((j) => (
            <li key={j.id}>
              #{j.id} · {j.printer} · {j.copies}x · {jobStateLabel(j.state)}
              {j.attempts > 0 ? ` (intento ${j.attempts})` : ""}
              {j.last_error ? ` · ${j.last_error}` : ""}{" "}
              {j.state === "queued" && <button onClick={() => void act(cancelPrint, j.id)}>Cancelar</button>}
              {(j.state === "failed" || j.state === "cancelled") && (
                <button onClick={() => void act(retryPrint, j.id)}>Reintentar</button>
              )}
            </li>
          ))}
        </ul>
      )}
    </main>
  );
}
