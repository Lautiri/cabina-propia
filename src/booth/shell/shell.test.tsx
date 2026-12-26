// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { makeT } from "../../lib/booth/i18n";
import { parseEffectiveSettings, type EventRecord } from "../../lib/booth/events";
import { DEFAULT_SETTINGS } from "../../lib/booth/settings";
import { makeEvent } from "./testEvent";

const calls: [string, Record<string, unknown>][] = [];
let events: EventRecord[] = [];
let failActivate: string | null = null;

const handlers: Record<string, (args: any) => unknown> = {
  list_events: () => events,
  list_layouts: () => [{ id: "10X15-1", name: "Tira", photo_count: 3 }],
  switch_active_event: ({ id }) => {
    if (failActivate) throw new Error(failActivate);
    events = events.map((e) => (e.id === id ? { ...e, status: "active" } : e.status === "active" ? { ...e, status: "draft" } : e));
    return events.find((e) => e.id === id);
  },
  update_event: ({ id, input }) => {
    events = events.map((e) => (e.id === id ? { ...e, ...input } : e));
    return events.find((e) => e.id === id);
  },
  assign_event_design: ({ eventId, remoteId }) => {
    events = events.map((e) => (e.id === eventId ? { ...e, designRemoteId: remoteId } : e));
    return events.find((e) => e.id === eventId);
  },
  operator_pin_is_default: () => true,
  get_api_config: () => ({ baseUrl: "", keyLabel: "", hasKey: false }),
  close_event: ({ id }) => {
    events = events.map((e) => (e.id === id ? { ...e, status: "closed" } : e));
    return events.find((e) => e.id === id);
  },
  create_event: ({ input }) => {
    const e = makeEvent({ ...input, id: 99 });
    events = [...events, e];
    return e;
  },
  update_event_overrides: ({ eventId }) => events.find((e) => e.id === eventId),
  save_booth_settings: ({ settings }) => settings,
  list_remote_designs: () => ({ items: [{ id: "d9", name: "Fiesta azul", theme: "Azul", date: "", category: null, cached: true, stale: false, version: 1 }], offline: false }),
  get_event_stats: () => ({ sessionsTotal: 48, shotsTotal: 144, printsTotal: 61, uploadsDone: 44 }),
  pre_event_check: () => ({ ready: true, items: [{ id: "printer", level: "warn", reason: "low_ink", detail: null }] }),
};

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push([cmd, args]);
    return handlers[cmd]?.(args) ?? null;
  }),
  Channel: class {},
}));

import OperatorShell, { type ShellRoute } from "./OperatorShell";
import type { ModuleId } from "./nav";

const t = makeT("es");
const called = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const onStart = vi.fn();
const onMode = vi.fn();

function Harness({ start }: { start: ShellRoute }) {
  const [route, setRoute] = useState<ShellRoute>(start);
  const [mode, setMode] = useState<"booth" | "mirror">("booth");
  return (
    <OperatorShell
      t={t}
      settings={DEFAULT_SETTINGS}
      flow={parseEffectiveSettings(DEFAULT_SETTINGS)}
      route={route}
      setRoute={setRoute}
      mode={mode}
      setMode={(m) => {
        onMode(m);
        setMode(m);
      }}
      deviceId={undefined}
      pendingUploads={2}
      onSaved={() => undefined}
      onRefresh={() => undefined}
      onStart={onStart}
      onOpenManual={() => undefined}
      onOpenDiagnostics={() => undefined}
      onOpenEditor={() => undefined}
    />
  );
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });

