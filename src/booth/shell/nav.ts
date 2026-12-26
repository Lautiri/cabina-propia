/** The panel menu: collapsible groups of modules. */
import type { TKey } from "../../lib/booth/i18n";
import type { AppMode } from "../../lib/mirror/settings";

export type ModuleId =
  | "home"
  | "design"
  | "session"
  | "video"
  | "texts"
  | "appearance"
  | "gallery"
  | "stats"
  | "events"
  | "printing"
  | "uploads"
  | "camera"
  | "mirror"
  | "limits"
  | "security"
  | "diagnostics";

export type GroupId = "configure" | "photos" | "delivery" | "equipment";

export interface NavItem {
  id: ModuleId;
  label: TKey;
}
export interface NavGroup {
  id: GroupId;
  label: TKey;
  items: NavItem[];
}

export function navGroups(mode: AppMode, readOnly: boolean): NavGroup[] {
  if (readOnly) {
    return [
      {
        id: "photos",
        label: "opGroupPhotos",
        items: [
          { id: "stats", label: "openStats" },
          { id: "events", label: "openEvents" },
        ],
      },
    ];
  }
  return [
    {
      id: "configure",
      label: mode === "mirror" ? "opGroupConfigureMirror" : "opGroupConfigureBooth",
      items: [
        { id: "design", label: "designSection" },
        { id: "session", label: "sectionSession" },
        { id: "video", label: "opModVideo" },
        { id: "texts", label: "opModTexts" },
        { id: "appearance", label: "opModAppearance" },
      ],
    },
    {
      id: "photos",
      label: "opGroupPhotos",
      items: [
        { id: "gallery", label: "opModGallery" },
        { id: "stats", label: "openStats" },
        { id: "events", label: "openEvents" },
      ],
    },
    {
      id: "delivery",
      label: "opGroupDelivery",
      items: [
        { id: "printing", label: "sectionPrint" },
        { id: "uploads", label: "opModUploads" },
      ],
    },
    {
      id: "equipment",
      label: "opGroupEquipment",
      items: [
        { id: "camera", label: "opModCamera" },
        ...(mode === "mirror" ? [{ id: "mirror", label: "sectionMirror" } as const] : []),
        { id: "limits", label: "sectionLimits" },
        { id: "security", label: "sectionSecurity" },
        { id: "diagnostics", label: "opModDiagnostics" },
      ],
    },
  ];
}

export function groupOf(id: ModuleId): GroupId | null {
  return navGroups("mirror", false).find((g) => g.items.some((i) => i.id === id))?.id ?? null;
}
