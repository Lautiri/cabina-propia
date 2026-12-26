import { describe, expect, it } from "vitest";
import { align, bounds, moveBox, resizeBox, scaleBox, type Box } from "./geometry";

const box = (patch: Partial<Box> = {}): Box => ({ x: 100, y: 100, w: 200, h: 100, rotation: 0, ...patch });

/** World position of a corner (sx, sy in -1/1) of a rotated box. */
function corner(b: Box, sx: number, sy: number) {
  const a = (b.rotation * Math.PI) / 180;
  const lx = (sx * b.w) / 2;
  const ly = (sy * b.h) / 2;
  return { x: b.x + b.w / 2 + lx * Math.cos(a) - ly * Math.sin(a), y: b.y + b.h / 2 + lx * Math.sin(a) + ly * Math.cos(a) };
}

describe("bounds", () => {
  it("covers the rotated box", () => {
    const r = bounds(box({ rotation: 90 }));
    expect(r.left).toBeCloseTo(150);
    expect(r.right).toBeCloseTo(250);
    expect(r.top).toBeCloseTo(50);
    expect(r.bottom).toBeCloseTo(250);
  });
});

describe("moveBox", () => {
  it("moves by the delta without snapping far from any line", () => {
    expect(moveBox(box(), 13, 17, 8)).toEqual({ x: 113, y: 117, guides: { v: [], h: [] } });
  });
  it("snaps the center to the canvas center and reports the guide", () => {
    const r = moveBox(box(), 103, 0, 8); // center would be 303
    expect(r.x).toBe(200);
    expect(r.guides.v).toEqual([300]);
  });
  it("snaps edges to the canvas edges", () => {
    const r = moveBox(box(), -95, -104, 8);
    expect([r.x, r.y]).toEqual([0, 0]);
    expect(r.guides).toEqual({ v: [0], h: [0] });
  });
  it("snaps the bounding box of a rotated layer", () => {
    const r = moveBox(box({ rotation: 90 }), -147, 0, 8); // bbox left would be 3
    expect(r.x).toBeCloseTo(-50);
  });
});

describe("resizeBox", () => {
  it("drags the bottom right corner and keeps the top left fixed", () => {
    expect(resizeBox(box(), { sx: 1, sy: 1 }, 40, 20, false)).toEqual({ x: 100, y: 100, w: 240, h: 120 });
  });
  it("drags the top left corner and keeps the bottom right fixed", () => {
    expect(resizeBox(box(), { sx: -1, sy: -1 }, 40, 20, false)).toEqual({ x: 140, y: 120, w: 160, h: 80 });
  });
  it.each([30, 90, -135])("keeps the opposite corner fixed when rotated %i degrees", (rotation) => {
    const start = box({ rotation });
    for (const [sx, sy] of [[1, 1], [-1, 1], [1, -1], [-1, -1]] as const) {
      const next = { ...start, ...resizeBox(start, { sx, sy }, 33, -21, false) };
      expect(corner(next, -sx, -sy).x).toBeCloseTo(corner(start, -sx, -sy).x, 1);
      expect(corner(next, -sx, -sy).y).toBeCloseTo(corner(start, -sx, -sy).y, 1);
    }
  });
  it("follows the pointer in the box axes when rotated", () => {
    // Rotated 90 degrees, a downward drag grows the width.
    const r = resizeBox(box({ rotation: 90 }), { sx: 1, sy: 1 }, 0, 50, false);
    expect(r.w).toBeCloseTo(250);
    expect(r.h).toBeCloseTo(100);
  });
  it("keeps the aspect ratio", () => {
    const r = resizeBox(box(), { sx: 1, sy: 1 }, 100, 0, true);
    expect(r.w / r.h).toBeCloseTo(2);
    expect(r.w).toBeGreaterThan(200);
  });
  it("never collapses", () => {
    const free = resizeBox(box(), { sx: 1, sy: 1 }, -999, -999, false);
    expect([free.w, free.h]).toEqual([20, 20]);
    const locked = resizeBox(box(), { sx: 1, sy: 1 }, -999, -999, true);
    expect([locked.w, locked.h]).toEqual([40, 20]);
  });
});

describe("align and scale", () => {
  it("aligns the bounding box to the canvas", () => {
    expect(align(box(), "left")).toEqual({ x: 0, y: 100 });
    expect(align(box(), "right")).toEqual({ x: 400, y: 100 });
    expect(align(box(), "bottom")).toEqual({ x: 100, y: 1700 });
    expect(align(box(), "center")).toEqual({ x: 200, y: 850 });
    expect(align(box({ rotation: 90 }), "top")).toEqual({ x: 100, y: 50 });
  });
  it("scales around the center", () => {
    expect(scaleBox(box(), 1.5)).toEqual({ x: 50, y: 75, w: 300, h: 150 });
  });
});
