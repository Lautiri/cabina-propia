import type { TFunction } from "../lib/booth/i18n";
import type { AppMode } from "../lib/mirror/settings";
import Pill from "../ui/Pill";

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
    <main className="op-launcher">
      <h1 className="ui-display op-launcher-title">{t("launcherTitle")}</h1>
      {eventName && <p className="ui-eyebrow op-launcher-event">{eventName}</p>}
      <div className="op-launcher-choices">
        {choices.map((c) => (
          <button
            key={c.mode}
            type="button"
            className={`op-launcher-btn${c.mode === recommended ? " recommended" : ""}`}
            onClick={() => onStart(c.mode)}
            autoFocus={c.mode === recommended}
          >
            <span className="ui-display">{c.label}</span>
            {c.mode === recommended && <small>{t("launcherEventMode")}</small>}
          </button>
        ))}
      </div>
      <div className="op-launcher-ops">
        <Pill onClick={onManual}>{t("launcherManual")}</Pill>
        <Pill onClick={onOperator}>{t("launcherSettings")}</Pill>
      </div>
    </main>
  );
}
