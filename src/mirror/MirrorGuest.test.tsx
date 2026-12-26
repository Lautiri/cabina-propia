// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { parseEffectiveSettings } from "../lib/booth/events";
import { makeT } from "../lib/booth/i18n";
import { buildMirrorConfig, initialMirrorState, type MirrorState } from "../lib/mirror/machine";
import { DEFAULT_SCRIPT } from "../lib/mirror/script";

const h = vi.hoisted(() => ({ state: null as unknown, qr: { status: "off" } as unknown }));

vi.mock("./useMirror", () => ({ useMirror: () => ({ state: h.state, send: vi.fn(), revealUrl: null }) }));
vi.mock("../booth/useShareQr", () => ({ useShareQr: () => h.qr }));
vi.mock("../lib/booth/api", () => ({ captureThumbnailUrl: vi.fn(async (id: number) => `blob:${id}`), verifyOperatorPin: vi.fn() }));
vi.mock("../booth/LivePreview", () => ({ default: () => <div data-testid="preview" /> }));
vi.mock("../booth/ClipPlayer", () => ({ default: () => <div /> }));
vi.mock("../lib/mirror/triggers", () => ({
  shouldForwardKey: () => false,
  startTriggers: vi.fn(async () => async () => undefined),
  triggerKey: vi.fn(async () => undefined),
}));

import MirrorGuest from "./MirrorGuest";

afterEach(cleanup);
const t = makeT("es");
const flow = parseEffectiveSettings({});
const config = buildMirrorConfig({
  script: DEFAULT_SCRIPT,
  shotsPerSession: 3,
  slots: 3,
  posePrompts: true,
  cooldownSeconds: 5,
  print: false,
  copies: 1,
});

function show(patch: Partial<MirrorState>, qr: unknown = { status: "off" }) {
  h.state = { ...initialMirrorState(config, 0), cameraOk: true, ...patch };
  h.qr = qr;
  return render(<MirrorGuest flow={flow} script={DEFAULT_SCRIPT} slots={3} deviceId={undefined} active blocked={null} onLimit={() => undefined} />);
}

describe("MirrorGuest presentation", () => {
  it("idle shows the invitation and the light sweep", () => {
    const { container } = show({ phase: "attract" });
    expect(container.querySelector(".mirror-pulse")).not.toBeNull();
    expect(container.querySelector(".mirror-sweep")).not.toBeNull();
  });

  it("idle without camera shows the unavailable text and no sweep", () => {
    const { container } = show({ phase: "attract", cameraOk: false });
    expect(container.querySelector(".mirror-sweep")).toBeNull();
    expect(container.querySelector(".mirror-title")).not.toBeNull();
  });

  it("countdown renders the giant number and the shot chip", () => {
    const i = config.plan.findIndex((s) => s.kind === "count");
    const { container } = show({ phase: "script", stepIndex: i });
    expect(container.querySelector(".mirror-count")?.textContent).toBe(String(config.plan[i].n));
    expect(container.querySelector(".mirror-chip")).not.toBeNull();
  });

  it("capture flash is a frame element, not a button", () => {
    const { container } = show({ phase: "capturing" });
    expect(container.querySelector(".mirror-flash")).not.toBeNull();
    expect(container.querySelector("button")).toBeNull();
  });

  it("composing uses the mirror spinner", () => {
    const { container } = show({ phase: "composing" });
    expect(container.querySelector(".mirror-spinner")).not.toBeNull();
    expect(container.querySelector(".spinner")).toBeNull();
  });

  it("a strip that is not printed still shows the photos, the video and both codes", () => {
    const video = { jobId: 1, mediaId: 2, kind: "video" as const, width: 4, height: 3, uploadId: 3 };
    const { container, queryByText, getByRole } = show(
      { phase: "thanks", compositionId: 1, captureIds: [1, 2], sessionClip: video },
      { status: "ready", shareUrl: "u", qrSvg: "<svg></svg>" },
    );
    expect(container.querySelectorAll(".g-slide")).toHaveLength(3);
    expect(getByRole("img", { name: t("qrPhotos") })).toBeTruthy();
    expect(getByRole("img", { name: t("qrVideo") })).toBeTruthy();
    expect(queryByText(t("printingTitle"))).toBeNull();
    expect(queryByText(t("thanksBody"))).toBeNull();
  });

  it("thanks shows a clip's QR on a white card with a caption", () => {
    const clipConfig = { ...config, experience: "video" as const };
    const clip = { jobId: 1, mediaId: 2, kind: "video" as const, width: 4, height: 3, uploadId: 3 };
    const { container } = show({ phase: "thanks", config: clipConfig, clip }, { status: "ready", shareUrl: "u", qrSvg: "<svg></svg>" });
    expect(container.querySelector(".mirror-qr-code svg")).not.toBeNull();
    expect(container.querySelector(".mirror-qr-caption")?.textContent).toBeTruthy();
  });

  it("error shows an alert and no buttons", () => {
    const { container, getByRole } = show({ phase: "error", error: "camera" });
    expect(getByRole("alert")).toBeTruthy();
    expect(container.querySelector("button")).toBeNull();
  });
});
