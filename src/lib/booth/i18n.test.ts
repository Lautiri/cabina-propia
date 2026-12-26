import { describe, expect, it } from "vitest";
import { dictionaries, makeT } from "./i18n";

describe("i18n", () => {
  it("es and en define exactly the same keys", () => {
    expect(Object.keys(dictionaries.en).sort()).toEqual(Object.keys(dictionaries.es).sort());
  });

  it("no translation is empty", () => {
    for (const lang of ["es", "en"] as const) {
      for (const [k, v] of Object.entries(dictionaries[lang])) expect(v.trim(), `${lang}.${k}`).not.toBe("");
    }
  });

  it("es and en use the same {placeholders} per key", () => {
    const ph = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort();
    for (const k of Object.keys(dictionaries.es) as (keyof typeof dictionaries.es)[]) {
      expect(ph(dictionaries.en[k]), k).toEqual(ph(dictionaries.es[k]));
    }
  });

  it("interpolates params and uses the chosen language", () => {
    expect(makeT("es")("shotOf", { n: 2, total: 4 })).toBe("Foto 2 de 4");
    expect(makeT("en")("shotOf", { n: 2, total: 4 })).toBe("Photo 2 of 4");
  });

  it("guest strings use Spanish voseo", () => {
    expect(dictionaries.es.startCta).toBe("¡Prepárense para la foto!");
  });
});
