import type { TFunction } from "../../lib/booth/i18n";
import type { AppMode } from "../../lib/mirror/settings";
import { PreEventCheck } from "../DesignPanels";

interface Props {
  t: TFunction;
  mode: AppMode;
  eventId: number;
  onCalibrate: () => void;
}

export default function DiagnosticsModule({ t, mode, eventId, onCalibrate }: Props) {
  return (
    <div className="sh-module">
      <header>
        <h1 className="ui-display sh-h1" tabIndex={-1}>
          {t("opModDiagnostics")}
        </h1>
      </header>
      <section className="sh-card">
        <PreEventCheck t={t} eventId={eventId} />
      </section>
      {mode === "mirror" && (
        <div className="sh-actions">
          <button type="button" className="ui-pill" onClick={onCalibrate}>
            {t("opCalibrate")}
          </button>
        </div>
      )}
    </div>
  );
}
