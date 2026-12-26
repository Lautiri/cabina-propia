import type { ReactNode } from "react";

/** In-app modal; the first action is focused so Enter is the safe choice. */
export default function Dialog({ title, children, actions }: { title: string; children?: ReactNode; actions: ReactNode }) {
  return (
    <div className="ed-scrim">
      <div
        className="ed-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        ref={(node) => {
          if (node && !node.contains(document.activeElement)) node.querySelector("button")?.focus();
        }}
      >
        <h2>{title}</h2>
        {children}
        <div className="ed-dialog-actions">{actions}</div>
      </div>
    </div>
  );
}
