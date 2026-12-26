interface Props {
  colors: string[];
  value: string | null;
  /** Accessible name of one swatch. */
  name: (color: string) => string;
  customLabel: string;
  onPick: (color: string) => void;
  /** Continuous picking from the color input. */
  onCustom: (color: string) => void;
  onDone: () => void;
}

export default function Swatches({ colors, value, name, customLabel, onPick, onCustom, onDone }: Props) {
  return (
    <div className="ed-swatches">
      {colors.map((c) => (
        <button
          key={c}
          type="button"
          className="ed-swatch"
          style={{ background: c }}
          aria-label={name(c)}
          aria-pressed={value?.toLowerCase() === c}
          onClick={() => onPick(c)}
        />
      ))}
      <input type="color" className="ed-color" aria-label={customLabel} value={value ?? "#ffffff"} onChange={(e) => onCustom(e.target.value)} onBlur={onDone} />
    </div>
  );
}
