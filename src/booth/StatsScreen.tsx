import { useCallback, useEffect, useState } from "react";
import type { TFunction } from "../lib/booth/i18n";
import { listEvents, type EventRecord } from "../lib/booth/events";
import {
  errorKindKey,
  exportEventCsv,
  formatDuration,
  formatHour,
  formatPercent,
  formatRolls,
  getEventStats,
  getGlobalStats,
  hourlyBars,
  savePaperRollSize,
  type Stats,
} from "../lib/booth/stats";

interface Props {
  t: TFunction;
  /** `null` = global. */
  initialEventId: number | null;
  onClose: () => void;
}

const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

function Card({ label, value, detail }: { label: string; value: string; detail?: string }) {
  return (
    <div className="stat-card">
      <span className="stat-label">{label}</span>
      <strong className="stat-value">{value}</strong>
      {detail && <span className="stat-detail">{detail}</span>}
    </div>
  );
}

/** Plain SVG bar chart: one bar per hour of the day, scaled to the busiest hour. */
function HourlyChart({ hourly, label }: { hourly: number[]; label: string }) {
  const bars = hourlyBars(hourly);
  const barW = 20;
  const gap = 6;
  const height = 120;
  const width = bars.length * (barW + gap);
  return (
    <svg className="hourly-chart" role="img" aria-label={label} viewBox={`0 0 ${width} ${height + 24}`} preserveAspectRatio="xMidYMid meet">
      {bars.map((b) => {
        const h = (b.pct / 100) * height;
        const x = b.hour * (barW + gap);
        return (
          <g key={b.hour}>
            <title>{`${formatHour(b.hour)}: ${b.count}`}</title>
            <rect x={x} y={height - h} width={barW} height={h} rx={3} className="bar" />
            {b.count > 0 && (
              <text x={x + barW / 2} y={height - h - 4} textAnchor="middle" className="bar-count">
                {b.count}
              </text>
            )}
            {b.hour % 3 === 0 && (
              <text x={x + barW / 2} y={height + 16} textAnchor="middle" className="bar-hour">
                {b.hour}
              </text>
            )}
          </g>
        );
      })}
    </svg>
  );
}

export default function StatsScreen({ t, initialEventId, onClose }: Props) {
  const [eventId, setEventId] = useState<number | null>(initialEventId);
  const [events, setEvents] = useState<EventRecord[]>([]);
  const [stats, setStats] = useState<Stats | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [rollSize, setRollSize] = useState("");

  const load = useCallback(async () => {
    try {
      const s = eventId === null ? await getGlobalStats() : await getEventStats(eventId);
      setStats(s);
      setRollSize(String(s.paperRollSize));
    } catch (e) {
      setStatus(msg(e));
    }
  }, [eventId]);

  useEffect(() => {
    void listEvents().then(setEvents, () => undefined);
  }, []);
  useEffect(() => {
    void load();
  }, [load]);

  async function exportCsv() {
    if (eventId === null) return;
    try {
      setStatus(t("csvSaved", { path: await exportEventCsv(eventId) }));
    } catch (e) {
      setStatus(msg(e));
    }
  }

  async function saveRoll() {
    const n = Number(rollSize);
    if (!Number.isInteger(n) || n < 1) return setStatus(t("errRange", { min: 1, max: 100000 }));
    try {
      await savePaperRollSize(n);
      await load();
    } catch (e) {
      setStatus(msg(e));
    }
  }

  const clipTotal = stats ? Object.values(stats.clipsByKind ?? {}).reduce((a, b) => a + b, 0) : 0;
  const errorEntries = stats ? Object.entries(stats.errorsByKind) : [];
  return (
    <main className="settings">
      <header className="settings-head">
        <h1>{t("statsTitle")}</h1>
        <div className="settings-actions">
          {status && <span role="status">{status}</span>}
          {eventId !== null && (
            <button type="button" className="btn btn-primary" onClick={() => void exportCsv()}>
              {t("exportCsv")}
            </button>
          )}
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            {t("backToSettings")}
          </button>
        </div>
      </header>

      <section>
        <label className="field">
          <span className="field-label">{t("statsScope")}</span>
          <select value={eventId ?? ""} onChange={(e) => setEventId(e.target.value === "" ? null : Number(e.target.value))}>
            <option value="">{t("statsGlobal")}</option>
            {events.map((e) => (
              <option key={e.id} value={e.id}>
                {e.name}
              </option>
            ))}
          </select>
        </label>
      </section>

      {stats && (
        <>
          <section className="stat-grid">
            <Card
              label={t("statSessions")}
              value={String(stats.sessionsTotal)}
              detail={t("statSessionsDetail", { completed: stats.sessionsCompleted, abandoned: stats.sessionsAbandoned, error: stats.sessionsError })}
            />
            <Card label={t("statCompletion")} value={formatPercent(stats.completionRate)} />
            <Card label={t("statShots")} value={String(stats.shotsTotal)} />
            <Card label={t("statPrints")} value={String(stats.printsTotal)} />
            <Card label={t("statPrintFailures")} value={String(stats.printJobsFailed)} />
            <Card label={t("statRetries")} value={String(stats.printRetries)} />
            <Card label={t("statUploadsDone")} value={String(stats.uploadsDone)} />
            <Card label={t("statUploadsPending")} value={String(stats.uploadsPending)} detail={stats.uploadsFailed > 0 ? t("statUploadsFailed") + ": " + stats.uploadsFailed : undefined} />
            <Card label={t("statAvgDuration")} value={formatDuration(stats.avgSessionSeconds)} />
            <Card label={t("statPeakHour")} value={formatHour(stats.peakHour)} />
            {clipTotal > 0 && (
              <Card
                label={t("statClips")}
                value={String(clipTotal)}
                detail={Object.entries(stats.clipsByKind ?? {})
                  .map(([k, n]) => `${n} ${t(k === "video" ? "clipKindVideo" : k === "gif" ? "clipKindGif" : "clipKindBoomerang")}`)
                  .join(" · ")}
              />
            )}
            {clipTotal > 0 && stats.clipAvgEncodeMs != null && (
              <Card label={t("statClipEncode")} value={formatDuration(stats.clipAvgEncodeMs / 1000)} />
            )}
            {(stats.clipsFailed ?? 0) > 0 && <Card label={t("statClipsFailed")} value={String(stats.clipsFailed)} />}
            <Card label={t("statPaper")} value={formatRolls(stats.paperRollsUsed)} detail={t("statPaperDetail", { n: stats.paperRollsNeeded })} />
          </section>

          <section>
            <h2>{t("statHourly")}</h2>
            <HourlyChart hourly={stats.hourly} label={t("statHourly")} />
          </section>

          <section>
            <h2>{t("statErrors")}</h2>
            {errorEntries.length === 0 && <p>{t("statNoErrors")}</p>}
            <ul className="error-list">
              {errorEntries.map(([kind, n]) => (
                <li key={kind}>
                  {t(errorKindKey(kind))}: <strong>{n}</strong>
                </li>
              ))}
            </ul>
            <label className="field">
              <span className="field-label">{t("paperRollSize")}</span>
              <input type="number" min={1} step={1} value={rollSize} onChange={(e) => setRollSize(e.target.value)} />
            </label>
            <button type="button" className="btn btn-secondary" onClick={() => void saveRoll()}>
              {t("settingsSave")}
            </button>
          </section>
        </>
      )}
    </main>
  );
}
