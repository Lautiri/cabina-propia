// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { makeT } from "../../lib/booth/i18n";
import { DEFAULT_SETTINGS } from "../../lib/booth/settings";
import { makeEvent } from "./testEvent";

const state = vi.hoisted(() => ({ autoStart: false, active: false, mode: "booth", slots: 0, layouts: [] as { id: string; photo_count: number }[] }));
const count = vi.hoisted(() => vi.fn());
vi.mock("../../lib/booth/templateApi", () => ({ effectivePhotoCount: count }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    const events = [{ ...makeEvent({ id: 1, name: "Boda Ana" }), status: state.active ? "active" : "draft" }];
    if (cmd === "list_events") return events;
    if (cmd === "get_api_config") return { baseUrl: "", keyLabel: "", hasKey: false };
    return null;
  }),
  Channel: class {},
}));
vi.mock("../../lib/booth/api", () => ({
  loadSettings: async () => ({ ...DEFAULT_SETTINGS, autoStartLastMode: state.autoStart }),
}));
vi.mock("../../lib/booth/events", async (original) => ({
  ...(await original<typeof import("../../lib/booth/events")>()),
  loadEffectiveSettings: async () => {
    const real = await original<typeof import("../../lib/booth/events")>();
    return real.parseEffectiveSettings({ ...DEFAULT_SETTINGS, eventId: state.active ? 1 : null });
  },
  getStartGate: async () => ({ allowed: true, reason: null }),
}));
vi.mock("../../lib/mirror/api", () => ({ loadScript: async () => ({ intro: [], perShot: [] }), loadLastMode: async () => state.mode, rememberMode: async () => undefined }));
vi.mock("../../lib/booth/uploads", () => ({ getUploadCounts: async () => ({ pending: 0 }), subscribeUploads: () => () => undefined }));
vi.mock("../../lib/camera", () => ({ listCameras: async () => [] }));
vi.mock("../../lib/compositor", () => ({ listLayouts: async () => state.layouts }));
vi.mock("../../lib/fleet", () => ({ reportFleetState: () => undefined }));
vi.mock("../manual/ManualConsole", () => ({ default: ({ onClose }: { onClose: () => void }) => <button onClick={onClose}>leave console</button> }));
vi.mock("../TriggerDiagnostics", () => ({ default: ({ onClose }: { onClose: () => void }) => <button onClick={onClose}>leave diagnostics</button> }));
vi.mock("../editor/DesignEditor", () => ({
  DesignEditor: ({ event, onClose, onSaved }: { event: { name: string }; onClose: () => void; onSaved: () => void }) => (
    <>
      <button onClick={onClose}>leave editor of {event.name}</button>
      <button onClick={onSaved}>store design</button>
    </>
  ),
}));
vi.mock("../../mirror/MirrorGuest", () => ({ default: () => <p>guest screen</p>, MirrorGuest: () => <p>guest screen</p> }));
vi.mock("../LivePreview", () => ({ default: () => null }));
vi.mock("../useShareQr", () => ({ useShareQr: () => ({ status: "none" }) }));
vi.mock("../useBooth", () => ({
  useBooth: (_settings: unknown, slots: number) => {
    state.slots = slots;
    return { state: { phase: "idle" }, send: () => undefined };
  },
}));
vi.mock("../screens", () => {
  const Empty = () => null;
  return {
    IdleScreen: () => <p>guest screen</p>,
    CapturingScreen: Empty,
    ClipProcessingScreen: Empty,
    ClipReviewScreen: Empty,
    CountdownScreen: Empty,
    ErrorScreen: Empty,
    ProgressScreen: Empty,
    RecordingScreen: Empty,
    ReviewScreen: Empty,
    SelectScreen: Empty,
    ThanksScreen: Empty,
    printWarningText: () => null,
  };
});

import BoothApp from "../BoothApp";

const t = makeT("es");
const shortcut = () => fireEvent.keyDown(window, { key: "O", ctrlKey: true, shiftKey: true });
/** The shortcut listener is attached by an effect, so press until the operator panel shows up. */
const openWithShortcut = () =>
  waitFor(() => {
    shortcut();
    expect(screen.queryByText("guest screen")).toBeNull();
  });

beforeEach(() => {
  state.autoStart = false;
  state.active = false;
  state.mode = "booth";
  state.slots = 0;
  state.layouts = [];
  count.mockReset().mockResolvedValue(3);
});
afterEach(cleanup);

