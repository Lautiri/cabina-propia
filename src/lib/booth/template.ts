/** Editable print template. Mirrors `src-tauri/src/compositor/template.rs`; both load `fixtures/template-contract.json`. */

export const TEMPLATE_VERSION = 1;
/** Size of one strip in pixels; the printed sheet holds two side by side. */
export const STRIP_WIDTH = 600;
export const STRIP_HEIGHT = 1800;
export const MAX_LAYERS = 60;
export const MAX_PHOTOS = 8;
export const MAX_EXTENT = 20_000;
export const MAX_LAYER_NAME_CHARS = 80;
export const MAX_LAYER_TEXT_CHARS = 200;
export const MAX_FONT_SIZE = 1_000;

export type TemplateFont = "anton" | "jakarta";

export interface LayerBase {
  id: string;
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Degrees around the center, -180..180. */
  rotation: number;
  opacity: number;
  visible: boolean;
  locked: boolean;
}

export type Layer = LayerBase &
  (
    | { type: "background"; color: string }
    /** `photo` is the 0-based index of the session photo. */
    | { type: "photo"; photo: number; radius: number }
    /** The event design overlay, stretched to the layer box. */
    | { type: "design" }
    | { type: "image"; assetId: string }
    | { type: "text"; text: string; font: TemplateFont; fontSize: number; color: string }
  );
export type LayerType = Layer["type"];

export interface TemplateDoc {
  version: 1;
  width: 600;
  height: 1800;
  duplicate2up: true;
  /** Bottom to top. */
  layers: Layer[];
}

export interface TemplateIssue {
  /** `version`, `layers`, `layers.<id>.<property>`, or `doc` for a malformed document. */
  field: string;
  message: string;
}

const HEX = /^#[0-9a-fA-F]{6}$/;

type Rec = Record<string, unknown>;
const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown) => typeof v === "string";
const num = (v: unknown) => typeof v === "number" && Number.isFinite(v);
const bool = (v: unknown) => typeof v === "boolean";
const uint = (v: unknown) => Number.isInteger(v) && (v as number) >= 0;

const BASE_SHAPE = { id: str, name: str, x: num, y: num, w: num, h: num, rotation: num, opacity: num, visible: bool, locked: bool };
const KIND_SHAPE: Record<LayerType, Record<string, (v: unknown) => boolean>> = {
  background: { color: str },
  photo: { photo: uint, radius: num },
  design: {},
  image: { assetId: str },
  text: { text: str, font: (v) => v === "anton" || v === "jakarta", fontSize: num, color: str },
};

const matches = (v: Rec, shape: Record<string, (x: unknown) => boolean>) => Object.entries(shape).every(([k, ok]) => ok(v[k]));

function hasShape(v: unknown): v is TemplateDoc {
  if (!isRec(v) || !uint(v.version) || !uint(v.width) || !uint(v.height) || !bool(v.duplicate2up) || !Array.isArray(v.layers)) return false;
  return v.layers.every(
    (l) => isRec(l) && str(l.type) && Object.keys(KIND_SHAPE).includes(l.type as string) && matches(l, BASE_SHAPE) && matches(l, KIND_SHAPE[l.type as LayerType]),
  );
}

/** Empty when the document is valid. */
export function validateTemplate(input: unknown): TemplateIssue[] {
  if (!hasShape(input)) return [{ field: "doc", message: "malformed template" }];
  const issues: TemplateIssue[] = [];
  const bad = (field: string, message: string) => issues.push({ field, message });
  if (input.version !== TEMPLATE_VERSION) bad("version", "unsupported version");
  if (input.width !== STRIP_WIDTH) bad("width", "must be 600");
  if (input.height !== STRIP_HEIGHT) bad("height", "must be 1800");
  if (input.duplicate2up !== true) bad("duplicate2up", "must be true");
  if (input.layers.length > MAX_LAYERS) bad("layers", "too many layers");
  const ids = new Set<string>();
  const photos = new Set<number>();
  input.layers.forEach((l, i) => {
    if (l.id === "") bad(`layers.${i}.id`, "is required");
    else if (ids.has(l.id)) bad(`layers.${l.id}.id`, "is repeated");
    ids.add(l.id);
    const check = (ok: boolean, property: string, message: string) => {
      if (!ok) bad(`layers.${l.id}.${property}`, message);
    };
    const within = (v: number, min: number, max: number) => v >= min && v <= max;
    check([...l.name].length <= MAX_LAYER_NAME_CHARS, "name", "too long");
    check(within(l.x, -MAX_EXTENT, MAX_EXTENT), "x", "out of range");
    check(within(l.y, -MAX_EXTENT, MAX_EXTENT), "y", "out of range");
    check(l.w > 0 && l.w <= MAX_EXTENT, "w", "must be positive");
    check(l.h > 0 && l.h <= MAX_EXTENT, "h", "must be positive");
    check(within(l.rotation, -180, 180), "rotation", "must be between -180 and 180");
    check(within(l.opacity, 0, 1), "opacity", "must be between 0 and 1");
    switch (l.type) {
      case "background":
        check(HEX.test(l.color), "color", "must be #rrggbb");
        break;
      case "photo":
        check(l.photo < MAX_PHOTOS, "photo", "must be between 0 and 7");
        check(within(l.radius, 0, MAX_EXTENT), "radius", "must not be negative");
        if (l.visible && l.photo < MAX_PHOTOS) photos.add(l.photo);
        break;
      case "image":
        check(l.assetId !== "", "assetId", "is required");
        break;
      case "text":
        check([...l.text].length <= MAX_LAYER_TEXT_CHARS, "text", "too long");
        check(within(l.fontSize, 1, MAX_FONT_SIZE), "fontSize", "must be between 1 and 1000");
        check(HEX.test(l.color), "color", "must be #rrggbb");
        break;
    }
  });
  if (photos.size === 0) bad("layers", "needs a visible photo layer");
  else if (Math.max(...photos) !== photos.size - 1) bad("layers", "photo indexes must be contiguous from 0");
  return issues;
}

const box = (id: string, name: string, x: number, y: number, w: number, h: number, locked = false): LayerBase => ({
  id,
  name,
  x,
  y,
  w,
  h,
  rotation: 0,
  opacity: 1,
  visible: true,
  locked,
});

/** White background, the photo slots of the left strip of the 10X15-1 layout, and the event design on top. */
export function defaultTemplate(): TemplateDoc {
  return {
    version: TEMPLATE_VERSION,
    width: STRIP_WIDTH,
    height: STRIP_HEIGHT,
    duplicate2up: true,
    layers: [
      { ...box("background", "Background", 0, 0, STRIP_WIDTH, STRIP_HEIGHT, true), type: "background", color: "#ffffff" },
      ...[75, 494, 913].map((y, i): Layer => ({ ...box(`photo-${i + 1}`, `Photo ${i + 1}`, 45, y, 541, 406), type: "photo", photo: i, radius: 0 })),
      { ...box("design", "Design", 0, 0, STRIP_WIDTH, STRIP_HEIGHT), type: "design" },
    ],
  };
}
