import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type { TFunction } from "../../lib/booth/i18n";
import type { EffectiveSettings } from "../../lib/booth/events";
import { listLayouts, type LayoutInfo } from "../../lib/compositor";
import {
  bulkReprint,
  bulkReupload,
  exportSelection,
  hardDelete,
  listGallery,
  manualShoot,
  reprint,
  restore,
  setFavorite,
  softDelete,
  undoDelete,
  UNDO_WINDOW_MS,
} from "../../lib/manual/api";
import { defaultFilters, toGalleryFilter, type ConsoleFilters, type Tri } from "../../lib/manual/filters";
import { initialGallery, reduceGallery, type GalleryItem } from "../../lib/manual/gallery";
import { emptySelection, reduceSelection, selectedList } from "../../lib/manual/selection";
import { actionForKey, SHORTCUTS, type ConsoleAction } from "../../lib/manual/shortcuts";
import LivePreview from "../LivePreview";
import AuditPanel from "./AuditPanel";
import QrPanel from "./QrPanel";
import RecomposePanel from "./RecomposePanel";
import Thumb from "./Thumb";
import "./manual.css";

const PAGE = 60;

type Dialog =
  | { type: "recompose"; item: GalleryItem }
  | { type: "qr"; id: number }
  | { type: "override"; ids: number[]; limit: number; used: number; bulk: boolean }
  | { type: "hard"; ids: number[] }
  | null;

