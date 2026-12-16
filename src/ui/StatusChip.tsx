export type ChipTone = "pending" | "active" | "done" | "error" | "neutral";

interface Props {
  tone: ChipTone;
  label: string;
}

const ICON: Record<ChipTone, string> = {
  pending: "M12 7v5l3 2",
  active: "M12 5v9m0 0l-4-4m4 4l4-4",
  done: "M6 12.5l4 4 8-9",
  error: "M7 7l10 10M17 7L7 17",
  neutral: "M8 12h8",
};

/** Status as icon + text (never color alone): pending clock, active arrow, done tick, error cross. */
export default function StatusChip({ tone, label }: Props) {
  return (
    <span className={`ui-schip ${tone}`}>
      <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round">
        {tone === "pending" && <circle cx="12" cy="12" r="9" strokeWidth="2.5" />}
        <path d={ICON[tone]} />
      </svg>
      {label}
    </span>
  );
}
