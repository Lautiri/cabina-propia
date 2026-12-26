import { useEffect, useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import type { AppMode } from "../../lib/mirror/settings";
import { groupOf, navGroups, type GroupId, type ModuleId } from "./nav";

interface Props {
  t: TFunction;
  mode: AppMode;
  eventName: string;
  readOnly: boolean;
  current: ModuleId;
  pendingUploads: number;
  onSelect: (id: ModuleId) => void;
  /** "Start" goes to the home; from the home it starts the guest screen. */
  onHome: () => void;
  onChangeEvent: () => void;
}

export default function Sidebar({ t, mode, eventName, readOnly, current, pendingUploads, onSelect, onHome, onChangeEvent }: Props) {
  const [open, setOpen] = useState<GroupId | null>(() => groupOf(current));

  useEffect(() => {
    const group = groupOf(current);
    if (group) setOpen(group);
  }, [current]);

  const badge = (
    <span className="sh-count" role="img" aria-label={t("opPendingUploads", { n: pendingUploads })}>
      {pendingUploads}
    </span>
  );

  return (
    <nav className="sh-nav" aria-label={t("opMenu")}>
      <div className="sh-brand ui-display">{t("opBrand")}</div>
      <div className="sh-nav-event">
        <span>{t(mode === "mirror" ? "opModeMirror" : "opModeBooth")}</span>
        <strong>{eventName}</strong>
        <button type="button" onClick={onChangeEvent}>
          {t("opChangeEvent")}
        </button>
      </div>
      {!readOnly && (
        <button type="button" className="sh-nav-item start" aria-current={current === "home" ? "page" : undefined} onClick={onHome}>
          {t(mode === "mirror" ? "opStartMirror" : "opStartBooth")}
        </button>
      )}
      {navGroups(mode, readOnly).map((group) => {
        const expanded = open === group.id;
        const pending = pendingUploads > 0 && group.id === "delivery";
        return (
          <div key={group.id}>
            <button
              type="button"
              className="sh-nav-group"
              aria-expanded={expanded}
              aria-controls={`sh-group-${group.id}`}
              onClick={() => setOpen(expanded ? null : group.id)}
            >
              <span>{t(group.label)}</span>
              {pending && !expanded && badge}
            </button>
            <div id={`sh-group-${group.id}`} hidden={!expanded}>
              {expanded &&
                group.items.map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    className="sh-nav-item sub"
                    aria-current={current === item.id ? "page" : undefined}
                    onClick={() => onSelect(item.id)}
                  >
                    <span>{t(item.label)}</span>
                    {item.id === "uploads" && pendingUploads > 0 && badge}
                  </button>
                ))}
            </div>
          </div>
        );
      })}
    </nav>
  );
}
