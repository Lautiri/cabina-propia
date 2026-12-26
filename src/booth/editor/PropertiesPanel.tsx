import { memo, type Dispatch, type ReactNode } from "react";
import type { TFunction, TKey } from "../../lib/booth/i18n";
import { MAX_FONT_SIZE, MAX_LAYER_TEXT_CHARS, MAX_LAYERS, MAX_PHOTOS, STRIP_WIDTH, type Layer, type TemplateDoc } from "../../lib/booth/template";
import { align, scaleBox, type Alignment } from "../../lib/editor/geometry";
import { layerLabel } from "../../lib/editor/labels";
import { duplicateLayer } from "../../lib/editor/layers";
import type { EditorAction, LayerPatch } from "../../lib/editor/reducer";
import Swatches from "./Swatches";

const ALIGNMENTS: Array<[Alignment, TKey, string]> = [
  ["left", "edAlignLeft", "M4 3v18 M8 7h12v4H8z M8 14h8v4H8z"],
  ["centerX", "edAlignCenterX", "M12 3v18 M5 7h14v4H5z M7 14h10v4H7z"],
  ["right", "edAlignRight", "M20 3v18 M4 7h12v4H4z M8 14h8v4H8z"],
  ["top", "edAlignTop", "M3 4h18 M7 8v12h4V8z M14 8v8h4V8z"],
  ["centerY", "edAlignCenterY", "M3 12h18 M7 5v14h4V5z M14 7v10h4V7z"],
  ["bottom", "edAlignBottom", "M3 20h18 M7 4v12h4V4z M14 8v8h4V8z"],
];
const SIZE_STEP = 2;
const FONT_STEP = 4;

interface Props {
  t: TFunction;
  doc: TemplateDoc;
  layer: Layer | null;
  colors: string[];
  dispatch: Dispatch<EditorAction>;
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="ed-row">
      <span className="ed-row-label">{label}</span>
      {children}
    </div>
  );
}

function Stepper({ t, label, value, disabled, onStep }: { t: TFunction; label: string; value: string; disabled: boolean; onStep: (by: 1 | -1) => void }) {
  return (
    <Row label={label}>
      <span className="ed-stepper">
        <button type="button" disabled={disabled} aria-label={t("edLess", { name: label })} onClick={() => onStep(-1)}>
          −
        </button>
        <output>{value}</output>
        <button type="button" disabled={disabled} aria-label={t("edMore", { name: label })} onClick={() => onStep(1)}>
          +
        </button>
      </span>
    </Row>
  );
}

