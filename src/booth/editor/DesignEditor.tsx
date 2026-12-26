/** Full screen layered editor of one event's print template. */
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import type { EventRecord } from "../../lib/booth/events";
import { VEKO_THEME } from "../../lib/booth/theme";
import { defaultTemplate, MAX_LAYERS, type TemplateDoc } from "../../lib/booth/template";
import * as api from "../../lib/booth/templateApi";
import { templateMessages } from "../../lib/editor/labels";
import { newDesign, newImage, newPhoto, newText } from "../../lib/editor/layers";
import { canRedo, canUndo, editorReducer, initEditor, isDirty } from "../../lib/editor/reducer";
import Pill from "../../ui/Pill";
import Dialog from "./Dialog";
import LayersPanel from "./LayersPanel";
import PropertiesPanel from "./PropertiesPanel";
import Stage from "./Stage";
import Swatches from "./Swatches";
import "./editor.css";

export interface DesignEditorProps {
  t: TFunction;
  event: EventRecord;
  onClose: () => void;
  /** After the stored design changed (saved or reset). */
  onSaved: () => void;
}

const IMAGE_TYPES = ["image/png", "image/jpeg"];
const MAX_IMAGE_MB = 15;
const NUDGE: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

type Load = { status: "loading" } | { status: "error"; message: string } | { status: "ready" };
type Modal = { kind: "leave" } | { kind: "reset" } | { kind: "preview"; url: string | null } | null;

const message = (e: unknown) => String(e instanceof Error ? e.message : e);

/** Where typing or the control's own arrows must win over the editor shortcuts. */
const isField = (el: EventTarget | null) => el instanceof HTMLElement && el.matches("input:not([type=range]), textarea, select");

/** An unsaved default design starts with the event artwork locked, so it does not cover the photos. */
const prepare = ({ doc, saved }: api.EventTemplate): TemplateDoc =>
  saved ? doc : { ...doc, layers: doc.layers.map((l) => (l.type === "design" ? { ...l, locked: true } : l)) };

function useOnline() {
  const [online, setOnline] = useState(() => navigator.onLine);
  useEffect(() => {
    const update = (value: boolean) => () => setOnline(value);
    const on = update(true);
    const off = update(false);
    window.addEventListener("online", on);
    window.addEventListener("offline", off);
    return () => {
      window.removeEventListener("online", on);
      window.removeEventListener("offline", off);
    };
  }, []);
  return online;
}

