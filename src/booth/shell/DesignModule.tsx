import { useEffect, useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import { eventToForm, formToInput, updateEvent, type EventRecord } from "../../lib/booth/events";
import type { BoothSettings } from "../../lib/booth/settings";
import { resolveTheme, themeVars } from "../../lib/booth/theme";
import { listLayouts, type LayoutInfo } from "../../lib/compositor";
import { ApiSettings, DesignPicker, DesignThumb } from "../DesignPanels";
import { errorText } from "./labels";

interface Props {
  t: TFunction;
  settings: BoothSettings;
  event: EventRecord;
  onEventChanged: (e: EventRecord) => void;
  onEdit: () => void;
}

export default function DesignModule({ t, settings, event, onEventChanged, onEdit }: Props) {
  const [layouts, setLayouts] = useState<LayoutInfo[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void listLayouts().then((l) => setLayouts(l ?? []), () => undefined);
  }, []);

  async function setLayout(layoutId: string) {
    setError(null);
    try {
      const input = formToInput({ ...eventToForm(event), layoutId });
      onEventChanged(await updateEvent(event.id, { ...input, overrides: event.overrides }));
    } catch (e) {
      setError(errorText(e));
    }
  }

  const theme = resolveTheme({ themeSource: event.overrides.themeSource ?? settings.themeSource, theme: event.theme });
  const summary = t("opPreviewSummary", {
    shots: event.overrides.shotsPerSession ?? settings.shotsPerSession,
    countdown: event.overrides.countdownSeconds ?? settings.countdownSeconds,
    copies: event.overrides.copies ?? settings.copies,
  });

  return (
    <div className="sh-module">
      <header>
        <h1 className="ui-display sh-h1" tabIndex={-1}>
          {t("designSection")}
        </h1>
        <p className="sh-muted">{t("opDesignIntro")}</p>
      </header>
      <div className="sh-design">
        <div className="sh-design-main">
          <div className="sh-card">
            <DesignPicker
              t={t}
              event={event}
              onAssigned={onEventChanged}
              actions={
                <button type="button" className="ui-pill accent" onClick={onEdit}>
                  {t("opEditDesign")}
                </button>
              }
            />
          </div>
          <div className="sh-card">
            <label className="sh-row">
              <strong>{t("opTemplate")}</strong>
              <select className="sh-input" value={event.layoutId} onChange={(e) => void setLayout(e.target.value)}>
                {!layouts.some((l) => l.id === event.layoutId) && <option value={event.layoutId}>{event.layoutId}</option>}
                {layouts.map((l) => (
                  <option key={l.id} value={l.id}>
                    {l.name} ({l.photo_count})
                  </option>
                ))}
              </select>
            </label>
            {error && (
              <p className="sh-error" role="alert">
                {error}
              </p>
            )}
          </div>
          <details className="sh-card op-settings">
            <summary>{t("sectionDesignApi")}</summary>
            <ApiSettings t={t} />
          </details>
        </div>
        <aside className="sh-design-preview">
          <h2>{t("opGuestPreview")}</h2>
          <div className="sh-preview" style={themeVars(theme) as React.CSSProperties}>
            <DesignThumb id={event.designRemoteId} className="sh-preview-art" />
            <span className="ui-display">{event.overrides.welcomeText || settings.welcomeText || event.name}</span>
            <span className="sh-preview-button">{event.overrides.startText || settings.startText || t("startCta")}</span>
          </div>
          <div className="sh-swatches" aria-hidden="true">
            {theme.swatches.map((c) => (
              <span key={c} style={{ background: c }} />
            ))}
          </div>
          <p className="sh-muted">{summary}</p>
        </aside>
      </div>
    </div>
  );
}
