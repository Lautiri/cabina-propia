import { useCallback, useEffect, useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import {
  CHECK_LABEL_KEYS,
  checkReasonKey,
  formatGb,
  listRemoteDesigns,
  preEventCheck,
  type CheckItem,
  type Checklist,
} from "../../lib/booth/design";
import type { EventRecord } from "../../lib/booth/events";
import type { BoothSettings } from "../../lib/booth/settings";
import { getEventStats, type Stats } from "../../lib/booth/stats";
import { resolveTheme, themeVars } from "../../lib/booth/theme";
import type { AppMode } from "../../lib/mirror/settings";
import { DesignThumb } from "../DesignPanels";
import { longDate, timeRange } from "./eventFlow";
import { errorText } from "./labels";
import type { ModuleId } from "./nav";

interface Props {
  t: TFunction;
  mode: AppMode;
  settings: BoothSettings;
  event: EventRecord;
  onStart: () => void;
  onOpen: (module: ModuleId) => void;
}

/** Where "Resolve" takes the operator for each pre-event line. */
const FIX: Record<CheckItem["id"], ModuleId> = {
  design: "design",
  layout: "design",
  printer: "printing",
  camera: "camera",
  disk: "diagnostics",
};

export default function Home({ t, mode, settings, event, onStart, onOpen }: Props) {
  const readOnly = event.status === "closed";
  const [stats, setStats] = useState<Stats | null>(null);
  const [checks, setChecks] = useState<Checklist | null>(null);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [designName, setDesignName] = useState<string | null>(null);

  useEffect(() => {
    void getEventStats(event.id).then(setStats, () => undefined);
  }, [event.id]);

  const runChecks = useCallback(() => {
    setCheckError(null);
    void preEventCheck(event.id).then(setChecks, (e) => setCheckError(errorText(e)));
  }, [event.id]);
  useEffect(() => {
    if (!readOnly) runChecks();
  }, [readOnly, runChecks]);

  useEffect(() => {
    if (!event.designRemoteId) return setDesignName(null);
    void listRemoteDesigns().then(
      (r) => setDesignName(r?.items.find((d) => d.id === event.designRemoteId)?.name ?? null),
      () => undefined,
    );
  }, [event.designRemoteId]);

  const theme = resolveTheme({ themeSource: event.overrides.themeSource ?? settings.themeSource, theme: event.theme });
  const hours = timeRange(event.startsAt, event.endsAt, settings.language);
  const when = [longDate(event.startsAt, settings.language), hours && t("opSchedule", { hours })].filter(Boolean).join(", ");
  const numbers = [
    { value: stats?.sessionsTotal, label: t("opSessions") },
    { value: stats?.shotsTotal, label: t("opPhotos") },
    { value: stats?.printsTotal, label: t("opPrinted") },
    { value: stats?.uploadsDone, label: t("opUploaded") },
  ];

  return (
    <div className="sh-module">
      <header>
        <h1 className="ui-display sh-h1" tabIndex={-1}>
          {event.name}
        </h1>
        {when && <p className="sh-muted">{when}</p>}
      </header>
      {readOnly ? (
        <section className="sh-card">
          <h2>{t("opFinishedTitle")}</h2>
          <p className="sh-muted">{t("opFinishedBody")}</p>
        </section>
      ) : (
        <button type="button" className="sh-start" style={themeVars(theme) as React.CSSProperties} onClick={onStart}>
          <span className="sh-start-disc" aria-hidden="true" />
          {event.designRemoteId && <DesignThumb id={event.designRemoteId} className="sh-start-art" />}
          <span className="sh-start-text">
            <span className="ui-display">{t(mode === "mirror" ? "opStartMirror" : "opStartBooth")}</span>
            <span>
              {event.designRemoteId ? t("opWithDesign", { name: designName ?? event.name }) : t("opWithoutDesign")}
            </span>
          </span>
        </button>
      )}
      <section className="sh-card">
        <h2>{t("opSoFar")}</h2>
        <dl className="sh-numbers">
          {numbers.map((n) => (
            <div key={n.label}>
              <dt className="ui-display">{n.value ?? "–"}</dt>
              <dd>{n.label}</dd>
            </div>
          ))}
        </dl>
      </section>
      {!readOnly && (
        <section className="sh-card">
          <div className="sh-card-head">
            <h2>{t("opBeforeOpen")}</h2>
            <button type="button" className="sh-link" onClick={runChecks}>
              {t("opCheckAgain")}
            </button>
          </div>
          {checkError && <p className="sh-error">{checkError}</p>}
          {!checks && !checkError && <p role="status">{t("checkRunning")}</p>}
          <ul className="sh-checks">
            {checks?.items.map((i) => (
              <li key={i.id} className={i.level}>
                <strong>{t(CHECK_LABEL_KEYS[i.id])}</strong>
                <span>{t(checkReasonKey(i), i.id === "disk" && i.detail ? { gb: formatGb(Number(i.detail)) } : undefined)}</span>
                {i.level !== "ok" && (
                  <button type="button" className="ui-pill accent" onClick={() => onOpen(FIX[i.id])}>
                    {t("opResolve")}
                  </button>
                )}
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}
