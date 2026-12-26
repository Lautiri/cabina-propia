// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { makeT } from "../lib/booth/i18n";
import { buildMachineConfig, initialState, type BoothState } from "../lib/booth/machine";
import { parseEffectiveSettings } from "../lib/booth/events";
import type { QrState } from "../lib/booth/shareQr";

vi.mock("../lib/booth/api", () => ({
  captureThumbnailUrl: vi.fn(async (id: number) => `blob:thumb-${id}`),
  loadSettings: vi.fn(async () => ({})),
  saveSettings: vi.fn(async () => ({ ok: true })),
}));
vi.mock("../lib/media/api", () => ({ mediaBlobUrl: vi.fn(async () => "blob:clip") }));
const h = vi.hoisted(() => ({ videoQr: { status: "off" } as unknown, updates: vi.fn(async () => ({})) }));
vi.mock("./useShareQr", () => ({ useShareQr: () => h.videoQr }));
vi.mock("./useEventOverlay", () => ({ useEventOverlay: () => "data:image/png;base64,xx" }));
vi.mock("./LivePreview", () => ({ default: () => <div data-testid="preview" /> }));
vi.mock("../lib/booth/events", async (orig) => ({
  ...(await orig<typeof import("../lib/booth/events")>()),
  updateEventOverrides: h.updates,
}));

import SessionShow from "./SessionShow";
import GuestBooth from "./GuestBooth";
import { CountdownScreen, IdleScreen } from "./screens";

const t = makeT("es");
const flow = parseEffectiveSettings({ eventId: 3 });
const config = buildMachineConfig({ ...flow, printShowSeconds: 45, sessionVideo: true }, 3);
const st = (patch: Partial<BoothState> = {}): BoothState => ({ ...initialState(config), ...patch });
const ready = (extra: object = {}) => ({ status: "ready", compositionId: 1, shareUrl: "u", qrSvg: "<svg></svg>", ...extra }) as QrState;
const show = (patch: Partial<React.ComponentProps<typeof SessionShow>> = {}) => (
  <SessionShow
    t={t}
    since={0}
    durationMs={45_000}
    slideMs={4000}
    captureIds={[1, 2]}
    video={null}
    qr={{ status: "off" }}
    videoQr={{ status: "off" }}
    warning={null}
    onDone={() => undefined}
    {...patch}
  />
);
const flush = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));
const advance = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

beforeEach(() => vi.useFakeTimers({ now: 0 }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  h.videoQr = { status: "off" };
});

describe("print show", () => {
  it("counts down and rotates through the photos", async () => {
    const { container } = render(show());
    await flush();
    expect(screen.getByText(t("printingTitle"))).toBeTruthy();
    expect(screen.getByText(t("secondsLeft", { n: 45 }))).toBeTruthy();
    const active = () => container.querySelector(".g-slide.on img")?.getAttribute("src");
    expect(active()).toBe("blob:thumb-1");
    await advance(4000);
    expect(active()).toBe("blob:thumb-2");
    expect(screen.getByText(t("secondsLeft", { n: 41 }))).toBeTruthy();
    await advance(40_000);
    expect(screen.getByText(t("secondLeft"))).toBeTruthy();
  });

  it("adds the session video as a slide when it is ready", async () => {
    const video = { jobId: 1, mediaId: 2, kind: "video" as const, width: 4, height: 3, uploadId: 3 };
    const { container } = render(show({ video }));
    await flush();
    await advance(8000);
    expect(container.querySelector(".g-slide.on video")).toBeTruthy();
    expect(screen.getByText(t("slideVideo"))).toBeTruthy();
  });

  it("shows a warning instead of claiming it is printing, and leaves early on done", () => {
    const onDone = vi.fn();
    render(show({ warning: t("warnPaperOut"), onDone }));
    expect(screen.queryByText(t("printingTitle"))).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain(t("warnPaperOut"));
    fireEvent.click(screen.getByRole("button", { name: t("showDone") }));
    expect(onDone).toHaveBeenCalled();
  });

  it("shows two labeled codes, or one when the share covers the session", () => {
    const { rerender } = render(show({ qr: ready(), videoQr: ready() }));
    expect(screen.getByRole("img", { name: t("qrPhotos") })).toBeTruthy();
    expect(screen.getByRole("img", { name: t("qrVideo") })).toBeTruthy();
    rerender(show({ qr: ready({ coversSession: true }), videoQr: ready(), video: { jobId: 1, mediaId: 2, kind: "video", width: 4, height: 3, uploadId: 3 } }));
    expect(screen.getAllByRole("img")).toHaveLength(1);
    expect(screen.getByText(t("shareScanBoth"))).toBeTruthy();
  });

  it("promises the video in a single code only when there is one", () => {
    const covering = ready({ coversSession: true });
    const { rerender } = render(show({ qr: covering }));
    expect(screen.queryByText(t("shareScanBoth"))).toBeNull();
    expect(screen.getByText(t("shareScan"))).toBeTruthy();
    rerender(show({ qr: covering, video: { jobId: 1, mediaId: 2, kind: "video", width: 4, height: 3, uploadId: 3 } }));
    expect(screen.getByText(t("shareScanBoth"))).toBeTruthy();
  });

  it("never says anything is printing when nothing prints", () => {
    render(show({ printing: false }));
    expect(screen.queryByText(t("printingTitle"))).toBeNull();
    expect(screen.getByText(t("thanksTitle"))).toBeTruthy();
  });

  it("keeps the pending and offline states", () => {
    const { rerender } = render(show({ qr: { status: "pending", compositionId: 1, since: 0 } }));
    expect(screen.getByText(t("shareUploading"))).toBeTruthy();
    rerender(show({ qr: { status: "offline", compositionId: 1 } }));
    expect(screen.getByText(t("shareOffline"))).toBeTruthy();
  });
});

