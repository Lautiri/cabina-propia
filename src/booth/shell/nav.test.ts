import { describe, expect, it } from "vitest";
import { groupOf, navGroups } from "./nav";

const ids = (mode: "booth" | "mirror", readOnly = false) => navGroups(mode, readOnly).flatMap((g) => g.items.map((i) => i.id));

describe("navGroups", () => {
  it("groups every module and hides the mirror one outside mirror mode", () => {
    expect(navGroups("booth", false).map((g) => g.id)).toEqual(["configure", "photos", "delivery", "equipment"]);
    expect(ids("booth")).toEqual(["design", "session", "video", "texts", "appearance", "gallery", "stats", "events", "printing", "uploads", "camera", "limits", "security", "diagnostics"]);
    expect(ids("mirror")).toContain("mirror");
    expect(ids("booth")).not.toContain("mirror");
  });

  it("only offers looking around in a finished event", () => {
    expect(ids("booth", true)).toEqual(["stats", "events"]);
  });

  it("finds the group of a module", () => {
    expect(groupOf("printing")).toBe("delivery");
    expect(groupOf("home")).toBeNull();
  });
});
