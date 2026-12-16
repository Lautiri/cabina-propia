interface Props {
  label: string;
  value: string;
  detail?: string;
}

/** Big display-font number with an eyebrow label and an optional detail line. */
export default function StatCard({ label, value, detail }: Props) {
  return (
    <div className="ui-card ui-stat">
      <span className="ui-eyebrow">{label}</span>
      <strong className="ui-display ui-stat-value">{value}</strong>
      {detail && <span className="ui-stat-detail">{detail}</span>}
    </div>
  );
}
