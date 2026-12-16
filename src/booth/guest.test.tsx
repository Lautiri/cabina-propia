// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { makeT } from "../lib/booth/i18n";
import { buildMachineConfig, initialState, type BoothState } from "../lib/booth/machine";
import { parseEffectiveSettings } from "../lib/booth/events";

vi.mock("../lib/booth/api", () => ({
  captureThumbnailUrl: vi.fn(async (id: number) => `blob:thumb-${id}`),
}));
vi.mock("../lib/media/api", () => ({ mediaBlobUrl: vi.fn(async () => "blob:clip") }));

import { GuestButton, GuestChip, Sticker } from "./GuestParts";
import ProgressRing from "./ProgressRing";
import {
  CapturingScreen,
  ClipProcessingScreen,
  CountdownScreen,
  ErrorScreen,
  IdleScreen,
  ProgressScreen,
  RecordingScreen,
  ReviewScreen,
  SelectScreen,
  ThanksScreen,
} from "./screens";

afterEach(cleanup);
const t = makeT("es");
const settings = parseEffectiveSettings({});
const config = buildMachineConfig(
  { countdownSeconds: 3, shotsPerSession: 3, delayBetweenShotsMs: 1000, maxRetakes: 2, inactivityTimeoutSeconds: 60, copies: 1 },
  3,
);

function st(patch: Partial<BoothState> = {}): BoothState {
  return { ...initialState(config), cameraOk: true, ...patch };
}

describe("guest primitives", () => {
  it("GuestButton renders variant, note and forwards clicks", () => {
    const onClick = vi.fn();
    render(
      <GuestButton variant="secondary" note="Te quedan 2" onClick={onClick}>
        Repetir
      </GuestButton>,
    );
    const b = screen.getByRole("button", { name: /Repetir/ });
    expect(b.className).toContain("g-btn");
    expect(b.className).toContain("secondary");
    expect(screen.getByText("Te quedan 2")).toBeTruthy();
    fireEvent.click(b);
    expect(onClick).toHaveBeenCalled();
  });

  it("GuestChip and Sticker show their content", () => {
    render(
      <>
        <GuestChip tone="live">Foto 1 de 3</GuestChip>
        <Sticker>Hola</Sticker>
      </>,
    );
    expect(screen.getByText("Foto 1 de 3").className).toContain("g-chip");
    expect(screen.getByText("Hola").className).toContain("g-sticker");
  });

  it("ProgressRing clamps and exposes progress", () => {
    render(<ProgressRing percent={140} label="7" />);
    const bar = screen.getByRole("progressbar");
    expect(bar.getAttribute("aria-valuenow")).toBe("100");
    expect(screen.getByText("7")).toBeTruthy();
  });
});

