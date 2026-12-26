import type { TFunction } from "../../lib/booth/i18n";
import type { EventRecord } from "../../lib/booth/events";

interface Props {
  t: TFunction;
  event: EventRecord;
  onClose: () => void;
}

/** Placeholder for the design editor, which replaces this component. */
export default function EditorRoute({ t, event, onClose }: Props) {
  return (
    <main className="sh-root sh-page">
      <button type="button" className="ui-pill sh-back" onClick={onClose} autoFocus>
        ← {t("designSection")}
      </button>
      <h1 className="ui-display sh-title">{t("opEditorTitle")}</h1>
      <p className="sh-muted">
        {event.name}. {t("opEditorSoon")}
      </p>
    </main>
  );
}