function PropertiesPanel({ t, doc, layer, colors, dispatch }: Props) {
  if (!layer) {
    return (
      <section className="ed-card">
        <h2>{t("edProperties")}</h2>
        <p className="ed-muted">{t("edNoSelection")}</p>
      </section>
    );
  }

  const { id, locked } = layer;
  const patch = (p: LayerPatch, gesture?: string) => dispatch({ type: "patch", id, patch: p, gesture: gesture && `${gesture}:${id}` });
  const done = () => dispatch({ type: "endGesture" });
  const slider = (label: string, key: string, value: number, min: number, max: number, unit: string, apply: (v: number) => LayerPatch) => (
    <Row label={label}>
      <input
        type="range"
        aria-label={label}
        min={min}
        max={max}
        value={value}
        disabled={locked && key !== "opacity"}
        onChange={(e) => patch(apply(Number(e.target.value)), key)}
        onPointerUp={done}
        onKeyUp={done}
        onBlur={done}
      />
      <output>
        {value}
        {unit}
      </output>
    </Row>
  );
  const color = (value: string) => (
    <div className="ed-block">
      <span className="ed-row-label">{t("edColor")}</span>
      <Swatches
        colors={colors}
        value={value}
        name={(c) => t("edColorSwatch", { color: c })}
        customLabel={t("edCustomColor")}
        onPick={(c) => patch({ color: c })}
        onCustom={(c) => patch({ color: c }, "color")}
        onDone={done}
      />
    </div>
  );
  const background = layer.type === "background";
  const percent = Math.round((layer.w / STRIP_WIDTH) * 100);

  return (
    <section className="ed-card">
      <h2>{layerLabel(t, layer)}</h2>
      {locked && !background && <p className="ed-muted">{t("edLockedHint")}</p>}

      {layer.type === "text" && (
        <>
          <label className="ed-block">
            <span className="ed-row-label">{t("edTextValue")}</span>
            <input
              type="text"
              className="ui-field"
              maxLength={MAX_LAYER_TEXT_CHARS}
              value={layer.text}
              onChange={(e) => patch({ text: e.target.value }, "text")}
              onBlur={done}
            />
          </label>
          <Row label={t("edFont")}>
            <span className="ed-segmented">
              {(["anton", "jakarta"] as const).map((f) => (
                <button key={f} type="button" className={f} aria-pressed={layer.font === f} onClick={() => patch({ font: f })}>
                  {f === "anton" ? "Anton" : "Jakarta"}
                </button>
              ))}
            </span>
          </Row>
          <Stepper
            t={t}
            label={t("edFontSize")}
            value={String(Math.round(layer.fontSize))}
            disabled={locked}
            onStep={(by) => patch({ fontSize: Math.min(MAX_FONT_SIZE, Math.max(8, Math.round(layer.fontSize) + by * FONT_STEP)) })}
          />
          {color(layer.color)}
        </>
      )}

      {layer.type === "photo" && (
        <>
          <Stepper
            t={t}
            label={t("edPhotoNumber")}
            value={String(layer.photo + 1)}
            disabled={false}
            onStep={(by) => patch({ photo: Math.min(MAX_PHOTOS - 1, Math.max(0, layer.photo + by)) })}
          />
          {slider(t("edRadius"), "radius", Math.round(layer.radius), 0, Math.round(Math.min(layer.w, layer.h) / 2), "", (v) => ({ radius: v }))}
        </>
      )}

      {background && color(layer.color)}

      {!background && (
        <>
          {layer.type !== "text" && (
            <Stepper t={t} label={t("edSize")} value={`${percent}%`} disabled={locked} onStep={(by) => patch(scaleBox(layer, Math.max(1, percent + by * SIZE_STEP) / percent))} />
          )}
          {slider(t("edRotation"), "rotation", Math.round(layer.rotation), -180, 180, "°", (v) => ({ rotation: v }))}
          {slider(t("edOpacity"), "opacity", Math.round(layer.opacity * 100), 0, 100, "%", (v) => ({ opacity: v / 100 }))}
          <div className="ed-aligns">
            {ALIGNMENTS.map(([to, key, d]) => (
              <button key={to} type="button" className="ed-icon" disabled={locked} aria-label={t(key)} title={t(key)} onClick={() => patch(align(layer, to))}>
                <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                  <path d={d} />
                </svg>
              </button>
            ))}
          </div>
        </>
      )}

      <div className="ed-actions">
        <button type="button" onClick={() => dispatch({ type: "reorder", id, by: 1 })}>
          {t("edForward")}
        </button>
        <button type="button" onClick={() => dispatch({ type: "reorder", id, by: -1 })}>
          {t("edBackward")}
        </button>
        {!background && (
          <>
            <button type="button" disabled={locked} onClick={() => patch(align(layer, "center"))}>
              {t("edAlignCenter")}
            </button>
            <button
              type="button"
              disabled={doc.layers.length >= MAX_LAYERS}
              onClick={() => dispatch({ type: "add", layer: duplicateLayer(doc, layer, crypto.randomUUID()), above: id })}
            >
              {t("edDuplicate")}
            </button>
          </>
        )}
        <button type="button" disabled={locked} onClick={() => dispatch({ type: "delete", id })}>
          {t("edDelete")}
        </button>
      </div>
    </section>
  );
}

export default memo(PropertiesPanel);
