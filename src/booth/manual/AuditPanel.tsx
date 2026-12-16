import { useCallback, useEffect, useState } from "react";
import Pill from "../../ui/Pill";
import type { TFunction, TKey } from "../../lib/booth/i18n";
import { listActions, type ActionRow } from "../../lib/manual/api";

const ACTION_KEY: Record<string, TKey> = {
  delete_soft: "manualActDeleteSoft",
  delete_undo: "manualActDeleteUndo",
  delete_restore: "manualActDeleteRestore",
  delete_hard: "manualActDeleteHard",
  reprint: "manualActReprint",
  reprint_override: "manualActReprintOverride",
  recompose: "manualActRecompose",
};
const PAGE = 30;

interface Props {
  t: TFunction;
  eventId: number | null;
  /** Bumped by the console after each action so the log stays current. */
  version: number;
}

/** Newest-first audit log, keyset-paged by id. */
export default function AuditPanel({ t, eventId, version }: Props) {
  const [rows, setRows] = useState<ActionRow[]>([]);
  const [more, setMore] = useState(false);

  useEffect(() => {
    void listActions(eventId, null, PAGE).then((r) => {
      setRows(r);
      setMore(r.length === PAGE);
    }, () => undefined);
  }, [eventId, version]);

  const loadMore = useCallback(() => {
    const last = rows[rows.length - 1];
    if (!last) return;
    void listActions(eventId, last.id, PAGE).then((r) => {
      setRows((prev) => [...prev, ...r]);
      setMore(r.length === PAGE);
    });
  }, [eventId, rows]);

  return (
    <section className="man-audit">
      <h2>{t("manualAudit")}</h2>
      {rows.length === 0 && <p className="man-path">{t("manualAuditEmpty")}</p>}
      <ul>
        {rows.map((r) => (
          <li key={r.id}>
            <time>{new Date(r.at).toLocaleTimeString()}</time> {ACTION_KEY[r.action] ? t(ACTION_KEY[r.action]) : r.action}
            <span className="man-path"> #{r.targetIds.join(", #")}</span>
          </li>
        ))}
      </ul>
      {more && (
        <Pill onClick={loadMore}>
          {t("manualAuditMore")}
        </Pill>
      )}
    </section>
  );
}
