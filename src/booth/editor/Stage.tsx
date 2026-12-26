/**
 * The strip being edited. While a pointer gesture runs, only the DOM of the moving layer is touched
 * (no React state), and the document changes once, on release.
 */
import { memo, useEffect, useRef, useState, type Dispatch, type DragEvent, type PointerEvent } from "react";
import { STRIP_HEIGHT, STRIP_WIDTH, MAX_FONT_SIZE, type Layer } from "../../lib/booth/template";
import { moveBox, resizeBox, round, type Box, type Corner, type Guides } from "../../lib/editor/geometry";
import type { EditorAction } from "../../lib/editor/reducer";
import SamplePhoto from "./SamplePhoto";

/** Screen pixels a pointer travels before a tap becomes a drag. */
const DRAG_THRESHOLD = 3;
/** Screen pixels within which a layer snaps. */
const SNAP = 8;
const FALLBACK_SCALE = 0.5;
const CORNERS: Array<Corner & { name: string }> = [
  { name: "nw", sx: -1, sy: -1 },
  { name: "ne", sx: 1, sy: -1 },
  { name: "sw", sx: -1, sy: 1 },
  { name: "se", sx: 1, sy: 1 },
];

interface Props {
  layers: Layer[];
  selected: string | null;
  overlayUrl: string | null;
  assets: Record<string, string>;
  label: string;
  dispatch: Dispatch<EditorAction>;
  onDropFile: (file: File, at: { x: number; y: number }) => void;
}

interface Result extends Box {
  fontSize?: number;
}

interface Gesture {
  pointerId: number;
  layer: Layer;
  corner: Corner | null;
  startX: number;
  startY: number;
  moved: boolean;
  result: Result;
}

const place = (b: Box) => ({ width: `${b.w}px`, height: `${b.h}px`, transform: `translate(${b.x}px, ${b.y}px) rotate(${b.rotation}deg)` });

const LayerContent = memo(function LayerContent({ layer, overlayUrl, asset }: { layer: Layer; overlayUrl: string | null; asset?: string }) {
  switch (layer.type) {
    case "background":
      return <div className="ed-fill" style={{ background: layer.color }} />;
    case "photo":
      return (
        <div className="ed-fill ed-photo" style={{ borderRadius: layer.radius }}>
          <SamplePhoto photo={layer.photo} />
        </div>
      );
    case "design":
      return overlayUrl ? <img className="ed-fill" src={overlayUrl} alt="" draggable={false} /> : null;
    case "image":
      return asset ? <img className="ed-fill" src={asset} alt="" draggable={false} /> : <div className="ed-fill ed-missing" />;
    case "text":
      return (
        <div className={`ed-fill ed-text ${layer.font}`} style={{ color: layer.color, fontSize: layer.fontSize }}>
          {layer.text}
        </div>
      );
  }
});

/** Scale that fits the whole strip in the available area. */
function useFitScale() {
  const ref = useRef<HTMLDivElement>(null);
  const [scale, setScale] = useState(FALLBACK_SCALE);
  useEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect;
      const next = Math.min(width / STRIP_WIDTH, height / STRIP_HEIGHT);
      if (next > 0) setScale(next);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return { ref, scale };
}

