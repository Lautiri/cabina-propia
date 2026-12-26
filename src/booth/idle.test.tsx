// @vitest-environment jsdom
/** Operator overlays on the waiting screen must never stay open and block guests. */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { makeT } from "../lib/booth/i18n";
import { parseEffectiveSettings } from "../lib/booth/events";

vi.mock("../lib/booth/api", () => ({
  loadSettings: vi.fn(async () => ({})),
  saveSettings: vi.fn(async () => ({ ok: true })),
}));
const h = vi.hoisted(() => ({ updates: vi.fn(async () => ({})) }));
vi.mock("../lib/booth/events", async (orig) => ({
  ...(await orig<typeof import("../lib/booth/events")>()),
  updateEventOverrides: h.updates,
}));

import QuickAccess, { useQuickSettings } from "./QuickSettings";

const t = makeT("es");
const flow = parseEffectiveSettings({ eventId: 3 });
const advance = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

function Quick() {
  const quick = useQuickSettings(flow, () => undefined);
  return <QuickAccess t={t} quick={quick} onEditDesign={() => undefined} onExit={() => undefined} />;
}
const openPanel = async () => {
  click(t("quickOpen"));
  await advance(0);
};

beforeEach(() => vi.useFakeTimers({ now: 0 }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  h.updates.mockClear();
});

describe("idle operator overlays", () => {
  it("opens the panel straight from the arrow", async () => {
    render(<Quick />);
    await openPanel();
    expect(screen.getByRole("dialog", { name: t("quickOpen") })).toBeTruthy();
  });

  it("counts the minute again from each touch or key", async () => {
    render(<Quick />);
    await openPanel();
    await advance(50_000);
    fireEvent.pointerDown(window);
    await advance(50_000);
    fireEvent.keyDown(window, { key: "1" });
    await advance(59_000);
    expect(screen.queryByRole("dialog", { name: t("quickOpen") })).toBeTruthy();
    await advance(1000);
    expect(screen.queryByRole("dialog", { name: t("quickOpen") })).toBeNull();
  });

  it("saves the pending edits and closes an abandoned quick panel", async () => {
    render(<Quick />);
    await openPanel();
    await advance(59_900);
    fireEvent.change(screen.getByLabelText(t("quickButtonText")), { target: { value: "Dale" } });
    expect(screen.getByRole("dialog", { name: t("quickOpen") })).toBeTruthy();
    await advance(60_000);
    expect(screen.queryByRole("dialog", { name: t("quickOpen") })).toBeNull();
    expect(h.updates).toHaveBeenCalledWith(3, { startText: "Dale" });
  });
});