export function DesignEditor({ t, event, onClose, onSaved }: DesignEditorProps) {
  const [state, dispatch] = useReducer(editorReducer, undefined, () => initEditor(defaultTemplate()));
  const [load, setLoad] = useState<Load>({ status: "loading" });
  const [overlay, setOverlay] = useState<{ url: string | null; status: "loading" | "ok" | "error" }>({ url: null, status: "loading" });
  const [assets, setAssets] = useState<Record<string, string>>({});
  const [modal, setModal] = useState<Modal>(null);
  const [errors, setErrors] = useState<string[]>([]);
  const [busy, setBusy] = useState<"saving" | "importing" | "preview" | "resetting" | null>(null);
  const [savedNotice, setSavedNotice] = useState(false);
  // A parent may rebuild `t` on every render; that must never reload the document.
  const tRef = useRef(t);
  tRef.current = t;
  const requested = useRef(new Set<string>());
  const online = useOnline();
  const eventId = event.id;
  const { doc, selected } = state;
  const dirty = isDirty(state);
  const layer = doc.layers.find((l) => l.id === selected) ?? null;
  const background = doc.layers.find((l) => l.type === "background");

  const colors = useMemo(
    () => [...new Set(["#ffffff", "#16241c", ...(event.theme?.swatches ?? VEKO_THEME.swatches)].map((c) => c.toLowerCase()))],
    [event.theme],
  );

  const fetchTemplate = useCallback(async () => {
    setLoad({ status: "loading" });
    try {
      dispatch({ type: "load", doc: prepare(await api.getEventTemplate(eventId)) });
      setLoad({ status: "ready" });
    } catch (e) {
      setLoad({ status: "error", message: tRef.current("edErrLoad", { msg: message(e) }) });
    }
  }, [eventId]);

  const fetchOverlay = useCallback(async () => {
    setOverlay({ url: null, status: "loading" });
    try {
      setOverlay({ url: await api.getEventOverlay(eventId), status: "ok" });
    } catch {
      setOverlay({ url: null, status: "error" });
    }
  }, [eventId]);

  useEffect(() => {
    void fetchTemplate();
  }, [fetchTemplate]);
  useEffect(() => {
    void fetchOverlay();
  }, [fetchOverlay]);

  // Each imported picture is read once.
  useEffect(() => {
    for (const l of doc.layers) {
      if (l.type !== "image" || requested.current.has(l.assetId)) continue;
      const { assetId } = l;
      requested.current.add(assetId);
      api.getTemplateAsset(assetId).then(
        (url) => setAssets((a) => ({ ...a, [assetId]: url })),
        () => requested.current.delete(assetId),
      );
    }
  }, [doc]);

  const previewUrl = modal?.kind === "preview" ? modal.url : null;
  useEffect(() => {
    if (!previewUrl) return;
    return () => URL.revokeObjectURL(previewUrl);
  }, [previewUrl]);

  useEffect(() => {
    setErrors([]);
  }, [doc]);

  /** True when the design was stored. */
  async function save(): Promise<boolean> {
    const problems = templateMessages(t, doc);
    setErrors(problems);
    setSavedNotice(false);
    if (problems.length) return false;
    setBusy("saving");
    try {
      const stored = await api.saveEventTemplate(eventId, doc);
      dispatch({ type: "saved", sent: doc, doc: stored });
      setSavedNotice(true);
      onSaved();
      return true;
    } catch (e) {
      setErrors([t("edErrSave", { msg: message(e) })]);
      return false;
    } finally {
      setBusy(null);
    }
  }

  async function reset() {
    setModal(null);
    setBusy("resetting");
    try {
      await api.resetEventTemplate(eventId);
      await fetchTemplate();
      onSaved();
    } catch (e) {
      setErrors([t("edErrReset", { msg: message(e) })]);
    } finally {
      setBusy(null);
    }
  }

  async function preview() {
    const problems = templateMessages(t, doc);
    setErrors(problems);
    if (problems.length) return;
    setBusy("preview");
    try {
      const url = URL.createObjectURL(await api.renderEventTemplatePreview(eventId, doc));
      setModal({ kind: "preview", url });
    } catch (e) {
      setErrors([t("edErrPreview", { msg: message(e) })]);
    } finally {
      setBusy(null);
    }
  }

  const importFile = useRef<(file: File, at?: { x: number; y: number }) => Promise<void>>(async () => undefined);
  importFile.current = async (file, at) => {
    if (doc.layers.length >= MAX_LAYERS) return setErrors([t("edErrTooManyLayers", { max: MAX_LAYERS })]);
    if (!IMAGE_TYPES.includes(file.type)) return setErrors([t("edErrImageType")]);
    if (file.size > MAX_IMAGE_MB * 1024 * 1024) return setErrors([t("edErrImageSize", { mb: MAX_IMAGE_MB })]);
    setErrors([]);
    setBusy("importing");
    try {
      const asset = await api.importTemplateImage(eventId, file.name, new Uint8Array(await file.arrayBuffer()));
      dispatch({ type: "add", layer: newImage(crypto.randomUUID(), asset, file.name, at) });
    } catch (e) {
      setErrors([t("edErrImport", { msg: message(e) })]);
    } finally {
      setBusy(null);
    }
  };
  const dropFile = useCallback((file: File, at: { x: number; y: number }) => void importFile.current(file, at), []);

  const keys = useRef<(e: KeyboardEvent) => void>(() => undefined);
  keys.current = (e) => {
    if (load.status !== "ready") return;
    if (modal) {
      if (e.key === "Escape") setModal(null);
      return;
    }
    if (isField(e.target)) return;
    const key = e.key.toLowerCase();
    if ((e.ctrlKey || e.metaKey) && (key === "z" || key === "y")) {
      e.preventDefault();
      dispatch({ type: key === "y" || e.shiftKey ? "redo" : "undo" });
      return;
    }
    if (e.key === "Escape") return dispatch({ type: "select", id: null });
    if (!layer || layer.locked) return;
    if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      dispatch({ type: "delete", id: layer.id });
      return;
    }
    const arrow = NUDGE[e.key];
    if (!arrow || (e.target instanceof HTMLInputElement && e.target.type === "range")) return;
    e.preventDefault();
    const by = e.shiftKey ? 10 : 1;
    dispatch({ type: "patch", id: layer.id, patch: { x: layer.x + arrow[0] * by, y: layer.y + arrow[1] * by }, gesture: `nudge:${layer.id}` });
  };
  useEffect(() => {
    const down = (e: KeyboardEvent) => keys.current(e);
    const up = (e: KeyboardEvent) => {
      if (NUDGE[e.key]) dispatch({ type: "endGesture" });
    };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
    };
  }, []);

  const back = () => (dirty ? setModal({ kind: "leave" }) : onClose());
  const ready = load.status === "ready";
  const full = doc.layers.length >= MAX_LAYERS;

  return (
    <div className="ed" onDragOver={(e) => e.preventDefault()} onDrop={(e) => e.preventDefault()}>
      <header className="ed-head">
        <button type="button" className="ed-btn" onClick={back}>
          {t("edBack")}
        </button>
        <h1>{t("edTitle", { name: event.name })}</h1>
        {ready && (
          <div className="ed-head-actions">
            <button type="button" className="ed-btn" disabled={!canUndo(state)} onClick={() => dispatch({ type: "undo" })}>
              {t("edUndo")}
            </button>
            <button type="button" className="ed-btn" disabled={!canRedo(state)} onClick={() => dispatch({ type: "redo" })}>
              {t("edRedo")}
            </button>
            <button type="button" className="ed-btn" disabled={busy !== null} onClick={() => setModal({ kind: "reset" })}>
              {t("edReset")}
            </button>
            <button type="button" className="ed-btn" disabled={busy !== null} onClick={() => void preview()}>
              {busy === "preview" ? t("edPreviewBusy") : t("edPreview")}
            </button>
            <button type="button" className="ed-btn primary" disabled={busy !== null} onClick={() => void save()}>
              {busy === "saving" ? t("edSaving") : t("edSave")}
            </button>
          </div>
        )}
      </header>

      <div className="ed-messages">
        {!online && <p className="ed-banner">{t("edOffline")}</p>}
        {ready && overlay.status === "error" && (
          <p className="ed-banner">
            <span>{t("edOverlayError")}</span>
            <Pill onClick={() => void fetchOverlay()}>{t("errRetry")}</Pill>
          </p>
        )}
        {ready && overlay.status === "ok" && !overlay.url && <p className="ed-banner">{t("edOverlayMissing")}</p>}
        {errors.length > 0 && (
          <div className="ed-banner error" role="alert">
            {errors.map((m) => (
              <span key={m}>{m}</span>
            ))}
          </div>
        )}
        {savedNotice && !dirty && (
          <p className="ed-banner ok" role="status">
            {t("edSaved")}
          </p>
        )}
      </div>

      {load.status === "loading" && (
        <p className="ed-state" role="status">
          {t("loading")}
        </p>
      )}
      {load.status === "error" && (
        <div className="ed-state">
          <p role="alert">{load.message}</p>
          <Pill variant="solid" onClick={() => void fetchTemplate()}>
            {t("errRetry")}
          </Pill>
        </div>
      )}

      {ready && (
        <div className="ed-body">
          <aside className="ed-tools">
            <h2>{t("edAdd")}</h2>
            <button type="button" className="ed-add" disabled={full} onClick={() => dispatch({ type: "add", layer: newText(crypto.randomUUID(), t("edDefaultText")) })}>
              {t("edAddText")}
            </button>
            <button type="button" className="ed-add" disabled={full} onClick={() => dispatch({ type: "add", layer: newPhoto(crypto.randomUUID(), doc) })}>
              {t("edAddPhoto")}
            </button>
            <label className={`ed-add${full || busy ? " disabled" : ""}`}>
              {busy === "importing" ? t("edImporting") : t("edAddImage")}
              <input
                type="file"
                className="ed-file"
                accept={IMAGE_TYPES.join(",")}
                aria-label={t("edImageFile")}
                disabled={full || busy !== null}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  e.target.value = "";
                  if (file) void importFile.current(file);
                }}
              />
            </label>
            {!doc.layers.some((l) => l.type === "design") && (
              <button type="button" className="ed-add" disabled={full} onClick={() => dispatch({ type: "add", layer: newDesign(crypto.randomUUID()) })}>
                {t("edAddDesign")}
              </button>
            )}
            <h2>{t("edBackground")}</h2>
            <Swatches
              colors={colors}
              value={background?.type === "background" ? background.color : null}
              name={(c) => t("edBackgroundSwatch", { color: c })}
              customLabel={t("edCustomColor")}
              onPick={(color) => dispatch({ type: "background", color })}
              onCustom={(color) => dispatch({ type: "background", color, gesture: "background" })}
              onDone={() => dispatch({ type: "endGesture" })}
            />
          </aside>

          <main className="ed-stage">
            <Stage
              layers={doc.layers}
              selected={selected}
              overlayUrl={overlay.url}
              assets={assets}
              label={t("edStage")}
              dispatch={dispatch}
              onDropFile={dropFile}
            />
            <p className="ed-hint">{t("edHint")}</p>
          </main>

          <aside className="ed-side">
            <LayersPanel t={t} layers={doc.layers} selected={selected} dispatch={dispatch} />
            <PropertiesPanel t={t} doc={doc} layer={layer} colors={colors} dispatch={dispatch} />
          </aside>
        </div>
      )}

      {modal?.kind === "leave" && (
        <Dialog
          title={t("edUnsavedTitle")}
          actions={
            <>
              <Pill variant="solid" onClick={() => setModal(null)}>
                {t("edKeepEditing")}
              </Pill>
              <Pill onClick={onClose}>{t("edDiscard")}</Pill>
              <Pill
                variant="accent"
                disabled={busy !== null}
                onClick={() => {
                  setModal(null);
                  void save().then((ok) => ok && onClose());
                }}
              >
                {t("edSaveAndLeave")}
              </Pill>
            </>
          }
        >
          <p>{t("edUnsavedBody")}</p>
        </Dialog>
      )}
      {modal?.kind === "reset" && (
        <Dialog
          title={t("edResetTitle")}
          actions={
            <>
              <Pill variant="solid" onClick={() => setModal(null)}>
                {t("edCancel")}
              </Pill>
              <Pill variant="accent" onClick={() => void reset()}>
                {t("edResetConfirm")}
              </Pill>
            </>
          }
        >
          <p>{t("edResetBody")}</p>
        </Dialog>
      )}
      {modal?.kind === "preview" && modal.url && (
        <Dialog
          title={t("edPreviewTitle")}
          actions={
            <Pill variant="solid" onClick={() => setModal(null)}>
              {t("edClose")}
            </Pill>
          }
        >
          <img className="ed-preview" src={modal.url} alt={t("edPreviewTitle")} />
        </Dialog>
      )}
    </div>
  );
}
