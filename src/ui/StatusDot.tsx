interface Props {
  tone: "ok" | "warn" | "live";
  label: string;
}

export default function StatusDot({ tone, label }: Props) {
  return (
    <span className="ui-status">
      <span className={`ui-dot ${tone}`} aria-hidden="true" />
      {label}
    </span>
  );
}
