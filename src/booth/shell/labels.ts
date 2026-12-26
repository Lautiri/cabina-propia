import type { TKey } from "../../lib/booth/i18n";
import type { EventType } from "../../lib/booth/events";
import type { EventBadge } from "./eventFlow";

export const TYPE_KEYS: Record<EventType, TKey> = {
  casamiento: "eventTypeCasamiento",
  quinceanos: "eventTypeQuinceanos",
  cumpleanos: "eventTypeCumpleanos",
  egresados: "eventTypeEgresados",
  empresa: "eventTypeEmpresa",
  otro: "eventTypeOtro",
};

export const BADGE_KEYS: Record<EventBadge, TKey> = {
  ready: "opBadgeReady",
  open: "opBadgeOpen",
  paused: "opBadgePaused",
  missingDesign: "opBadgeMissingDesign",
  finished: "opBadgeFinished",
};

export const errorText = (e: unknown) => String(e instanceof Error ? e.message : e);
