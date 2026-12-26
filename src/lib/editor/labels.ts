/** Human names and save-blocking messages of template layers. */
import { MAX_LAYERS, type Layer, type TemplateDoc, validateTemplate } from "../booth/template";
import type { TFunction } from "../booth/i18n";

export function layerLabel(t: TFunction, layer: Layer): string {
  switch (layer.type) {
    case "background":
      return t("edBackground");
    case "design":
      return t("edDesignLayer");
    case "photo":
      return t("edPhotoBox", { n: layer.photo + 1 });
    case "text":
      return layer.text.trim() || t("edTextLayer");
    case "image":
      return layer.name || t("edAddImage");
  }
}

/** One readable line per problem; empty when the design can be saved. */
export function templateMessages(t: TFunction, doc: TemplateDoc): string[] {
  const messages = validateTemplate(doc).map((issue) => {
    if (issue.field === "layers") {
      if (issue.message === "too many layers") return t("edErrTooManyLayers", { max: MAX_LAYERS });
      return issue.message.startsWith("needs") ? t("edErrNoPhoto") : t("edErrPhotoGap");
    }
    const layer = doc.layers.find((l) => issue.field.startsWith(`layers.${l.id}.`));
    return layer ? t("edErrLayer", { name: layerLabel(t, layer) }) : t("edErrDoc");
  });
  return [...new Set(messages)];
}
