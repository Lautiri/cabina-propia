// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import Stepper from "./Stepper";
import Card from "./Card";
import Pill from "./Pill";
import TopBar from "./TopBar";
import StatusDot from "./StatusDot";

afterEach(cleanup);

describe("Stepper", () => {
  it("shows label, value and unit", () => {
    render(<Stepper label="Cuenta" value={3} unit="seg" min={1} max={10} onChange={() => undefined} />);
    expect(screen.getByText("Cuenta")).toBeTruthy();
    expect(screen.getByText("3")).toBeTruthy();
    expect(screen.getByText("seg")).toBeTruthy();
  });

  it("steps up and down", () => {
    const onChange = vi.fn();
    render(<Stepper label="Cuenta" value={3} min={1} max={10} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: /Cuenta: más/ }));
    fireEvent.click(screen.getByRole("button", { name: /Cuenta: menos/ }));
    expect(onChange).toHaveBeenNthCalledWith(1, 4);
    expect(onChange).toHaveBeenNthCalledWith(2, 2);
  });

  it("respects step and clamps at the bounds", () => {
    const onChange = vi.fn();
    const { rerender } = render(<Stepper label="Pausa" value={9900} step={100} min={0} max={10000} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: /más/ }));
    expect(onChange).toHaveBeenLastCalledWith(10000);
    rerender(<Stepper label="Pausa" value={10000} step={100} min={0} max={10000} onChange={onChange} />);
    expect((screen.getByRole("button", { name: /más/ }) as HTMLButtonElement).disabled).toBe(true);
    rerender(<Stepper label="Pausa" value={0} step={100} min={0} max={10000} onChange={onChange} />);
    expect((screen.getByRole("button", { name: /menos/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("recovers from NaN by going to the minimum", () => {
    const onChange = vi.fn();
    render(<Stepper label="X" value={Number.NaN} min={1} max={5} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: /más/ }));
    expect(onChange).toHaveBeenCalledWith(1);
  });
});

describe("Pill", () => {
  it("renders a button with variant classes and forwards clicks", () => {
    const onClick = vi.fn();
    render(
      <Pill variant="solid" onClick={onClick}>
        Guardar
      </Pill>,
    );
    const b = screen.getByRole("button", { name: "Guardar" });
    expect(b.className).toContain("ui-pill");
    expect(b.className).toContain("solid");
    expect(b.getAttribute("type")).toBe("button");
    fireEvent.click(b);
    expect(onClick).toHaveBeenCalled();
  });
});

describe("Card", () => {
  it("renders an eyebrow and children", () => {
    render(
      <Card eyebrow="CÁMARA">
        <p>hola</p>
      </Card>,
    );
    expect(screen.getByText("CÁMARA").className).toContain("ui-eyebrow");
    expect(screen.getByText("hola")).toBeTruthy();
  });
});

describe("TopBar", () => {
  it("renders back button, title and actions", () => {
    const onBack = vi.fn();
    render(
      <TopBar eyebrow="Operador" title="Ajustes" backLabel="Volver" onBack={onBack} actions={<button type="button">Guardar</button>} />,
    );
    expect(screen.getByRole("heading", { name: "Ajustes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Volver" }));
    expect(onBack).toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Guardar" })).toBeTruthy();
  });

  it("omits the back button when no handler is given", () => {
    render(<TopBar title="Ajustes" />);
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("StatusDot", () => {
  it("exposes its label to assistive tech", () => {
    render(<StatusDot tone="ok" label="Conectada" />);
    expect(screen.getByText("Conectada")).toBeTruthy();
  });
});
