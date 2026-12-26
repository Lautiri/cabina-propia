// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { makeT } from "../../lib/booth/i18n";
import { DEFAULT_SETTINGS } from "../../lib/booth/settings";
import { makeEvent } from "./testEvent";

const state = vi.hoisted(() => ({ autoStart: false, active: false }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    const events = [{ ...makeEvent({ id: 1, name: "Boda Ana" }), status: state.active ? "active" : "draft" }];
    if (cmd === "list_events") return events;
    if (cmd === "verify_operator_pin") return true;
    return null;
  }),
  Channel: class {},
}));
vi.mock("../../lib/booth/api", () => ({
  loadSettings: async () => ({ ...DEFAULT_SETTINGS, autoStartLastMode: state.autoStart }),
  verifyOperatorPin: async () => true,
}));
vi.mock("../../lib/booth/events", async (original) => ({
  ...(await original<typeof import("../../lib/booth/events")>()),
  loadEffectiveSettings: async () => {
    const real = await original<typeof import("../../lib/booth/events")>();
    return real.parseEffectiveSettings({ ...DEFAULT_SETTINGS, eventId: state.active ? 1 : null });
  },
  getStartGate: async () => ({ allowed: true, reason: null }),
}));
vi.mock("../../lib/mirror/api", () => ({ loadScript: async () => ({ intro: [], perShot: [] }), loadLastMode: async () => "booth", rememberMode: async () => undefined }));
vi.mock("../../lib/booth/uploads", () => ({ getUploadCounts: async () => ({ pending: 0 }), subscribeUploads: () => () => undefined }));
vi.mock("../../lib/camera", () => ({ listCameras: async () => [] }));
vi.mock("../../lib/compositor", () => ({ listLayouts: async () => [] }));
vi.mock("../../lib/fleet", () => ({ reportFleetState: () => undefined }));
vi.mock("../LivePreview", () => ({ default: () => null }));
vi.mock("../useShareQr", () => ({ useShareQr: () => ({ status: "none" }) }));
vi.mock("../useBooth", () => ({ useBooth: () => ({ state: { phase: "idle" }, send: () => undefined }) }));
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
  };
});

import BoothApp from "../BoothApp";

const t = makeT("es");
const shortcut = () => fireEvent.keyDown(window, { key: "O", ctrlKey: true, shiftKey: true });

beforeEach(() => {
  state.autoStart = false;
  state.active = false;
});
afterEach(cleanup);

describe("BoothApp routing", () => {
  it("opens on the mode chooser without asking for the PIN", async () => {
    render(<BoothApp />);
    expect(await screen.findByRole("button", { name: /Cabina/ })).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    shortcut();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("auto-starts the guest screen and needs the PIN to come back to the event panel", async () => {
    state.autoStart = true;
    state.active = true;
    render(<BoothApp />);
    expect(await screen.findByText("guest screen")).toBeTruthy();
    shortcut();
    for (const d of ["1", "2", "3", "4"]) fireEvent.click(screen.getByRole("button", { name: d }));
    fireEvent.click(screen.getByRole("button", { name: t("pinEnter") }));
    expect(await screen.findByRole("heading", { name: "Boda Ana" })).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: t("opStartBooth") })[0]);
    expect(await screen.findByText("guest screen")).toBeTruthy();
  });

  it("goes to the event list after the PIN when no event is open", async () => {
    state.autoStart = true;
    render(<BoothApp />);
    await screen.findByText("guest screen");
    shortcut();
    for (const d of ["1", "2", "3", "4"]) fireEvent.click(screen.getByRole("button", { name: d }));
    fireEvent.click(screen.getByRole("button", { name: t("pinEnter") }));
    expect(await screen.findByRole("searchbox")).toBeTruthy();
  });
});
