interface Props {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min: number;
  max: number;
  step?: number;
  unit?: string;
}

/** Label + big display value + round -/+ buttons. NaN (a half-edited draft) steps to the minimum. */
export default function Stepper({ label, value, onChange, min, max, step = 1, unit }: Props) {
  const valid = Number.isFinite(value);
  const clamp = (n: number) => Math.min(max, Math.max(min, n));
  return (
    <div className="ui-stepper">
      <span className="ui-eyebrow">{label}</span>
      <div className="ui-stepper-row">
        <button
          type="button"
          className="ui-stepcircle"
          aria-label={`${label}: menos`}
          disabled={valid && value <= min}
          onClick={() => onChange(valid ? clamp(value - step) : min)}
        >
          −
        </button>
        <span className="ui-display ui-stepper-value" aria-live="polite">
          {valid ? value : "–"}
        </span>
        {unit && <span className="ui-stepper-unit">{unit}</span>}
        <button
          type="button"
          className="ui-stepcircle"
          aria-label={`${label}: más`}
          disabled={valid && value >= max}
          onClick={() => onChange(valid ? clamp(value + step) : min)}
        >
          +
        </button>
      </div>
    </div>
  );
}
