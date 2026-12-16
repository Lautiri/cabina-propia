import type { ReactNode } from "react";

interface Props {
  title: string;
  eyebrow?: string;
  backLabel?: string;
  onBack?: () => void;
  actions?: ReactNode;
}

/** Round back button, eyebrow + display title, action pills on the right. */
export default function TopBar({ title, eyebrow, backLabel = "Volver", onBack, actions }: Props) {
  return (
    <header className="ui-topbar">
      {onBack && (
        <button type="button" className="ui-back" aria-label={backLabel} onClick={onBack}>
          <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
            <path d="M15 5l-7 7 7 7" />
          </svg>
        </button>
      )}
      <div className="ui-topbar-title">
        {eyebrow && <span className="ui-eyebrow">{eyebrow}</span>}
        <h1 className="ui-display">{title}</h1>
      </div>
      {actions && <div className="ui-topbar-actions">{actions}</div>}
    </header>
  );
}