describe("BoothApp routing", () => {
  it("opens on the mode chooser without any dialog", async () => {
    render(<BoothApp />);
    expect(await screen.findByRole("button", { name: /Cabina/ })).toBeTruthy();
    shortcut();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it.each(["booth", "mirror"])("goes from the %s guest screen straight to the event panel with the shortcut", async (mode) => {
    state.mode = mode;
    state.autoStart = true;
    state.active = true;
    render(<BoothApp />);
    expect(await screen.findByText("guest screen")).toBeTruthy();
    await openWithShortcut();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByRole("heading", { name: "Boda Ana" })).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: t(mode === "mirror" ? "opStartMirror" : "opStartBooth") })[0]);
    expect(await screen.findByText("guest screen")).toBeTruthy();
  });

  it("goes to the event list with the corner taps when no event is open", async () => {
    state.autoStart = true;
    render(<BoothApp />);
    await screen.findByText("guest screen");
    await waitFor(() => {
      for (let i = 0; i < 5; i++) fireEvent.pointerDown(window, { clientX: 5, clientY: 5 });
      expect(screen.queryByText("guest screen")).toBeNull();
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByRole("searchbox")).toBeTruthy();
  });

  const click = async (name: string | RegExp) => fireEvent.click(await screen.findByRole("button", { name }));
  const openPanel = async () => {
    state.autoStart = true;
    state.active = true;
    render(<BoothApp />);
    await screen.findByText("guest screen");
    await openWithShortcut();
    await screen.findByRole("heading", { name: "Boda Ana" });
  };

  it("comes back to the panel from the manual console", async () => {
    await openPanel();
    await click(t("opGroupPhotos"));
    await click(t("opModGallery"));
    await click("leave console");
    expect(await screen.findByRole("heading", { name: "Boda Ana" })).toBeTruthy();
  });

  it("comes back to the same module from the trigger diagnostics", async () => {
    state.mode = "mirror";
    await openPanel();
    await click(new RegExp(t("opGroupEquipment")));
    await click(t("opModDiagnostics"));
    await click(t("opCalibrate"));
    await click("leave diagnostics");
    expect(await screen.findByRole("heading", { name: t("opModDiagnostics") })).toBeTruthy();
  });

  it("comes back to the design module from the editor", async () => {
    await openPanel();
    await click(t("opGroupConfigureBooth"));
    await click(t("designSection"));
    await click(t("opEditDesign"));
    await click("leave editor of Boda Ana");
    expect(await screen.findByRole("heading", { name: t("designSection") })).toBeTruthy();
  });

  it("offers the photos the event really prints", async () => {
    state.active = true;
    state.autoStart = true;
    count.mockResolvedValue(5);
    render(<BoothApp />);
    await screen.findByText("guest screen");
    expect(state.slots).toBe(5);
    expect(count).toHaveBeenCalledWith(1, DEFAULT_SETTINGS.layoutId);
  });

  it.each([
    ["the layout count", [{ id: DEFAULT_SETTINGS.layoutId, photo_count: 4 }], 4],
    ["three without the layout", [], 3],
  ])("falls back to %s when the count cannot be read", async (_name, layouts, expected) => {
    state.autoStart = true;
    state.layouts = layouts;
    count.mockRejectedValue("db locked");
    render(<BoothApp />);
    await screen.findByText("guest screen");
    expect(state.slots).toBe(expected);
  });

  it("re-reads the count after the design is stored", async () => {
    await openPanel();
    await click(t("opGroupConfigureBooth"));
    await click(t("designSection"));
    await click(t("opEditDesign"));
    count.mockResolvedValue(2);
    await click("store design");
    await click("leave editor of Boda Ana");
    // From a module the sidebar entry opens the event home, and from there it starts the booth.
    const start = async () => fireEvent.click((await screen.findAllByRole("button", { name: t("opStartBooth") }))[0]);
    await start();
    await start();
    await screen.findByText("guest screen");
    await waitFor(() => expect(state.slots).toBe(2));
  });

  const openQuickSettings = async () => {
    state.autoStart = true;
    state.active = true;
    render(<BoothApp />);
    await screen.findByText("guest screen");
    await click(t("quickOpen"));
  };

  it("goes to the event panel from the quick settings", async () => {
    await openQuickSettings();
    await click(t("quickExit"));
    expect(await screen.findByRole("heading", { name: "Boda Ana" })).toBeTruthy();
  });

  it("edits the design from the quick settings and then lands on the design module", async () => {
    await openQuickSettings();
    await click(t("quickEditDesign"));
    await click("leave editor of Boda Ana");
    expect(await screen.findByRole("heading", { name: t("designSection") })).toBeTruthy();
  });
});