interface Props {
  t: TFunction;
  flow: EffectiveSettings;
  deviceId: string | undefined;
  onClose: () => void;
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Operator console: assisted shoots, an instant gallery of the event, and per-item / bulk actions. */
export default function ManualConsole({ t, flow, deviceId, onClose }: Props) {
  const [layouts, setLayouts] = useState<LayoutInfo[]>([]);
  const [layoutId, setLayoutId] = useState(flow.layoutId);
  const [countdown, setCountdown] = useState(flow.countdownSeconds);
  const [copies, setCopies] = useState(flow.copies);
  const [printAfter, setPrintAfter] = useState(false);
  const [shooting, setShooting] = useState<number | "busy" | null>(null);
  const [filters, setFilters] = useState<ConsoleFilters>(defaultFilters);
  const [reloadKey, setReloadKey] = useState(0);
  const [g, dispatch] = useReducer(reduceGallery, initialGallery);
  const [sel, dispatchSel] = useReducer(reduceSelection, emptySelection);
  const [dialog, setDialog] = useState<Dialog>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [undo, setUndo] = useState<{ ids: number[]; until: number } | null>(null);
  const [auditVersion, setAuditVersion] = useState(0);
  const sentinel = useRef<HTMLDivElement>(null);
  const live = useRef({ g, sel });
  live.current = { g, sel };

  useEffect(() => {
    void listLayouts().then(setLayouts, () => undefined);
  }, []);

  const filterDto = useMemo(
    () => toGalleryFilter(filters, { now: Date.now(), eventId: flow.eventId, tzOffsetMinutes: new Date().getTimezoneOffset() }),
    // `reloadKey` re-evaluates "now" for the time presets as well.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [filters, flow.eventId, reloadKey],
  );

  const loadPage = useCallback(
    (generation: number, cursor: Parameters<typeof listGallery>[1]) => {
      dispatch({ type: "loading" });
      listGallery(filterDto, cursor, PAGE).then(
        (p) => dispatch({ type: "page", generation, items: p.items, next: p.next }),
        (e) => dispatch({ type: "failed", generation, message: String(e) }),
      );
    },
    [filterDto],
  );

  // A new filter (or a reload) restarts the list from the newest item.
  useEffect(() => {
    dispatch({ type: "reset" });
  }, [filterDto]);
  const startedFor = useRef(-1);
  useEffect(() => {
    if (g.items.length === 0 && !g.loading && !g.done && !g.error && startedFor.current !== g.generation) {
      startedFor.current = g.generation;
      loadPage(g.generation, null);
    }
  }, [g, loadPage]);

  // Infinite scroll: the sentinel under the grid asks for the next keyset page when it nears the viewport.
  useEffect(() => {
    const el = sentinel.current;
    if (!el) return;
    const io = new IntersectionObserver(
      (entries) => {
        const { g: cur } = live.current;
        if (entries.some((e) => e.isIntersecting) && !cur.loading && !cur.done && cur.next) loadPage(cur.generation, cur.next);
      },
      { rootMargin: "800px" },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [loadPage, g.items.length]);

  useEffect(() => {
    dispatchSel({ type: "prune", present: g.items.map((i) => i.id) });
  }, [g.items]);

  const reload = useCallback(() => {
    setReloadKey((k) => k + 1);
    dispatch({ type: "reset" });
    setAuditVersion((v) => v + 1);
  }, []);

  const order = useMemo(() => g.items.map((i) => i.id), [g.items]);
  const selected = selectedList(sel);
  const byId = useCallback((id: number) => g.items.find((i) => i.id === id), [g.items]);
  const focus = sel.anchor !== null ? byId(sel.anchor) : undefined;
  const targets = selected.length > 0 ? selected : focus ? [focus.id] : [];
  const layout = layouts.find((l) => l.id === layoutId);
  const say = (m: string) => setMessage(m);

  const run = useCallback(async (fn: () => Promise<void>) => {
    try {
      setMessage(null);
      await fn();
    } catch (e) {
      setMessage(String(e instanceof Error ? e.message : e));
    }
  }, []);

  const shoot = useCallback(() => {
    if (shooting !== null || !layout) return;
    void run(async () => {
      for (let s = countdown; s > 0; s--) {
        setShooting(s);
        await sleep(1000);
      }
      setShooting("busy");
      try {
        const r = await manualShoot({
          layoutId,
          shots: layout.photo_count,
          intervalMs: flow.delayBetweenShotsMs,
          deviceId,
          printCopies: printAfter ? copies : 0,
          printer: flow.printer ?? undefined,
        });
        say(r.print.status === "limitReached" ? t("manualShootLimit") : r.print.status === "failed" ? t("manualShootPrintFailed", { msg: r.print.message }) : t("manualShootDone", { id: r.compositionId }));
        reload();
      } finally {
        setShooting(null);
      }
    });
  }, [shooting, layout, countdown, layoutId, flow.delayBetweenShotsMs, flow.printer, deviceId, printAfter, copies, run, reload, t]);

  const doReprint = useCallback(
    (ids: number[], override: boolean) =>
      run(async () => {
        if (ids.length === 1) {
          const r = await reprint(ids[0], copies, flow.printer ?? undefined, override);
          if (r.status === "needsConfirm") setDialog({ type: "override", ids, limit: r.limit, used: r.used, bulk: false });
          else say(t("manualQueued", { n: copies }));
        } else {
          const r = await bulkReprint(ids, copies, flow.printer ?? undefined, override);
          if (r.needsConfirm.length > 0) setDialog({ type: "override", ids: r.needsConfirm, limit: 0, used: 0, bulk: true });
          say(t("manualBulkResult", { queued: r.queued, confirm: r.needsConfirm.length, failed: r.failed.length }));
        }
        setAuditVersion((v) => v + 1);
      }),
    [run, copies, flow.printer, t],
  );

  const doDelete = useCallback(
    (ids: number[]) =>
      run(async () => {
        if (ids.length === 0) return;
        await softDelete(ids);
        dispatch({ type: "remove", ids });
        setUndo({ ids, until: Date.now() + UNDO_WINDOW_MS });
        setAuditVersion((v) => v + 1);
      }),
    [run],
  );

  // The undo toast disappears with its window.
  useEffect(() => {
    if (!undo) return;
    const id = setTimeout(() => setUndo(null), Math.max(0, undo.until - Date.now()));
    return () => clearTimeout(id);
  }, [undo]);

  const doUndo = useCallback(() => {
    const u = undo;
    if (!u) return;
    setUndo(null);
    void run(async () => {
      await undoDelete(u.ids);
      reload();
    });
  }, [undo, run, reload]);

  const perform = useCallback(
    (action: ConsoleAction) => {
      const ids = targets;
      switch (action) {
        case "shoot":
          return shoot();
        case "reprint":
          return ids.length > 0 ? void doReprint(ids, false) : undefined;
        case "recompose":
          return focus ? setDialog({ type: "recompose", item: focus }) : undefined;
        case "qr":
          return focus ? setDialog({ type: "qr", id: focus.id }) : undefined;
        case "favorite":
          return ids.length > 0
            ? void run(async () => {
                const next = !(focus?.favorite ?? false);
                await setFavorite(ids, next);
                dispatch({ type: "patch", ids, changes: { favorite: next } });
              })
            : undefined;
        case "delete":
          return filters.trash ? (ids.length > 0 ? setDialog({ type: "hard", ids }) : undefined) : void doDelete(ids);
        case "selectAll":
          return dispatchSel({ type: "all", order });
        case "undo":
          return doUndo();
        case "clear":
          return dialog ? setDialog(null) : dispatchSel({ type: "clear" });
      }
    },
    [targets, focus, shoot, doReprint, doDelete, doUndo, run, filters.trash, order, dialog],
  );

  const performRef = useRef(perform);
  performRef.current = perform;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      const typing = tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA";
      // A focused button handles Space/Enter itself; the global shortcut would fire twice.
      if (tag === "BUTTON" && (e.key === " " || e.key === "Enter")) return;
      const action = actionForKey({ key: e.key, ctrlKey: e.ctrlKey, shiftKey: e.shiftKey, altKey: e.altKey, metaKey: e.metaKey, typing });
      if (!action) return;
      if (dialog && action !== "clear") return;
      e.preventDefault();
      performRef.current(action);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dialog]);

  const setTri = (key: "printed" | "uploaded") => (e: React.ChangeEvent<HTMLSelectElement>) => setFilters({ ...filters, [key]: e.target.value as Tri });
  const triOptions = (
    <>
      <option value="any">{t("manualAny")}</option>
      <option value="yes">{t("manualYes")}</option>
      <option value="no">{t("manualNo")}</option>
    </>
  );

  const click = (e: React.MouseEvent, item: GalleryItem) => {
    if (e.shiftKey) dispatchSel({ type: "range", id: item.id, order });
    else if (e.ctrlKey || e.metaKey) dispatchSel({ type: "toggle", id: item.id });
    else dispatchSel({ type: "click", id: item.id });
  };

  return (
    <main className="man">
      <header className="man-head">
        <h1>{t("manualTitle")}</h1>
        <span className="man-hints" aria-label={t("manualShortcuts")}>
          {SHORTCUTS.map((s) => (
            <kbd key={s.action} title={s.action}>
              {s.label}
            </kbd>
          ))}
        </span>
        <button type="button" className="btn btn-secondary" onClick={onClose}>
          {t("manualBack")}
        </button>
      </header>

      <section className="man-cam">
        <div className="man-preview">
          <LivePreview deviceId={deviceId} width={flow.cameraWidth} height={flow.cameraHeight} mirror={flow.mirrorPreview} active onStatus={() => undefined} />
          {typeof shooting === "number" && <div className="man-count">{shooting}</div>}
        </div>
        <button type="button" className="btn btn-primary man-shoot" disabled={shooting !== null || !deviceId} onClick={shoot}>
          {shooting === null ? `${t("manualShoot")} (Space)` : t("manualShooting")}
        </button>
        {!deviceId && <p className="notice">{t("manualNoCamera")}</p>}
        <div className="man-fields">
          <label>
            {t("manualLayout")}
            <select value={layoutId} onChange={(e) => setLayoutId(e.target.value)}>
              {layouts.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            {t("manualCountdown")}
            <input type="number" min={0} max={10} value={countdown} onChange={(e) => setCountdown(Math.max(0, Math.min(10, Number(e.target.value) || 0)))} />
          </label>
          <label>
            {t("manualCopies")}
            <input type="number" min={1} max={20} value={copies} onChange={(e) => setCopies(Math.max(1, Math.min(20, Number(e.target.value) || 1)))} />
          </label>
          <label>
            <input type="checkbox" checked={printAfter} onChange={(e) => setPrintAfter(e.target.checked)} /> {t("manualPrintAfter")}
          </label>
        </div>
        {message && <p className="notice" role="status">{message}</p>}
      </section>

      <section className="man-gallery">
        <div className="man-filters">
          <label>
            {t("manualRange")}
            <select value={filters.range} onChange={(e) => setFilters({ ...filters, range: e.target.value as ConsoleFilters["range"] })}>
              <option value="all">{t("manualRangeAll")}</option>
              <option value="hour">{t("manualRangeHour")}</option>
              <option value="today">{t("manualRangeToday")}</option>
            </select>
          </label>
          <label>
            {t("manualSource")}
            <select value={filters.source} onChange={(e) => setFilters({ ...filters, source: e.target.value as ConsoleFilters["source"] })}>
              <option value="">{t("manualAny")}</option>
              <option value="guest">{t("manualSourceGuest")}</option>
              <option value="manual">{t("manualSourceManual")}</option>
            </select>
          </label>
          <label>
            {t("manualPrinted")}
            <select value={filters.printed} onChange={setTri("printed")}>{triOptions}</select>
          </label>
          <label>
            {t("manualUploaded")}
            <select value={filters.uploaded} onChange={setTri("uploaded")}>{triOptions}</select>
          </label>
          <label>
            <input type="checkbox" checked={filters.failed === "yes"} onChange={(e) => setFilters({ ...filters, failed: e.target.checked ? "yes" : "any" })} /> {t("manualFailed")}
          </label>
          <label>
            <input type="checkbox" checked={filters.favorite} onChange={(e) => setFilters({ ...filters, favorite: e.target.checked })} /> {t("manualFavorites")}
          </label>
          <label>
            <input type="checkbox" checked={filters.trash} onChange={(e) => setFilters({ ...filters, trash: e.target.checked })} /> {t("manualTrash")}
          </label>
        </div>

        <div className="man-bar">
          <span>{t("manualSelected", { n: selected.length })}</span>
          <button type="button" className="btn btn-secondary" onClick={() => dispatchSel({ type: "all", order })}>{t("manualSelectAll")}</button>
          <button type="button" className="btn btn-secondary" onClick={() => dispatchSel({ type: "clear" })} disabled={selected.length === 0}>{t("manualClear")}</button>
          {selected.length > 1 && (
            <>
              <button type="button" className="btn btn-secondary" onClick={() => void run(async () => say(t("manualReuploaded", { n: await bulkReupload(selected) })))}>{t("manualReupload")}</button>
              <button type="button" className="btn btn-secondary" onClick={() => void run(async () => {
                const r = await exportSelection(selected);
                say(t("manualExported", { n: r.copied, dir: r.dir }));
                await revealItemInDir(r.dir).catch(() => undefined);
              })}>{t("manualExport")}</button>
            </>
          )}
        </div>

        {g.items.length === 0 && !g.loading && !g.error && <p>{t("manualEmpty")}</p>}
        {g.error && (
          <p className="api-error" role="alert">
            {g.error} <button type="button" className="btn btn-secondary" onClick={() => dispatch({ type: "reset" })}>{t("manualRetry")}</button>
          </p>
        )}
        <div className="man-grid" role="listbox" aria-multiselectable="true">
          {g.items.map((item) => (
            <div
              key={item.id}
              role="option"
              aria-selected={sel.ids.has(item.id)}
              tabIndex={0}
              className={`man-card${sel.ids.has(item.id) ? " man-selected" : ""}`}
              onClick={(e) => click(e, item)}
            >
              <Thumb path={item.previewPath} alt={`#${item.id}`} />
              <div className="man-badges">
                {item.favorite && <span title={t("manualFavorite")}>★</span>}
                {item.version > 1 && <span>{t("manualVersionN", { n: item.version })}</span>}
                {item.printedCopies > 0 && <span>{t("manualPrintedBadge", { n: item.printedCopies })}</span>}
                {item.uploadState === "done" && <span>{t("manualUploadDone")}</span>}
                {item.hasFailure && <span className="man-bad">{t("manualFailedBadge")}</span>}
              </div>
            </div>
          ))}
        </div>
        <div ref={sentinel} className="man-sentinel">{g.loading ? t("manualLoading") : ""}</div>
      </section>

      <aside className="man-side">
        <h2>{focus ? `#${focus.id}` : t("manualGallery")}</h2>
        <div className="man-actions">
          <button type="button" className="btn btn-primary" disabled={targets.length === 0} onClick={() => void doReprint(targets, false)}>{t("manualReprint")} (P)</button>
          <button type="button" className="btn btn-secondary" disabled={!focus} onClick={() => perform("recompose")}>{t("manualRecompose")} (R)</button>
          <button type="button" className="btn btn-secondary" disabled={!focus} onClick={() => perform("qr")}>{t("manualQr")} (Q)</button>
          <button type="button" className="btn btn-secondary" disabled={targets.length === 0} onClick={() => perform("favorite")}>{focus?.favorite ? t("manualUnfavorite") : t("manualFavorite")} (F)</button>
          {filters.trash ? (
            <>
              <button type="button" className="btn btn-secondary" disabled={targets.length === 0} onClick={() => void run(async () => { await restore(targets); reload(); })}>{t("manualRestore")}</button>
              <button type="button" className="btn btn-secondary" disabled={targets.length === 0} onClick={() => setDialog({ type: "hard", ids: targets })}>{t("manualDeleteForever")}</button>
            </>
          ) : (
            <button type="button" className="btn btn-secondary" disabled={targets.length === 0} onClick={() => void doDelete(targets)}>{t("manualDelete")} (Del)</button>
          )}
          <button type="button" className="btn btn-secondary" disabled={!focus} onClick={() => focus && void navigator.clipboard.writeText(focus.path)}>{t("manualCopyPath")}</button>
          <button type="button" className="btn btn-secondary" disabled={!focus} onClick={() => focus && void revealItemInDir(focus.path).catch(() => undefined)}>{t("manualOpenFolder")}</button>
        </div>
        <AuditPanel t={t} eventId={flow.eventId} version={auditVersion} />
      </aside>

      {undo && (
        <div className="man-toast" role="status">
          {t("manualDeletedToast", { n: undo.ids.length })}
          <button type="button" className="btn btn-secondary" onClick={doUndo}>{t("manualUndo")} (Ctrl+Z)</button>
        </div>
      )}

      {dialog?.type === "recompose" && (
        <RecomposePanel t={t} item={dialog.item} layouts={layouts} deviceId={deviceId} onClose={() => setDialog(null)} onDone={() => { setDialog(null); reload(); }} />
      )}
      {dialog?.type === "qr" && <QrPanel t={t} compositionId={dialog.id} onClose={() => setDialog(null)} />}
      {dialog?.type === "override" && (
        <div className="man-dialog" role="alertdialog" aria-modal="true">
          <div className="man-dialog-box">
            <h2>{t("manualOverrideTitle")}</h2>
            {!dialog.bulk && <p>{t("manualOverrideBody", { limit: dialog.limit, used: dialog.used })}</p>}
            <div className="settings-actions">
              <button type="button" className="btn btn-primary" autoFocus onClick={() => { const ids = dialog.ids; setDialog(null); void doReprint(ids, true); }}>{t("manualOverrideYes")}</button>
              <button type="button" className="btn btn-secondary" onClick={() => setDialog(null)}>{t("manualCancel")}</button>
            </div>
          </div>
        </div>
      )}
      {dialog?.type === "hard" && (
        <div className="man-dialog" role="alertdialog" aria-modal="true">
          <div className="man-dialog-box">
            <h2>{t("manualDeleteForever")}</h2>
            <p>{t("manualHardBody", { n: dialog.ids.length })}</p>
            <div className="settings-actions">
              <button type="button" className="btn btn-primary" onClick={() => { const ids = dialog.ids; setDialog(null); void run(async () => { await hardDelete(ids); reload(); }); }}>{t("manualConfirm")}</button>
              <button type="button" className="btn btn-secondary" autoFocus onClick={() => setDialog(null)}>{t("manualCancel")}</button>
            </div>
          </div>
        </div>
      )}
    </main>
  );
}
