/** Operator-facing filter model and its translation to the Rust `GalleryFilter` DTO. */

export type Tri = "any" | "yes" | "no";
export type RangePreset = "all" | "hour" | "today" | "custom";

export interface ConsoleFilters {
  range: RangePreset;
  fromMs?: number;
  toMs?: number;
  layoutId: string;
  source: "" | "guest" | "manual";
  printed: Tri;
  uploaded: Tri;
  failed: Tri;
  favorite: boolean;
  trash: boolean;
}

export const defaultFilters: ConsoleFilters = {
  range: "all",
  layoutId: "",
  source: "",
  printed: "any",
  uploaded: "any",
  failed: "any",
  favorite: false,
  trash: false,
};

export interface GalleryFilterDto {
  scope: number | "all";
  view: "active" | "trash";
  fromMs?: number;
  toMs?: number;
  layoutId?: string;
  source?: string;
  printed?: boolean;
  uploaded?: boolean;
  failed?: boolean;
  favorite?: boolean;
}

export interface FilterContext {
  now: number;
  eventId: number | null;
  /** `Date#getTimezoneOffset()` of the operator (minutes, positive west of UTC). */
  tzOffsetMinutes: number;
}

const tri = (t: Tri): boolean | undefined => (t === "any" ? undefined : t === "yes");

export function toGalleryFilter(f: ConsoleFilters, ctx: FilterContext): GalleryFilterDto {
  const dto: GalleryFilterDto = { scope: ctx.eventId ?? "all", view: f.trash ? "trash" : "active" };
  if (f.range === "hour") dto.fromMs = ctx.now - 3_600_000;
  if (f.range === "today") {
    const localNow = ctx.now - ctx.tzOffsetMinutes * 60_000;
    const localMidnight = localNow - (((localNow % 86_400_000) + 86_400_000) % 86_400_000);
    dto.fromMs = localMidnight + ctx.tzOffsetMinutes * 60_000;
  }
  if (f.range === "custom") {
    if (f.fromMs !== undefined) dto.fromMs = f.fromMs;
    if (f.toMs !== undefined) dto.toMs = f.toMs;
  }
  if (f.layoutId) dto.layoutId = f.layoutId;
  if (f.source) dto.source = f.source;
  const [printed, uploaded, failed] = [tri(f.printed), tri(f.uploaded), tri(f.failed)];
  if (printed !== undefined) dto.printed = printed;
  if (uploaded !== undefined) dto.uploaded = uploaded;
  if (failed !== undefined) dto.failed = failed;
  if (f.favorite) dto.favorite = true;
  return dto;
}

export const hasActiveFilters = (f: ConsoleFilters): boolean => JSON.stringify({ ...f, trash: false }) !== JSON.stringify({ ...defaultFilters });