describe("waiting and countdown screens", () => {
  it("uses the configured button text, welcome title and design art", () => {
    const s = parseEffectiveSettings({ startText: "Dale", welcomeText: "Todos adentro" });
    const { container } = render(<IdleScreen state={st()} settings={s} art="data:x" t={t} send={vi.fn()} />);
    expect(screen.getByText("Dale")).toBeTruthy();
    expect(screen.getByText("Todos adentro").className).toContain("g-idle-title");
    expect(container.querySelector(".g-idle-art img")?.getAttribute("src")).toBe("data:x");
  });

  it("shows the recording chip only while the video records", () => {
    const { rerender } = render(<CountdownScreen state={st({ phase: "countdown", countdownLeft: 3 })} settings={flow} t={t} send={vi.fn()} />);
    expect(screen.queryByText(t("recordingSession"))).toBeNull();
    rerender(<CountdownScreen state={st({ phase: "countdown", countdownLeft: 3, videoRecording: true })} settings={flow} t={t} send={vi.fn()} />);
    expect(screen.getByText(t("recordingSession"))).toBeTruthy();
  });
});

describe("guest booth quick settings", () => {
  const props = () => ({
    state: st(),
    flow,
    send: vi.fn(),
    deviceId: undefined,
    active: true,
    blocked: null,
    qr: { status: "off" } as QrState,
    onCameraStatus: vi.fn(),
    onApplied: vi.fn(),
    onEditDesign: vi.fn(),
    onExit: vi.fn(),
  });
  const openPanel = async () => {
    fireEvent.click(screen.getByRole("button", { name: t("quickOpen") }));
    await flush();
  };

  it("themes the root and opens the panel from the arrow without starting a session", () => {
    const p = props();
    const { container } = render(<GuestBooth {...p} />);
    expect((container.firstChild as HTMLElement).style.getPropertyValue("--th-bg")).toBe("#b80d1a");
    fireEvent.click(screen.getByRole("button", { name: t("quickOpen") }));
    expect(screen.getByRole("dialog", { name: t("quickOpen") })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: new RegExp(t("startCta")) }));
    expect(p.send).not.toHaveBeenCalled();
  });

  it("applies a change live, saves it on the event and offers design and panel", async () => {
    const p = props();
    render(<GuestBooth {...p} />);
    await openPanel();
    fireEvent.change(screen.getByLabelText(t("quickButtonText")), { target: { value: "Dale" } });
    expect(screen.getByRole("button", { name: /Dale$/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: `${t("quickMore")} ${t("quickCountdown")}` }));
    await advance(500);
    expect(h.updates).toHaveBeenCalledWith(3, { startText: "Dale", countdownSeconds: 4 });
    expect(p.onApplied).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: t("quickEditDesign") }));
    await flush();
    expect(p.onEditDesign).toHaveBeenCalled();
    await openPanel();
    fireEvent.click(screen.getByRole("button", { name: t("quickExit") }));
    await flush();
    expect(p.onExit).toHaveBeenCalled();
  });

  it("shows a save error", async () => {
    h.updates.mockRejectedValueOnce(new Error("locked"));
    render(<GuestBooth {...props()} />);
    await openPanel();
    fireEvent.click(screen.getByRole("button", { name: `${t("quickMore")} ${t("quickCountdown")}` }));
    await advance(500);
    expect(screen.getByRole("alert").textContent).toContain(t("quickSaveError"));
  });

  it("space advances the session, once per press", () => {
    const p = props();
    render(<GuestBooth {...p} />);
    // Prevented, so a focused button is not pressed as well.
    expect(fireEvent.keyDown(window, { key: " " })).toBe(false);
    fireEvent.keyDown(window, { key: " ", repeat: true });
    fireEvent.keyDown(window, { key: " ", ctrlKey: true });
    fireEvent.keyDown(window, { key: "a" });
    expect(p.send.mock.calls).toEqual([[{ type: "advance" }]]);
  });

  it("space only types while the quick panel is open", async () => {
    const p = props();
    render(<GuestBooth {...p} />);
    await openPanel();
    expect(fireEvent.keyDown(screen.getByLabelText(t("quickButtonText")), { key: " " })).toBe(true);
    expect(p.send).not.toHaveBeenCalled();
  });

  it("space does not start a blocked booth, but a running session goes on", () => {
    const p = props();
    const { rerender } = render(<GuestBooth {...p} blocked="x" />);
    fireEvent.keyDown(window, { key: " " });
    expect(p.send).not.toHaveBeenCalled();
    rerender(<GuestBooth {...p} blocked="x" state={st({ phase: "reviewing", captureIds: [1, 2, 3] })} />);
    fireEvent.keyDown(window, { key: " " });
    expect(p.send).toHaveBeenCalledWith({ type: "advance" });
  });

  it("hides the arrow outside the waiting screen", () => {
    render(<GuestBooth {...props()} state={st({ phase: "countdown", countdownLeft: 2 })} />);
    expect(screen.queryByRole("button", { name: t("quickOpen") })).toBeNull();
  });
});
