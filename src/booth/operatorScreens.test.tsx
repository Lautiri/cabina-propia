// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { makeT } from "../lib/booth/i18n";

import Launcher from "./Launcher";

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
