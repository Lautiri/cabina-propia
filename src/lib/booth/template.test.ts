import { describe, expect, it } from "vitest";
import fixture from "../../../fixtures/template-contract.json";
import { defaultTemplate, validateTemplate } from "./template";

type Rec = Record<string, unknown>;
interface Case {
  name: string;
  fields: string[];
  doc?: Rec;
  layer?: Rec;
  add?: Rec[];
  remove?: string[];
}

function apply(c: Case): unknown {
  const doc = structuredClone(fixture.default) as unknown as Rec & { layers: Rec[] };
  Object.assign(doc, c.doc);
  if (c.layer) Object.assign(doc.layers.find((l) => l.id === c.layer!.id)!, c.layer);
  doc.layers = [...doc.layers.filter((l) => !c.remove?.includes(l.id as string)), ...(c.add ?? [])];
  return doc;
}

describe("print template contract", () => {
  it("the default template matches the shared fixture and is valid", () => {
    expect(defaultTemplate()).toEqual(fixture.default);
    expect(validateTemplate(defaultTemplate())).toEqual([]);
  });

  it("accepts every valid fixture", () => {
    for (const doc of fixture.valid) expect(validateTemplate(doc)).toEqual([]);
  });

  it.each(fixture.invalid as Case[])("rejects: $name", (c) => {
    expect(validateTemplate(apply(c)).map((i) => i.field)).toEqual(c.fields);
  });

  it("rejects non-finite numbers and junk", () => {
    const doc = defaultTemplate();
    doc.layers[1].x = Number.NaN;
    expect(validateTemplate(doc).map((i) => i.field)).toEqual(["doc"]);
    expect(validateTemplate(null).map((i) => i.field)).toEqual(["doc"]);
  });
});
