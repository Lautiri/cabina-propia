import Pill from "./Pill";

interface Props {
  tone?: "empty" | "loading" | "error";
  title: string;
  body?: string;
  actionLabel?: string;
  onAction?: () => void;
}

/** Friendly card for empty, loading and error states. Errors are announced as alerts. */
export default function EmptyState({ tone = "empty", title, body, actionLabel, onAction }: Props) {
  return (
    <div className={`ui-card ui-empty ${tone}`} role={tone === "error" ? "alert" : "status"}>
      <strong className="ui-display ui-empty-title">{title}</strong>
      {body && <p className="ui-empty-body">{body}</p>}
      {actionLabel && onAction && <Pill onClick={onAction}>{actionLabel}</Pill>}
    </div>
  );
}