describe("capture screens", () => {
  it("idle starts the session on tap", () => {
    const send = vi.fn();
    render(<IdleScreen state={st()} settings={settings} t={t} send={send} />);
    fireEvent.click(screen.getByRole("button", { name: new RegExp(t("startCta")) }));
    expect(send).toHaveBeenCalledWith({ type: "start" });
  });

  it("idle is disabled with the blocking reason", () => {
    render(<IdleScreen state={st()} settings={settings} blocked={t("limitFleetLocked")} t={t} send={vi.fn()} />);
    const b = screen.getByRole("button") as HTMLButtonElement;
    expect(b.disabled).toBe(true);
    expect(b.textContent).toContain(t("limitFleetLocked"));
  });

  it("idle explains a missing camera", () => {
    render(<IdleScreen state={st({ cameraOk: false })} settings={settings} t={t} send={vi.fn()} />);
    expect((screen.getByRole("button") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(t("cameraUnavailable"))).toBeTruthy();
  });

  it("idle shows the branding title and the welcome text", () => {
    const s = parseEffectiveSettings({ welcomeText: "Bienvenidos", branding: { title: "Boda" } });
    render(<IdleScreen state={st()} settings={s} t={t} send={vi.fn()} />);
    expect(screen.getByText("Boda")).toBeTruthy();
    expect(screen.getByText("Bienvenidos")).toBeTruthy();
  });

  it("countdown shows the shot chip, the number and the cue", () => {
    render(<CountdownScreen state={st({ phase: "countdown", shotIndex: 1, countdownLeft: 2 })} settings={settings} t={t} send={vi.fn()} />);
    expect(screen.getByText(t("shotOf", { n: 2, total: 3 }))).toBeTruthy();
    expect(screen.getByText("2")).toBeTruthy();
    expect(screen.getByText(t("getReady"))).toBeTruthy();
  });

  it("countdown switches to the smile cue at 1", () => {
    render(<CountdownScreen state={st({ phase: "countdown", countdownLeft: 1 })} settings={settings} t={t} send={vi.fn()} />);
    expect(screen.getByText(t("smile"))).toBeTruthy();
  });

  it("capturing flashes only when enabled", () => {
    const on = render(<CapturingScreen state={st({ phase: "capturing" })} settings={{ ...settings, flash: true }} t={t} send={vi.fn()} />);
    expect(on.container.querySelector(".g-flash")).toBeTruthy();
    cleanup();
    const off = render(<CapturingScreen state={st({ phase: "capturing" })} settings={{ ...settings, flash: false }} t={t} send={vi.fn()} />);
    expect(off.container.querySelector(".g-flash")).toBeNull();
  });

  it("recording shows the label, ring and seconds left for video", () => {
    const state = st({ phase: "recording", clipProgress: 50, config: { ...config, experience: "video", videoSeconds: 10 } });
    render(<RecordingScreen state={state} settings={settings} t={t} send={vi.fn()} />);
    expect(screen.getByText(t("recording"))).toBeTruthy();
    expect(screen.getByText("5")).toBeTruthy();
    expect(screen.getByRole("progressbar")).toBeTruthy();
  });
});

describe("review and selection", () => {
  it("review accepts, retakes and can go back to the start", () => {
    const send = vi.fn();
    render(<ReviewScreen state={st({ phase: "reviewing", captureIds: [1, 2, 3] })} settings={settings} t={t} send={send} />);
    fireEvent.click(screen.getByRole("button", { name: new RegExp(t("retake")) }));
    fireEvent.click(screen.getByRole("button", { name: t("reviewAccept") }));
    fireEvent.click(screen.getByRole("button", { name: t("errBack") }));
    expect(send.mock.calls.map((c) => c[0].type)).toEqual(["retake", "accept", "reset"]);
    expect(screen.getByText(t("retakesLeft", { n: 2 }))).toBeTruthy();
  });

  it("review hides retake when none are left", () => {
    render(<ReviewScreen state={st({ phase: "reviewing", captureIds: [1], retakesUsed: 2 })} settings={settings} t={t} send={vi.fn()} />);
    expect(screen.queryByRole("button", { name: new RegExp(t("retake")) })).toBeNull();
  });

  it("select toggles photos and gates the confirmation", () => {
    const send = vi.fn();
    const { rerender } = render(
      <SelectScreen state={st({ phase: "selecting", captureIds: [1, 2, 3, 4], selected: [2] })} settings={settings} t={t} send={send} />,
    );
    const confirm = screen.getByRole("button", { name: t("selectConfirm") }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);
    expect(screen.getByText(t("selectProgress", { n: 1, total: 3 }))).toBeTruthy();
    const pressed = screen.getAllByRole("button", { pressed: true });
    expect(pressed).toHaveLength(1);
    fireEvent.click(screen.getAllByRole("button", { pressed: false })[0]);
    expect(send).toHaveBeenCalledWith({ type: "toggle", captureId: 1 });
    rerender(<SelectScreen state={st({ phase: "selecting", captureIds: [1, 2, 3, 4], selected: [1, 2, 3] })} settings={settings} t={t} send={send} />);
    fireEvent.click(screen.getByRole("button", { name: t("selectConfirm") }));
    expect(send).toHaveBeenCalledWith({ type: "confirmSelection" });
  });
});

describe("progress, thanks and errors", () => {
  it("processing a clip shows the ring and a friendly message", () => {
    render(<ClipProcessingScreen state={st({ phase: "processing", clipProgress: 30 })} settings={settings} t={t} send={vi.fn()} />);
    expect(screen.getByText(t("processingClip"))).toBeTruthy();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("30");
  });

  it("composing and printing show their message", () => {
    const { rerender } = render(<ProgressScreen state={st({ phase: "composing" })} settings={settings} t={t} send={vi.fn()} />);
    expect(screen.getByText(t("composing"))).toBeTruthy();
    rerender(<ProgressScreen state={st({ phase: "printing" })} settings={settings} t={t} send={vi.fn()} />);
    expect(screen.getByText(t("printing"))).toBeTruthy();
  });

  it("thanks puts the QR on a white card", () => {
    const qr = { status: "ready", shareUrl: "https://x", qrSvg: "<svg></svg>" } as never;
    const { container } = render(<ThanksScreen state={st({ phase: "thanks" })} settings={settings} t={t} send={vi.fn()} qr={qr} />);
    expect(screen.getByText(t("thanksTitle"))).toBeTruthy();
    expect(screen.getByRole("img", { name: t("shareScan") })).toBeTruthy();
    expect(container.querySelector(".g-qr-card svg")).toBeTruthy();
  });

  it("thanks shows the pending, offline and print warnings", () => {
    const { rerender } = render(<ThanksScreen state={st({ phase: "thanks" })} settings={settings} t={t} send={vi.fn()} qr={{ status: "pending" } as never} />);
    expect(screen.getByText(t("shareUploading"))).toBeTruthy();
    rerender(<ThanksScreen state={st({ phase: "thanks", printWarning: "paperOut" })} settings={settings} t={t} send={vi.fn()} qr={{ status: "offline" } as never} />);
    expect(screen.getByText(t("shareOffline"))).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain(t("warnPaperOut"));
  });

  it("thanks uses the custom text and phone", () => {
    const s = parseEffectiveSettings({ thanksText: "Nos vemos", phoneText: "11 5555" });
    render(<ThanksScreen state={st({ phase: "thanks" })} settings={s} t={t} send={vi.fn()} />);
    expect(screen.getByText("Nos vemos")).toBeTruthy();
    expect(screen.getByText("11 5555")).toBeTruthy();
  });

  it("error offers retry and back with the right message", () => {
    const send = vi.fn();
    render(<ErrorScreen state={st({ phase: "error", error: "compose" })} settings={settings} t={t} send={send} />);
    expect(screen.getByRole("alert").textContent).toContain(t("errCompose"));
    fireEvent.click(screen.getByRole("button", { name: t("errRetry") }));
    fireEvent.click(screen.getByRole("button", { name: t("errBack") }));
    expect(send.mock.calls.map((c) => c[0].type)).toEqual(["retry", "reset"]);
  });
});
