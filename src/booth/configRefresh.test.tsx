// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseEffectiveSettings } from "../lib/booth/events";
import { DEFAULT_SCRIPT } from "../lib/mirror/script";
import { useMirror } from "../mirror/useMirror";
import { useBooth } from "./useBooth";

// Backend calls stay pending: only the config bookkeeping of the two guest flows is under test.
vi.mock("@tauri-apps/api/core", () => ({ invoke: () => new Promise(() => undefined), Channel: class {} }));
vi.mock("../lib/mirror/sound", () => ({ createSoundPlayer: () => ({ preload: () => undefined, play: () => undefined, stopAll: () => undefined }) }));

afterEach(cleanup);

const flow = parseEffectiveSettings({ sessionVideo: false });

describe("photo count changes while a guest session runs", () => {
  it("booth: keeps the running session and applies the new count when it ends", () => {
    const { result, rerender } = renderHook(({ slots }) => useBooth(flow, slots, undefined), { initialProps: { slots: 3 } });
    act(() => result.current.send({ type: "start" }));
    rerender({ slots: 4 });
    expect(result.current.state.config.slots).toBe(3);
    act(() => result.current.send({ type: "reset" }));
    expect(result.current.state.config.slots).toBe(4);
  });

  it("mirror: keeps the running session and applies the new count when it ends", () => {
    const { result, rerender } = renderHook(({ slots }) => useMirror(flow, DEFAULT_SCRIPT, slots, undefined), { initialProps: { slots: 3 } });
    act(() => result.current.send({ type: "trigger" }));
    expect(result.current.state.phase).not.toBe("attract");
    rerender({ slots: 4 });
    expect(result.current.state.config.slots).toBe(3);
    act(() => result.current.send({ type: "reset" }));
    expect(result.current.state.config.slots).toBe(4);
  });
});
