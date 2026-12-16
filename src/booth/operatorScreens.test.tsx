// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { makeT } from "../lib/booth/i18n";

vi.mock("../lib/booth/api", () => ({
  verifyOperatorPin: vi.fn(async (pin: string) => pin === "1234"),
}));

import Launcher from "./Launcher";
import PinDialog from "./PinDialog";

afterEach(cleanup);
const t = makeT("es");

describe("Launcher", () => {
  it("starts the chosen mode and opens operator areas", () => {
    const onStart = vi.fn();
    const onOperator = vi.fn();
    const onManual = vi.fn();
    render(<Launcher t={t} recommended="mirror" eventName="Boda" onStart={onStart} onOperator={onOperator} onManual={onManual} />);
    expect(screen.getByText("Boda")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: new RegExp(t("launcherBooth")) }));
    expect(onStart).toHaveBeenCalledWith("booth");
    fireEvent.click(screen.getByRole("button", { name: t("launcherManual") }));
    fireEvent.click(screen.getByRole("button", { name: t("launcherSettings") }));
    expect(onManual).toHaveBeenCalled();
    expect(onOperator).toHaveBeenCalled();
  });

  it("marks the recommended mode", () => {
    render(<Launcher t={t} recommended="mirror" eventName={null} onStart={() => undefined} onOperator={() => undefined} onManual={() => undefined} />);
    const rec = screen.getByRole("button", { name: new RegExp(t("launcherMirror")) });
    expect(rec.className).toContain("recommended");
  });
});

describe("PinDialog", () => {
  it("accepts a correct PIN via the keypad", async () => {
    const onSuccess = vi.fn();
    render(<PinDialog t={t} onSuccess={onSuccess} onCancel={() => undefined} />);
    for (const d of ["1", "2", "3", "4"]) fireEvent.click(screen.getByRole("button", { name: d }));
    fireEvent.click(screen.getByRole("button", { name: t("pinEnter") }));
    await waitFor(() => expect(onSuccess).toHaveBeenCalled());
  });

  it("keeps Enter disabled under 4 digits and shows an error on a wrong PIN", async () => {
    render(<PinDialog t={t} onSuccess={() => undefined} onCancel={() => undefined} />);
    const enter = screen.getByRole("button", { name: t("pinEnter") }) as HTMLButtonElement;
    expect(enter.disabled).toBe(true);
    for (const d of ["9", "9", "9", "9"]) fireEvent.click(screen.getByRole("button", { name: d }));
    fireEvent.click(enter);
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain(t("pinWrong")));
  });

  it("cancels", () => {
    const onCancel = vi.fn();
    render(<PinDialog t={t} onSuccess={() => undefined} onCancel={onCancel} />);
    fireEvent.click(screen.getByRole("button", { name: t("pinCancel") }));
    expect(onCancel).toHaveBeenCalled();
  });
});