function Stage({ layers, selected, overlayUrl, assets, label, dispatch, onDropFile }: Props) {
  const { ref: fitRef, scale } = useFitScale();
  const nodes = useRef(new Map<string, HTMLDivElement>());
  const frame = useRef<HTMLDivElement>(null);
  const selection = useRef<HTMLDivElement>(null);
  const guideV = useRef<HTMLDivElement>(null);
  const guideH = useRef<HTMLDivElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const current = layers.find((l) => l.id === selected && l.visible) ?? null;

  function paint(id: string, box: Result) {
    const node = nodes.current.get(id);
    const style = place(box);
    if (node) Object.assign(node.style, style);
    if (selection.current) Object.assign(selection.current.style, style);
    const text = node?.querySelector<HTMLElement>(".ed-text");
    if (text && box.fontSize !== undefined) text.style.fontSize = `${box.fontSize}px`;
  }

  function paintGuides(guides: Guides) {
    const show = (el: HTMLDivElement | null, at: number | undefined, side: "left" | "top") => {
      if (!el) return;
      el.style.display = at === undefined ? "none" : "block";
      if (at !== undefined) el.style[side] = `${at}px`;
    };
    show(guideV.current, guides.v[0], "left");
    show(guideH.current, guides.h[0], "top");
  }

  function press(e: PointerEvent, layer: Layer, corner: Corner | null) {
    e.stopPropagation();
    // One gesture at a time: a second finger or button changes nothing.
    if (gesture.current || e.button > 0) return;
    if (!corner) dispatch({ type: "select", id: layer.id });
    e.preventDefault();
    // Leave a focused property field, so the arrows and Delete act on the layer again.
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    frame.current?.setPointerCapture?.(e.pointerId);
    const { x, y, w, h, rotation } = layer;
    gesture.current = { pointerId: e.pointerId, layer, corner, startX: e.clientX, startY: e.clientY, moved: false, result: { x, y, w, h, rotation } };
  }

  function move(e: PointerEvent) {
    const g = gesture.current;
    if (!g || g.pointerId !== e.pointerId) return;
    const sx = e.clientX - g.startX;
    const sy = e.clientY - g.startY;
    if (!g.moved && Math.hypot(sx, sy) <= DRAG_THRESHOLD) return;
    g.moved = true;
    const { layer } = g;
    const dx = sx / scale;
    const dy = sy / scale;
    if (g.corner) {
      const keepAspect = layer.type === "image" || layer.type === "design" || e.shiftKey;
      const next = resizeBox(layer, g.corner, dx, dy, keepAspect);
      g.result = { ...next, rotation: layer.rotation };
      // Text grows with the height of its box, as it prints.
      if (layer.type === "text") g.result.fontSize = Math.min(MAX_FONT_SIZE, Math.max(1, round((layer.fontSize * next.h) / layer.h)));
    } else {
      const next = moveBox(layer, dx, dy, SNAP / scale);
      g.result = { ...g.result, x: next.x, y: next.y };
      paintGuides(next.guides);
    }
    paint(layer.id, g.result);
  }

  function end(e: PointerEvent, cancelled: boolean) {
    const g = gesture.current;
    if (!g || g.pointerId !== e.pointerId) return;
    gesture.current = null;
    paintGuides({ v: [], h: [] });
    if (!g.moved) return;
    if (cancelled) return paint(g.layer.id, { ...g.layer, fontSize: g.layer.type === "text" ? g.layer.fontSize : undefined });
    const { rotation: _rotation, ...patch } = g.result;
    dispatch({ type: "patch", id: g.layer.id, patch });
  }

  function drop(e: DragEvent) {
    e.preventDefault();
    const file = e.dataTransfer.files[0];
    const rect = frame.current?.getBoundingClientRect();
    if (file && rect) onDropFile(file, { x: (e.clientX - rect.left) / scale || STRIP_WIDTH / 2, y: (e.clientY - rect.top) / scale || STRIP_HEIGHT / 2 });
  }

  return (
    <div
      ref={fitRef}
      className="ed-fit"
      data-testid="stage"
      onPointerDown={() => dispatch({ type: "select", id: null })}
      onDragOver={(e) => e.preventDefault()}
      onDrop={drop}
    >
      <div
        ref={frame}
        className="ed-frame"
        role="group"
        aria-label={label}
        style={{ width: STRIP_WIDTH * scale, height: STRIP_HEIGHT * scale }}
        onPointerMove={move}
        onPointerUp={(e) => end(e, false)}
        onPointerCancel={(e) => end(e, true)}
        // Touch captures the layer first; only losing the frame's own capture aborts.
        onLostPointerCapture={(e) => e.target === e.currentTarget && end(e, true)}
      >
        <div className="ed-canvas" style={{ width: STRIP_WIDTH, height: STRIP_HEIGHT, transform: `scale(${scale})`, ["--inv" as string]: 1 / scale }}>
          <div className="ed-clip">
            {layers.map((layer) =>
              layer.visible ? (
                <div
                  key={layer.id}
                  ref={(node) => {
                    if (node) nodes.current.set(layer.id, node);
                    else nodes.current.delete(layer.id);
                  }}
                  data-layer={layer.id}
                  className="ed-layer"
                  style={{ ...place(layer), opacity: layer.opacity, pointerEvents: layer.locked ? "none" : "auto" }}
                  onPointerDown={(e) => press(e, layer, null)}
                >
                  <LayerContent layer={layer} overlayUrl={overlayUrl} asset={layer.type === "image" ? assets[layer.assetId] : undefined} />
                </div>
              ) : null,
            )}
          </div>
          <div ref={guideV} className="ed-guide v" />
          <div ref={guideH} className="ed-guide h" />
          {current && (
            <div key={current.id} ref={selection} className="ed-selection" style={place(current)}>
              {!current.locked &&
                CORNERS.map((c) => (
                  <span key={c.name} data-testid={`handle-${c.name}`} className={`ed-handle ${c.name}`} onPointerDown={(e) => press(e, current, c)} />
                ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

export default memo(Stage);
