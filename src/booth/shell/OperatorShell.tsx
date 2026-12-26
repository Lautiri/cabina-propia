/** Operator flow: mode, then event, then the event panel. */
import { useCallback, useEffect, useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import { assignEventDesign } from "../../lib/booth/design";
import { activateEvent, closeEvent, createEvent, listEvents, type EffectiveSettings, type EventInput, type EventRecord } from "../../lib/booth/events";
import type { BoothSettings } from "../../lib/booth/settings";
import { defaultMode } from "../../lib/mirror/launcher";
import type { AppMode } from "../../lib/mirror/settings";
import Launcher from "../Launcher";
import ConfirmDialog from "./ConfirmDialog";
import CreateEvent from "./CreateEvent";
import EventPicker from "./EventPicker";
import { choiceFor } from "./eventFlow";
import { errorText } from "./labels";
import type { ModuleId } from "./nav";
import Panel from "./Panel";

export type ShellRoute =
  | { screen: "mode" }
  | { screen: "events" }
  | { screen: "create" }
  | { screen: "panel"; eventId: number; module: ModuleId };

export interface OperatorShellProps {
  t: TFunction;
  settings: BoothSettings;
  flow: EffectiveSettings;
  /** Lives in the parent so full-screen tools can come back to the same place. */
  route: ShellRoute;
  setRoute: (r: ShellRoute) => void;
  mode: AppMode;
  setMode: (m: AppMode) => void;
  deviceId: string | undefined;
  pendingUploads: number;
  onSaved: (s: BoothSettings) => void;
  /** Reload the effective settings after anything that can change them. */
  onRefresh: () => void;
  onStart: () => void;
  onOpenManual: () => void;
  onOpenDiagnostics: () => void;
  onOpenEditor: (event: EventRecord) => void;
}

export default function OperatorShell(props: OperatorShellProps) {
  const { t, settings, flow, route, setRoute, mode, setMode, onRefresh } = props;
  const [events, setEvents] = useState<EventRecord[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [conflict, setConflict] = useState<{ target: EventRecord; active: EventRecord } | null>(null);

  const reload = useCallback(async () => {
    const list = (await listEvents()) ?? [];
    setEvents(list);
    return list;
  }, []);

  useEffect(() => {
    void reload().catch((e) => {
      setError(errorText(e));
      setEvents([]);
    });
  }, [reload, route.screen]);

  const openPanel = useCallback((eventId: number) => setRoute({ screen: "panel", eventId, module: "home" }), [setRoute]);

  async function activate(target: EventRecord, finish: EventRecord | null) {
    setConflict(null);
    setError(null);
    setBusy(target.name);
    try {
      if (finish) await closeEvent(finish.id);
      // Downloads the design and prepares the Drive folder, so it can take a while.
      await activateEvent(target.id);
      await reload();
      onRefresh();
      openPanel(target.id);
    } catch (e) {
      setError(errorText(e));
      await reload().catch(() => undefined);
      onRefresh();
    } finally {
      setBusy(null);
    }
  }

  function choose(event: EventRecord, list: EventRecord[]) {
    const choice = choiceFor(event, list);
    setError(null);
    if (choice.kind === "open") openPanel(event.id);
    else if (choice.kind === "readonly") openPanel(event.id);
    else if (choice.kind === "activate") void activate(event, null);
    else setConflict({ target: event, active: choice.active });
  }

  async function create(input: EventInput, designId: string | null) {
    setError(null);
    setBusy(input.name);
    let created: EventRecord;
    let designError: string | null = null;
    try {
      created = await createEvent(input);
    } catch (e) {
      setError(errorText(e));
      setBusy(null);
      return;
    }
    if (designId) await assignEventDesign(created.id, designId).catch((e) => (designError = errorText(e)));
    const list = await reload().catch(() => [created]);
    setBusy(null);
    setRoute({ screen: "events" });
    choose(created, list);
    if (designError) setError(t("opDesignNotSaved", { error: designError }));
  }

  let screen;
  if (route.screen === "mode") {
    screen = (
      <Launcher
        t={t}
        recommended={defaultMode(flow.mode)}
        onChoose={(m) => {
          setMode(m);
          setRoute({ screen: "events" });
        }}
      />
    );
  } else if (route.screen === "events") {
    screen = (
      <EventPicker
        t={t}
        lang={settings.language}
        mode={mode}
        events={events}
        busy={busy !== null}
        onPick={(e) => choose(e, events ?? [])}
        onCreate={() => {
          setError(null);
          setRoute({ screen: "create" });
        }}
        onBack={() => setRoute({ screen: "mode" })}
      />
    );
  } else if (route.screen === "create") {
    screen = (
      <CreateEvent
        t={t}
        events={events ?? []}
        defaultLayoutId={settings.layoutId}
        busy={busy !== null}
        error={error}
        onCreate={(input, design) => void create(input, design)}
        onBack={() => setRoute({ screen: "events" })}
      />
    );
  } else {
    screen = <Panel {...props} eventId={route.eventId} module={route.module} onChoose={choose} />;
  }

  return (
    <div className="sh-root">
      {screen}
      {(busy !== null || (error && route.screen !== "create")) && (
        <div className="sh-toast">
          {busy !== null && <p role="status">{t("opOpening", { name: busy })}</p>}
          {busy === null && error && (
            <p role="alert">
              {error}{" "}
              <button type="button" className="sh-link" onClick={() => setError(null)}>
                {t("opDismiss")}
              </button>
            </p>
          )}
        </div>
      )}
      {conflict && (
        <ConfirmDialog
          title={t("opConflictTitle")}
          body={t("opConflictBody", { name: conflict.target.name, active: conflict.active.name })}
          cancelLabel={t("opCancel")}
          onCancel={() => setConflict(null)}
          actions={[
            {
              label: t("opConflictKeep", { active: conflict.active.name }),
              onClick: () => {
                setConflict(null);
                openPanel(conflict.active.id);
              },
            },
            { label: t("opConflictFinish"), danger: true, onClick: () => void activate(conflict.target, conflict.active) },
          ]}
        />
      )}
    </div>
  );
}
