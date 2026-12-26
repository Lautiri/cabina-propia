import { useCallback, useEffect, useRef, useState } from "react";
import { listEvents, type EventRecord } from "../../lib/booth/events";
import StatsScreen from "../StatsScreen";
import UploadsScreen from "../UploadsScreen";
import MediaSettingsSection from "../MediaSettings";
import ConfirmDialog from "./ConfirmDialog";
import DesignModule from "./DesignModule";
import DiagnosticsModule from "./DiagnosticsModule";
import EventsModule from "./EventsModule";
import Home from "./Home";
import LimitsModule from "./LimitsModule";
import { errorText } from "./labels";
import type { ModuleId } from "./nav";
import type { OperatorShellProps } from "./OperatorShell";
import SecurityModule from "./SecurityModule";
import SettingsModule from "./SettingsModule";
import Sidebar from "./Sidebar";

interface Props extends OperatorShellProps {
  eventId: number;
  module: ModuleId;
  onChoose: (event: EventRecord, events: EventRecord[]) => void;
}

/** The event panel: menu on the left, one module at a time. */
export default function Panel(props: Props) {
  const { t, settings, mode, eventId, module, route, setRoute, onRefresh, onSaved, onStart } = props;
  const [events, setEvents] = useState<EventRecord[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [leaving, setLeaving] = useState<(() => void) | null>(null);
  const dirty = useRef(false);
  const main = useRef<HTMLElement>(null);
  const setDirty = useCallback((d: boolean) => {
    dirty.current = d;
  }, []);

  const reload = useCallback(
    () =>
      listEvents().then(
        (list) => setEvents(list ?? []),
        (e) => setError(errorText(e)),
      ),
    [],
  );
  useEffect(() => {
    void reload();
  }, [reload, eventId]);

  useEffect(() => {
    main.current?.querySelector("h1")?.focus({ preventScroll: true });
    if (main.current) main.current.scrollTop = 0;
  }, [module]);

  const event = events?.find((e) => e.id === eventId);
  const toEvents = useCallback(() => setRoute({ screen: "events" }), [setRoute]);
  useEffect(() => {
    if (events && !event) toEvents();
  }, [events, event, toEvents]);

  if (!event) {
    return (
      <main className="sh-page">
        <p role={error ? "alert" : "status"}>{error ?? t("manualLoading")}</p>
      </main>
    );
  }

  /** Runs `action` at once, or after the operator agrees to lose unsaved changes. */
  const guard = (action: () => void) => {
    if (dirty.current) setLeaving(() => action);
    else action();
  };
  const go = (next: ModuleId) => guard(() => (next === "gallery" ? props.onOpenManual() : setRoute({ ...route, screen: "panel", eventId, module: next })));

  const eventChanged = (updated: EventRecord) => {
    setEvents((list) => list?.map((e) => (e.id === updated?.id ? updated : e)) ?? null);
    void reload();
    onRefresh();
  };
  const readOnly = event.status === "closed";
  const settingsModule = (id: Parameters<typeof SettingsModule>[0]["id"], title: Parameters<typeof SettingsModule>[0]["title"], extra?: React.ReactNode) => (
    <SettingsModule
      key={id}
      t={t}
      id={id}
      title={title}
      settings={settings}
      event={event}
      onSaved={onSaved}
      onEventChanged={eventChanged}
      onDirty={setDirty}
      onOpenDiagnostics={() => guard(props.onOpenDiagnostics)}
    >
      {extra}
    </SettingsModule>
  );

  let content;
  switch (module) {
    case "session":
      content = settingsModule("session", "sectionSession");
      break;
    case "video":
      content = settingsModule("video", "opModVideo", <div className="op-settings"><MediaSettingsSection t={t} /></div>);
      break;
    case "texts":
      content = settingsModule("texts", "opModTexts");
      break;
    case "appearance":
      content = settingsModule("appearance", "opModAppearance");
      break;
    case "printing":
      content = settingsModule("printing", "sectionPrint");
      break;
    case "uploads":
      content = settingsModule("uploads", "opModUploads", <UploadsScreen t={t} />);
      break;
    case "camera":
      content = settingsModule("camera", "opModCamera");
      break;
    case "mirror":
      content = settingsModule("mirror", "sectionMirror");
      break;
    case "design":
      content = <DesignModule t={t} settings={settings} event={event} onEventChanged={eventChanged} onEdit={() => guard(() => props.onOpenEditor(event))} />;
      break;
    case "stats":
      content = <StatsScreen key={event.id} t={t} initialEventId={event.id} />;
      break;
    case "events":
      content = (
        <EventsModule
          key={event.id}
          t={t}
          event={event}
          events={events ?? []}
          onEventChanged={eventChanged}
          onDirty={setDirty}
          onReload={() => void reload()}
          onClosed={() => {
            onRefresh();
            toEvents();
          }}
          onOpenEvent={(e) => guard(() => props.onChoose(e, events ?? []))}
          onStats={() => go("stats")}
        />
      );
      break;
    case "limits":
      content = <LimitsModule key={event.id} t={t} event={event} onEventChanged={eventChanged} onDirty={setDirty} />;
      break;
    case "security":
      content = <SecurityModule t={t} />;
      break;
    case "diagnostics":
      content = <DiagnosticsModule t={t} mode={mode} eventId={event.id} onCalibrate={props.onOpenDiagnostics} />;
      break;
    default:
      content = <Home t={t} mode={mode} settings={settings} event={event} onStart={onStart} onOpen={go} />;
  }

  return (
    <div className="sh-panel">
      <Sidebar
        t={t}
        mode={mode}
        eventName={event.name}
        readOnly={readOnly}
        current={module}
        pendingUploads={props.pendingUploads}
        onSelect={go}
        onHome={() => (module === "home" ? onStart() : go("home"))}
        onChangeEvent={() => guard(toEvents)}
      />
      <main ref={main} className="sh-content">
        {content}
      </main>
      {leaving && (
        <ConfirmDialog
          title={t("opDiscardTitle")}
          body={t("opDiscardBody")}
          cancelLabel={t("opKeepEditing")}
          onCancel={() => setLeaving(null)}
          actions={[
            {
              label: t("opDiscard"),
              danger: true,
              onClick: () => {
                dirty.current = false;
                setLeaving(null);
                leaving();
              },
            },
          ]}
        />
      )}
    </div>
  );
}
