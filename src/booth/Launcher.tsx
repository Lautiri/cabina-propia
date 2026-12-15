import type { TFunction } from "../lib/booth/i18n";
import type { AppMode } from "../lib/mirror/settings";

interface Props {
  t: TFunction;
  /** The mode the active event (or the global setting) asks for; highlighted. */
  recommended: AppMode;
  eventName: string | null;
  onStart: (mode: AppMode) => void;
  onOperator: () => void;
  /** Opens the PIN-protected operator console. */
  onManual: () => void;
}

/** First screen after boot: pick the experience. Large targets, usable with a mouse or touch. */
export default function Launcher({ t, recommended, eventName, onStart, onOperator, onManual }: Props) {
  const choices: { mode: AppMode; label: string }[] = [
    { mode: "booth", label: t("launcherBooth") },
    { mode: "mirror", label: t("launcherMirror") },
  ];
  return (
    <main className="launcher">
      <h1>{t("launcherTitle")}</h1>
      {eventName && <p className="launcher-event">{eventName}</p>}
      <div className="launcher-choices">
        {choices.map((c) => (
          <button
            key={c.mode}
            type="button"
            className={`launcher-btn${c.mode === recommended ? " recommended" : ""}`}
            onClick={() => onStart(c.mode)}
            autoFocus={c.mode === recommended}
          >
            <span>{c.label}</span>
            {c.mode === recommended && <small>{t("launcherEventMode")}</small>}
          </button>
        ))}
      </div>
      <button type="button" className="btn btn-secondary launcher-operator" onClick={onManual}>
        {t("launcherManual")}
      </button>
      <button type="button" className="btn btn-secondary launcher-operator" onClick={onOperator}>
        {t("launcherSettings")}
      </button>
    </main>
  );
}
