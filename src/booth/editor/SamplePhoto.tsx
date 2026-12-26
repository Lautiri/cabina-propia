/** Inline illustration that stands in for a session photo, numbered like the shot it takes. */
const SKIN = ["#f2c7a5", "#c98a62", "#8d5a3b", "#f7d5bd"];
const HAIR = ["#4a2415", "#1d1210", "#2c1a14"];
const SHIRT = ["#e23333", "#ffffff", "#16241c"];

function Person({ cx, y, seed }: { cx: number; y: number; seed: number }) {
  const skin = SKIN[seed % SKIN.length];
  return (
    <g>
      <circle cx={cx} cy={y - 8} r={52} fill={HAIR[seed % HAIR.length]} />
      <path d={`M${cx - 68} 300 q8 -86 68 -86 t68 86 z`} fill={SHIRT[seed % SHIRT.length]} />
      <rect x={cx - 13} y={y + 28} width={26} height={44} rx={12} fill={skin} />
      <ellipse cx={cx} cy={y} rx={38} ry={44} fill={skin} />
      <path d={`M${cx - 22} ${y - 8} q8 -9 16 0 M${cx + 6} ${y - 8} q8 -9 16 0`} stroke="#2b1710" strokeWidth={4} fill="none" strokeLinecap="round" />
      <path d={`M${cx - 20} ${y + 14} q20 26 40 0 z`} fill="#8c1f33" />
      <path d={`M${cx - 16} ${y + 15} h32 l-4 6 h-24 z`} fill="#ffffff" />
    </g>
  );
}

export default function SamplePhoto({ photo }: { photo: number }) {
  return (
    <svg className="ed-sample" viewBox="0 0 400 300" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
      <rect width={400} height={300} fill="#ffb800" />
      <circle cx={200} cy={155} r={150} fill="#ffca40" />
      <Person cx={82} y={150} seed={photo} />
      <Person cx={318} y={158} seed={photo + 2} />
      <Person cx={200} y={122} seed={photo + 1} />
      <circle cx={46} cy={46} r={30} fill="#16241c" />
      <text x={46} y={58} textAnchor="middle" fontSize={34} fill="#ffffff" fontFamily="Anton, Impact, sans-serif">
        {photo + 1}
      </text>
    </svg>
  );
}
