// @vitest-environment jsdom
/** A cleared quick-settings text falls back to the global one, which must show once the panel closes. */
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { makeT } from "../lib/booth/i18n";
import { parseEffectiveSettings } from "../lib/booth/events";

vi.mock("../lib/booth/api", () => ({
  verifyOperatorPin: vi.fn(async () => true),
  loadSettings: vi.fn(async () => ({})),
  saveSettings: vi.fn(async () => ({ ok: true })),
}));
vi.mock("../lib/booth/events", async (orig) => ({
  ...(await orig<typeof import("../lib/booth/events")>()),
  updateEventOverrides: vi.fn(async () => ({})),
}));

import QuickAccess, { useQuickSettings } from "./QuickSettings";

const t = makeT("es");
const advance = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

/** The app reloads the effective settings some time after each save. */
function Waiting({ reloadMs }: { reloadMs: number }) {
  const [flow, setFlow] = useState(() => parseEffectiveSettings({ eventId: 3, startText: "Evento" }));
  const quick = useQuickSettings(flow, () => {
    setTimeout(() => setFlow(parseEffectiveSettings({ eventId: 3, startText: "Global" })), reloadMs);
  });
  return (
    <>
      <output data-testid="shown">{quick.view.startText}</output>
      <QuickAccess t={t} quick={quick} onEditDesign={() => undefined} onExit={() => undefined} />
    </>
  );
}

async function clearTheButtonText() {
  click(t("quickOpen"));
  for (const d of ["1", "2", "3", "4"]) click(d);
  click(t("pinEnter"));
  await advance(0);
  fireEvent.change(screen.getByLabelText(t("quickButtonText")), { target: { value: "" } });
}
const shown = () => screen.getByTestId("shown").textContent;
const closePanel = () => fireEvent.click(document.querySelector(".g-quick-scrim")!);

beforeEach(() => vi.useFakeTimers({ now: 0 }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("cleared quick-settings text", () => {
  it("shows the saved global text when the reload arrived with the panel open", async () => {
    render(<Waiting reloadMs={100} />);
    await clearTheButtonText();
    await advance(700);
    expect(shown()).toBe("");
    closePanel();
    await advance(0);
    expect(shown()).toBe("Global");
  });

  it("shows it when the panel closes before the save and reload", async () => {
    render(<Waiting reloadMs={100} />);
    await clearTheButtonText();
    closePanel();
    await advance(0);
    expect(shown()).toBe("");
    await advance(100);
    expect(shown()).toBe("Global");
  });
});