beforeEach(() => {
  calls.length = 0;
  failActivate = null;
  events = [makeEvent({ id: 1, name: "Boda Ana" }), makeEvent({ id: 2, name: "Cumple Leo" })];
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("mode and event", () => {
  it("goes from the mode to the event list and opens the picked event", async () => {
    render(<Harness start={{ screen: "mode" }} />);
    fireEvent.click(button(/Espejo/));
    expect(onMode).toHaveBeenCalledWith("mirror");
    fireEvent.click(await screen.findByRole("button", { name: /Boda Ana/ }));
    await screen.findByRole("heading", { name: "Boda Ana" });
    expect(called("switch_active_event")).toEqual([{ id: 1 }]);
  });

  it("filters the list by name", async () => {
    render(<Harness start={{ screen: "events" }} />);
    await screen.findByRole("button", { name: /Boda Ana/ });
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "leo" } });
    expect(screen.queryByRole("button", { name: /Boda Ana/ })).toBeNull();
    expect(button(/Cumple Leo/)).toBeTruthy();
  });

  it("switches to another event without asking and without finishing the open one", async () => {
    events = [{ ...events[0], status: "active", hasData: true }, events[1]];
    render(<Harness start={{ screen: "events" }} />);
    fireEvent.click(await screen.findByRole("button", { name: /Cumple Leo/ }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await screen.findByRole("heading", { name: "Cumple Leo" });
    expect(called("close_event")).toEqual([]);
    expect(called("switch_active_event")).toEqual([{ id: 2 }]);
  });

  it("marks an event with data that is not active as paused, not as new", async () => {
    events = [{ ...events[0], hasData: true }, events[1]];
    render(<Harness start={{ screen: "events" }} />);
    expect((await screen.findByRole("button", { name: /Boda Ana/ })).textContent).toContain(t("opBadgePaused"));
    expect(button(/Cumple Leo/).textContent).not.toContain(t("opBadgePaused"));
  });

  it("opens a finished event read-only, without start or activation", async () => {
    events = [makeEvent({ id: 3, name: "Viejo", status: "closed" })];
    render(<Harness start={{ screen: "events" }} />);
    fireEvent.click(await screen.findByRole("button", { name: /Viejo/ }));
    await screen.findByText(t("opFinishedTitle"));
    expect(screen.queryByRole("button", { name: t("opStartBooth") })).toBeNull();
    expect(screen.queryByRole("button", { name: t("opGroupConfigureBooth") })).toBeNull();
    expect(called("switch_active_event")).toEqual([]);
  });

  it("shows an activation error and stays on the list", async () => {
    failActivate = "boom";
    render(<Harness start={{ screen: "events" }} />);
    fireEvent.click(await screen.findByRole("button", { name: /Boda Ana/ }));
    expect((await screen.findByRole("alert")).textContent).toContain("boom");
    expect(screen.getByRole("searchbox")).toBeTruthy();
  });

  it("creates an event with only a name and opens it", async () => {
    render(<Harness start={{ screen: "create" }} />);
    fireEvent.click(button(t("opCreateSubmit")));
    expect(called("create_event")).toEqual([]);
    expect(screen.getByText(t("errRequired"))).toBeTruthy();
    await waitFor(() => expect(called("list_layouts").length).toBeGreaterThan(0));
    fireEvent.change(screen.getByLabelText(t("opName")), { target: { value: "15 de Martina" } });
    fireEvent.click(button(t("opCreateSubmit")));
    await screen.findByRole("heading", { name: "15 de Martina" });
    expect(called("create_event")[0]).toMatchObject({ input: { name: "15 de Martina" } });
    expect(called("switch_active_event")).toEqual([{ id: 99 }]);
  });
});

describe("panel", () => {
  const panel = (module: ModuleId = "home") => {
    events = [{ ...events[0], status: "active" }];
    render(<Harness start={{ screen: "panel", eventId: 1, module }} />);
  };

  it("starts the booth from the home, with real numbers and the pre-event check", async () => {
    panel();
    expect(await screen.findByText("144")).toBeTruthy();
    expect(await screen.findByText(t("checkPrinterLowInk"))).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: new RegExp(t("opStartBooth")) })[0]);
    expect(onStart).toHaveBeenCalled();
    fireEvent.click(button(t("opResolve")));
    expect(await screen.findByRole("heading", { name: t("sectionPrint") })).toBeTruthy();
  });

  it("keeps one menu group open at a time", async () => {
    panel();
    const configure = await screen.findByRole("button", { name: t("opGroupConfigureBooth") });
    const equipment = button(new RegExp(t("opGroupEquipment")));
    expect(configure.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(configure);
    expect(configure.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(equipment);
    expect(configure.getAttribute("aria-expanded")).toBe("false");
    expect(equipment.getAttribute("aria-expanded")).toBe("true");
    expect(screen.queryByRole("button", { name: t("sectionMirror") })).toBeNull();
  });

  it("saves a value on the event, or on the booth when the general scope is chosen", async () => {
    panel("session");
    const more = await screen.findByRole("button", { name: `${t("countdownSeconds")}: más` });
    fireEvent.click(more);
    fireEvent.click(button(t("opSave")));
    await waitFor(() => expect(called("update_event_overrides")).toEqual([{ eventId: 1, patch: { countdownSeconds: 4 } }]));
    expect(called("save_booth_settings")).toEqual([]);

    fireEvent.click(button(t("opScopeGeneral")));
    fireEvent.click(button(`${t("countdownSeconds")}: menos`));
    fireEvent.click(button(t("opSave")));
    await waitFor(() => expect(called("save_booth_settings").length).toBe(1));
    expect(called("save_booth_settings")[0]).toMatchObject({ settings: { countdownSeconds: 2 } });
  });

  it("asks before leaving unsaved changes", async () => {
    panel("session");
    fireEvent.click(await screen.findByRole("button", { name: `${t("countdownSeconds")}: más` }));
    fireEvent.click(button(t("opChangeEvent")));
    const dialog = screen.getByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: t("opDiscard") }));
    expect(await screen.findByRole("searchbox")).toBeTruthy();
  });

  it("saves the event's own data", async () => {
    panel("events");
    fireEvent.change(await screen.findByLabelText(t("eventName")), { target: { value: "Boda de Ana" } });
    fireEvent.click(button(t("opSave")));
    await waitFor(() => expect(called("update_event")[0]).toMatchObject({ id: 1, input: { name: "Boda de Ana" } }));
  });

  it("closes the event only after confirming", async () => {
    panel("events");
    fireEvent.click(await screen.findByRole("button", { name: t("closeEvent") }));
    expect(called("close_event")).toEqual([]);
    fireEvent.click(button(t("confirmClose")));
    expect(await screen.findByRole("searchbox")).toBeTruthy();
    expect(called("close_event")[0]).toMatchObject({ id: 1 });
  });

  it("does not offer deleting an event that has data", async () => {
    events = [{ ...events[0], status: "active" }, { ...events[1], hasData: true }, makeEvent({ id: 3, name: "Nuevo" })];
    render(<Harness start={{ screen: "panel", eventId: 1, module: "events" }} />);
    expect(await screen.findByRole("button", { name: `${t("deleteEvent")}: Nuevo` })).toBeTruthy();
    expect(screen.queryByRole("button", { name: `${t("deleteEvent")}: Cumple Leo` })).toBeNull();
  });

  it("saves the limits on the event", async () => {
    panel("limits");
    fireEvent.change(await screen.findByLabelText(t("maxPrints")), { target: { value: "150" } });
    fireEvent.click(button(t("opSave")));
    await waitFor(() => expect(called("update_event")[0]).toMatchObject({ id: 1, input: { maxPrints: 150 } }));
  });

  it("assigns a design to the event", async () => {
    panel("design");
    fireEvent.click(await screen.findByRole("button", { name: /Fiesta azul/ }));
    await waitFor(() => expect(called("assign_event_design")).toEqual([{ eventId: 1, remoteId: "d9" }]));
  });

  it("changes the PIN", async () => {
    panel("security");
    fireEvent.change(await screen.findByLabelText(t("currentPin")), { target: { value: "1234" } });
    fireEvent.change(screen.getByLabelText(t("newPin")), { target: { value: "5678" } });
    fireEvent.click(button(t("changePin")));
    expect(await screen.findByText(t("pinChanged"))).toBeTruthy();
    expect(called("change_operator_pin")).toEqual([{ current: "1234", new: "5678" }]);
  });
});
