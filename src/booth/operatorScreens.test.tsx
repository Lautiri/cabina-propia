// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { makeT } from "../lib/booth/i18n";

vi.mock("../lib/booth/api", () => ({
  verifyOperatorPin: vi.fn(async (pin: string) => pin === "1234"),
}));

import Launcher from "./Launcher";
import PinDialog from "./PinDialog";
import { resetPinAttempts } from "../lib/booth/operator";

afterEach(cleanup);
const t = makeT("es");

describe("Launcher", () => {
  it("offers the two experiences and reports the chosen one", () => {
    const onChoose = vi.fn();
    render(<Launcher t={t} recommended="booth" onChoose={onChoose} />);
    fireEvent.click(screen.getByRole("button", { name: /Espejo/ }));
    expect(onChoose).toHaveBeenCalledWith("mirror");
  });

  it("marks the recommended mode", () => {
    render(<Launcher t={t} recommended="mirror" onChoose={() => undefined} />);
    expect(screen.getByRole("button", { name: /Espejo/ }).className).toContain("recommended");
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

  it("keeps the failed attempts and the lockout across cancel and reopen", async () => {
    resetPinAttempts();
    const fail = async () => {
      for (const d of ["9", "9", "9", "9"]) fireEvent.click(screen.getByRole("button", { name: d }));
      fireEvent.click(screen.getByRole("button", { name: t("pinEnter") }));
      await waitFor(() => expect(screen.getByRole("alert").textContent).not.toBe(" "));
    };
    const open = () => render(<PinDialog t={t} onSuccess={() => undefined} onCancel={() => undefined} />);
    open();
    for (let i = 0; i < 3; i++) await fail();
    cleanup();
    open();
    await fail();
    await fail();
    cleanup();
    open();
    expect(screen.getByRole("alert").textContent).toBe(t("pinLocked", { s: 30 }));
    expect((screen.getByRole("button", { name: "1" }) as HTMLButtonElement).disabled).toBe(true);
    resetPinAttempts();
  });

  it("cancels", () => {
    const onCancel = vi.fn();
    render(<PinDialog t={t} onSuccess={() => undefined} onCancel={onCancel} />);
    fireEvent.click(screen.getByRole("button", { name: t("pinCancel") }));
    expect(onCancel).toHaveBeenCalled();
  });
});
