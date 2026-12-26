/** Pure layer geometry in template pixels. Rotation is in degrees around the box center. */
import { STRIP_HEIGHT, STRIP_WIDTH } from "../booth/template";

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
  rotation: number;
}
/** Which corner of the box: -1 is left/top, 1 is right/bottom. */
export interface Corner {
  sx: -1 | 1;
  sy: -1 | 1;
}
export interface Guides {
  /** x positions of vertical lines. */
  v: number[];
  /** y positions of horizontal lines. */
  h: number[];
}
export type Alignment = "left" | "centerX" | "right" | "top" | "centerY" | "bottom" | "center";

export const MIN_SIDE = 20;

export const round = (v: number) => Math.round(v * 100) / 100 || 0;

/** Sine and cosine of the box rotation. */
function axes(rotation: number) {
  const a = (rotation * Math.PI) / 180;
  return { cos: Math.cos(a), sin: Math.sin(a) };
}

/** Axis aligned bounding box of the rotated box. */
export function bounds(b: Box) {
  const { cos, sin } = axes(b.rotation);
  const w = Math.abs(b.w * cos) + Math.abs(b.h * sin);
  const h = Math.abs(b.w * sin) + Math.abs(b.h * cos);
  const cx = b.x + b.w / 2;
  const cy = b.y + b.h / 2;
  return { left: cx - w / 2, top: cy - h / 2, right: cx + w / 2, bottom: cy + h / 2, cx, cy };
}

/** Nearest snap on one axis: the offset to add and the line hit, or null. */
function snapAxis(anchors: number[], lines: number[], threshold: number) {
  let best: { offset: number; line: number } | null = null;
  for (const line of lines) {
    for (const anchor of anchors) {
      const offset = line - anchor;
      if (Math.abs(offset) <= threshold && (!best || Math.abs(offset) < Math.abs(best.offset))) best = { offset, line };
    }
  }
  return best;
}

/** Moves the box, snapping its bounding box to the canvas center and edges. */
export function moveBox(b: Box, dx: number, dy: number, threshold: number): { x: number; y: number; guides: Guides } {
  const moved = { ...b, x: b.x + dx, y: b.y + dy };
  const r = bounds(moved);
  const sx = snapAxis([r.cx, r.left, r.right], [STRIP_WIDTH / 2, 0, STRIP_WIDTH], threshold);
  const sy = snapAxis([r.cy, r.top, r.bottom], [STRIP_HEIGHT / 2, 0, STRIP_HEIGHT], threshold);
  return {
    x: round(moved.x + (sx?.offset ?? 0)),
    y: round(moved.y + (sy?.offset ?? 0)),
    guides: { v: sx ? [sx.line] : [], h: sy ? [sy.line] : [] },
  };
}

/** Drags a corner by (dx, dy) canvas pixels while the opposite corner stays where it is. */
export function resizeBox(b: Box, { sx, sy }: Corner, dx: number, dy: number, keepAspect: boolean) {
  const { cos, sin } = axes(b.rotation);
  // Pointer delta in the box's own axes.
  const lx = dx * cos + dy * sin;
  const ly = -dx * sin + dy * cos;
  let w = b.w + sx * lx;
  let h = b.h + sy * ly;
  if (keepAspect) {
    // Project the dragged corner on the diagonal.
    const s = Math.max(MIN_SIDE / b.w, MIN_SIDE / b.h, (w * b.w + h * b.h) / (b.w * b.w + b.h * b.h));
    w = b.w * s;
    h = b.h * s;
  } else {
    w = Math.max(MIN_SIDE, w);
    h = Math.max(MIN_SIDE, h);
  }
  // Half-size change, pushed away from the anchored corner and rotated back to the canvas.
  const ox = (sx * (w - b.w)) / 2;
  const oy = (sy * (h - b.h)) / 2;
  const cx = b.x + b.w / 2 + ox * cos - oy * sin;
  const cy = b.y + b.h / 2 + ox * sin + oy * cos;
  return { x: round(cx - w / 2), y: round(cy - h / 2), w: round(w), h: round(h) };
}

/** New position that puts the bounding box against an edge or the middle of the canvas. */
export function align(b: Box, to: Alignment): { x: number; y: number } {
  const r = bounds(b);
  let dx = 0;
  let dy = 0;
  if (to === "left") dx = -r.left;
  if (to === "right") dx = STRIP_WIDTH - r.right;
  if (to === "top") dy = -r.top;
  if (to === "bottom") dy = STRIP_HEIGHT - r.bottom;
  if (to === "centerX" || to === "center") dx = STRIP_WIDTH / 2 - r.cx;
  if (to === "centerY" || to === "center") dy = STRIP_HEIGHT / 2 - r.cy;
  return { x: round(b.x + dx), y: round(b.y + dy) };
}

export function scaleBox(b: Box, factor: number) {
  const w = Math.max(MIN_SIDE, b.w * factor);
  const h = Math.max(MIN_SIDE, b.h * (w / b.w));
  return { x: round(b.x + (b.w - w) / 2), y: round(b.y + (b.h - h) / 2), w: round(w), h: round(h) };
}
