interface Props {
  /** 0-100. */
  percent: number;
  /** Text inside the ring (remaining seconds, a label). */
  label?: string;
}

const R = 54;
const CIRC = 2 * Math.PI * R;

/** Circular progress for the recording and processing phases. Colors come from the parent (`color`). */
export default function ProgressRing({ percent, label }: Props) {
  const p = Math.max(0, Math.min(100, percent));
  return (
    <div className="g-ring" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(p)}>
      <svg viewBox="0 0 120 120" aria-hidden="true">
        <circle className="g-ring-track" cx="60" cy="60" r={R} />
        <circle className="g-ring-bar" cx="60" cy="60" r={R} strokeDasharray={CIRC} strokeDashoffset={CIRC * (1 - p / 100)} />
      </svg>
      {label && <span className="g-ring-label">{label}</span>}
    </div>
  );
}
