/** Factories for new layers. */
import { MAX_PHOTOS, STRIP_HEIGHT, STRIP_WIDTH, type Layer, type TemplateDoc } from "../booth/template";

type Base = Pick<Layer, "id" | "name" | "x" | "y" | "w" | "h">;
const base = (b: Base) => ({ ...b, rotation: 0, opacity: 1, visible: true, locked: false });
const centered = (w: number, h: number) => ({ x: Math.round((STRIP_WIDTH - w) / 2), y: Math.round((STRIP_HEIGHT - h) / 2), w, h });

/** Lowest photo number not on the strip yet; the last one when all are used. */
export function nextPhoto(doc: TemplateDoc): number {
  const used = new Set(doc.layers.flatMap((l) => (l.type === "photo" ? [l.photo] : [])));
  for (let i = 0; i < MAX_PHOTOS; i++) if (!used.has(i)) return i;
  return MAX_PHOTOS - 1;
}

export function newText(id: string, text: string, color = "#16241c"): Layer {
  return { ...base({ id, name: "Text", ...centered(480, 80), y: 40 }), type: "text", text, font: "anton", fontSize: 56, color };
}

export function newPhoto(id: string, doc: TemplateDoc): Layer {
  const photo = nextPhoto(doc);
  return { ...base({ id, name: `Photo ${photo + 1}`, ...centered(480, 360) }), type: "photo", photo, radius: 0 };
}

const IMAGE_MAX_SIDE = 320;

/** An imported picture, scaled down to fit and centered on `at` (canvas center by default). */
export function newImage(id: string, asset: { assetId: string; width: number; height: number }, name: string, at?: { x: number; y: number }): Layer {
  const s = Math.min(1, IMAGE_MAX_SIDE / Math.max(asset.width, asset.height, 1));
  const w = Math.max(1, Math.round(asset.width * s));
  const h = Math.max(1, Math.round(asset.height * s));
  const box = at ? { x: Math.round(at.x - w / 2), y: Math.round(at.y - h / 2), w, h } : centered(w, h);
  return { ...base({ id, name: [...name].slice(0, 80).join(""), ...box }), type: "image", assetId: asset.assetId };
}

export function newDesign(id: string): Layer {
  return { ...base({ id, name: "Design", x: 0, y: 0, w: STRIP_WIDTH, h: STRIP_HEIGHT }), locked: true, type: "design" };
}

export function duplicateLayer(doc: TemplateDoc, source: Layer, id: string): Layer {
  const copy = { ...source, id, x: source.x + 24, y: source.y + 24, locked: false };
  return copy.type === "photo" ? { ...copy, photo: nextPhoto(doc) } : copy;
}
