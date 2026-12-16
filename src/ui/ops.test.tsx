// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import StatusChip from "./StatusChip";
import StatCard from "./StatCard";
import DataTable from "./DataTable";
import EmptyState from "./EmptyState";

afterEach(cleanup);

describe("StatusChip", () => {
  it("shows text and an icon, never color alone", () => {
    const { container } = render(<StatusChip tone="error" label="Error" />);
    expect(screen.getByText("Error")).toBeTruthy();
    expect(container.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    expect(container.firstElementChild?.className).toContain("error");
  });

  it("renders a distinct icon per tone", () => {
    const icons = (["pending", "active", "done", "error"] as const).map((tone) => {
      const { container, unmount } = render(<StatusChip tone={tone} label={tone} />);
      const d = container.querySelector("svg")?.innerHTML ?? "";
      unmount();
      return d;
    });
    expect(new Set(icons).size).toBe(4);
  });
});

describe("StatCard", () => {
  it("shows label, value and optional detail", () => {
    render(<StatCard label="Sesiones" value="12" detail="10 completas" />);
    expect(screen.getByText("Sesiones")).toBeTruthy();
    expect(screen.getByText("12").className).toContain("ui-display");
    expect(screen.getByText("10 completas")).toBeTruthy();
  });

  it("omits the detail when absent", () => {
    const { container } = render(<StatCard label="A" value="1" />);
    expect(container.querySelector(".ui-stat-detail")).toBeNull();
  });
});

describe("DataTable", () => {
  const columns = [{ key: "a", header: "Archivo" }, { key: "b", header: "Estado" }];
  it("renders a captioned table with column headers and rows", () => {
    render(<DataTable caption="Cola" columns={columns} rows={[{ key: 1, cells: ["x.jpg", "ok"] }, { key: 2, cells: ["y.jpg", "ok"] }]} />);
    expect(screen.getByRole("table", { name: "Cola" })).toBeTruthy();
    expect(screen.getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Archivo", "Estado"]);
    expect(screen.getAllByRole("row")).toHaveLength(3);
    expect(screen.getByText("y.jpg")).toBeTruthy();
  });
});

describe("EmptyState", () => {
  it("announces an error as an alert with an action", () => {
    const onAction = vi.fn();
    render(<EmptyState tone="error" title="Algo salio mal" body="detalle" actionLabel="Reintentar" onAction={onAction} />);
    expect(screen.getByRole("alert").textContent).toContain("Algo salio mal");
    fireEvent.click(screen.getByRole("button", { name: "Reintentar" }));
    expect(onAction).toHaveBeenCalled();
  });

  it("uses a polite status for empty and loading", () => {
    render(<EmptyState tone="loading" title="Cargando" />);
    expect(screen.getByRole("status").textContent).toContain("Cargando");
    expect(screen.queryByRole("button")).toBeNull();
  });
});
