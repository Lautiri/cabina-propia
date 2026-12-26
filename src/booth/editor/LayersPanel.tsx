import { memo, type Dispatch } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import type { Layer } from "../../lib/booth/template";
import { layerLabel } from "../../lib/editor/labels";
import type { EditorAction } from "../../lib/editor/reducer";

const Icon = ({ d }: { d: string }) => (
  <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);
const EYE = "M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6-10-6-10-6z M12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z";
const EYE_OFF = "M3 3l18 18 M10.6 6.1A11 11 0 0 1 12 6c6.4 0 10 6 10 6a17 17 0 0 1-3.2 3.7 M6.6 7.6A17 17 0 0 0 2 12s3.6 6 10 6a10 10 0 0 0 4-.8";
const LOCKED = "M6 11h12v9H6z M8.5 11V7.5a3.5 3.5 0 0 1 7 0V11";
const UNLOCKED = "M6 11h12v9H6z M8.5 11V7.5a3.5 3.5 0 0 1 6.8-1.2";

interface Props {
  t: TFunction;
  layers: Layer[];
  selected: string | null;
  dispatch: Dispatch<EditorAction>;
}

/** Top layer first, as it looks on the strip. */
function LayersPanel({ t, layers, selected, dispatch }: Props) {
  return (
    <section className="ed-card" aria-label={t("edLayers")}>
      <h2>{t("edLayers")}</h2>
      <ul className="ed-layers">
        {[...layers].reverse().map((l) => {
          const name = layerLabel(t, l);
          return (
            <li key={l.id}>
              <button type="button" className="ed-layer-name" aria-pressed={l.id === selected} onClick={() => dispatch({ type: "select", id: l.id })}>
                {name}
              </button>
              <button
                type="button"
                className={`ed-icon${l.visible ? "" : " off"}`}
                aria-label={t(l.visible ? "edHide" : "edShow", { name })}
                onClick={() => dispatch({ type: "patch", id: l.id, patch: { visible: !l.visible } })}
              >
                <Icon d={l.visible ? EYE : EYE_OFF} />
              </button>
              <button
                type="button"
                className={`ed-icon${l.locked ? "" : " off"}`}
                aria-label={t(l.locked ? "edUnlock" : "edLock", { name })}
                onClick={() => dispatch({ type: "patch", id: l.id, patch: { locked: !l.locked } })}
              >
                <Icon d={l.locked ? LOCKED : UNLOCKED} />
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export default memo(LayersPanel);
