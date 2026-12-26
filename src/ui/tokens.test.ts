import { describe, expect, it } from "vitest";
import tokens from "./tokens.css?raw";
import ui from "./ui.css?raw";
import booth from "../booth/booth.css?raw";
import guest from "../booth/guest.css?raw";
import operator from "../booth/operator.css?raw";
import shell from "../booth/shell/shell.css?raw";
import manual from "../booth/manual/manual.css?raw";
import mirror from "../mirror/mirror.css?raw";
import app from "../booth/BoothApp.tsx?raw";

const sheets = { ui, booth, guest, operator, shell, manual, mirror };

describe("Veko tokens", () => {
  it.each([
    ["--ink", "#16241c"],
    ["--red", "#e23333"],
    ["--accent-text", "#b80d1a"],
    ["--coral", "var(--red)"],
    ["--coral-ink", "var(--accent-text)"],
    ["--yellow", "#ffb800"],
    ["--paper", "#f7f5ef"],
    ["--line", "#e1ded4"],
    ["--muted", "#5b625e"],
    ["--radius-card", "18px"],
    ["--radius-pill", "999px"],
  ])("%s is %s", (name, value) => {
    expect(tokens).toContain(`${name}: ${value};`);
  });

  it("uses the bundled Anton and Plus Jakarta Sans only", () => {
    expect(tokens).toContain('--font-display: "Anton"');
    expect(tokens).toContain('--font-text: "Plus Jakarta Sans"');
    expect(app).toContain("@fontsource/anton/400.css");
    expect(app).toContain("@fontsource/plus-jakarta-sans/800.css");
    for (const css of [tokens, app, ...Object.values(sheets)]) {
      expect(css).not.toMatch(/Archivo|\bInter\b|fontsource\/(inter|archivo)/);
    }
  });

  it.each(Object.entries(sheets))("%s: display type leaves room for accented capitals", (_, css) => {
    const rules = css.match(/[^{}]+\{[^{}]*var\(--font-display[^{}]*\}/g) ?? [];
    for (const rule of rules) {
      const lh = /line-height:\s*([\d.]+)/.exec(rule) ?? /font:[^;]*\/([\d.]+)\s+var\(--font-display/.exec(rule);
      expect(lh, rule.trim()).not.toBeNull();
      expect(Number(lh![1]), rule.trim()).toBeGreaterThanOrEqual(1.2);
    }
  });
});
