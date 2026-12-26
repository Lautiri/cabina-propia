import type { TFunction } from "../lib/booth/i18n";
import type { AppMode } from "../lib/mirror/settings";
import Title from "./shell/Title";

interface Props {
  t: TFunction;
  /** The mode the active event (or the global setting) asks for; focused first. */
  recommended: AppMode;
  onChoose: (mode: AppMode) => void;
}

/** Three guests, drawn inline so nothing is fetched at runtime. */
function PeopleArt() {
  const face = (x: number, y: number, skin: string, hair: string, shirt: string) => (
    <g transform={`translate(${x} ${y})`}>
      <path d="M-62 190 Q-58 96 0 96 Q58 96 62 190Z" fill={shirt} />
      <circle cy="-6" r="58" fill={hair} />
      <ellipse cy="14" rx="44" ry="50" fill={skin} />
      <path d="M-22 6q8-9 16 0M6 6q8-9 16 0" stroke="#24140f" strokeWidth="5" fill="none" strokeLinecap="round" />
      <path d="M-18 34q18 22 36 0z" fill="#fff" stroke="#8d2233" strokeWidth="4" strokeLinejoin="round" />
    </g>
  );
  return (
    <svg viewBox="0 0 400 320" preserveAspectRatio="xMidYMax slice" aria-hidden="true">
      <circle cx="200" cy="190" r="180" fill="#ffc93f" />
      {face(70, 150, "#efc4a1", "#4a2316", "#e23333")}
      {face(330, 156, "#8d5a3b", "#2b1812", "#16241c")}
      {face(200, 130, "#c98a62", "#1c1213", "#ff766d")}
    </svg>
  );
}

function MirrorArt() {
  return (
    <svg viewBox="0 0 400 320" preserveAspectRatio="xMidYMid meet" aria-hidden="true" fill="none">
      <rect x="112" y="24" width="176" height="268" rx="88" stroke="#e23333" strokeWidth="12" />
      <rect x="132" y="44" width="136" height="228" rx="68" stroke="#b80d1a" strokeWidth="3" />
      <path d="M160 130l48-48M160 168l86-86" stroke="#ffffff" strokeOpacity="0.55" strokeWidth="6" strokeLinecap="round" />
      <path d="M62 92l8 20 20 8-20 8-8 20-8-20-20-8 20-8zM338 200l6 15 15 6-15 6-6 15-6-15-15-6 15-6z" fill="#ffb800" />
    </svg>
  );
}

/** First screen: which experience to open. */
export default function Launcher({ t, recommended, onChoose }: Props) {
  const choices = [
    { mode: "booth" as const, name: t("opModeBooth"), hint: t("opModeBoothHint"), art: <PeopleArt /> },
    { mode: "mirror" as const, name: t("opModeMirror"), hint: t("opModeMirrorHint"), art: <MirrorArt /> },
  ];
  return (
    <main className="sh-page sh-mode">
      <Title text={t("opModeTitle")} mark={t("opModeTitleMark")} />
      <div className="sh-mode-choices">
        {choices.map((c) => (
          <button
            key={c.mode}
            type="button"
            className={`sh-mode-card is-${c.mode}${c.mode === recommended ? " recommended" : ""}`}
            onClick={() => onChoose(c.mode)}
            autoFocus={c.mode === recommended}
          >
            <span className="sh-mode-art">{c.art}</span>
            <span className="sh-mode-text">
              <span className="ui-display">{c.name}</span>
              <span>{c.hint}</span>
            </span>
          </button>
        ))}
      </div>
    </main>
  );
}
