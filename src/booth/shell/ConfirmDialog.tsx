import { useEffect, useId, useRef } from "react";

export interface DialogAction {
  label: string;
  onClick: () => void;
  /** Marks the action that changes or destroys something. */
  danger?: boolean;
}

interface Props {
  title: string;
  body: string;
  cancelLabel: string;
  onCancel: () => void;
  actions: DialogAction[];
}

/** Modal question. Focus starts on the safe choice, Escape cancels, focus returns where it was. */
export default function ConfirmDialog({ title, body, cancelLabel, onCancel, actions }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const bodyId = useId();

  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    box.current?.querySelector<HTMLButtonElement>("button")?.focus();
    return () => before?.focus();
  }, []);

  function onKeyDown(e: React.KeyboardEvent) {
    if (e.key === "Escape") {
      e.stopPropagation();
      return onCancel();
    }
    if (e.key !== "Tab") return;
    const buttons = [...(box.current?.querySelectorAll("button") ?? [])];
    const next = (buttons.indexOf(document.activeElement as HTMLButtonElement) + (e.shiftKey ? -1 : 1) + buttons.length) % buttons.length;
    e.preventDefault();
    buttons[next]?.focus();
  }

  return (
    <div className="sh-backdrop">
      <div ref={box} className="sh-dialog" role="alertdialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={bodyId} onKeyDown={onKeyDown}>
        <h2 id={titleId} className="ui-display">
          {title}
        </h2>
        <p id={bodyId}>{body}</p>
        <div className="sh-dialog-actions">
          <button type="button" className="ui-pill" onClick={onCancel}>
            {cancelLabel}
          </button>
          {actions.map((a) => (
            <button key={a.label} type="button" className={`ui-pill ${a.danger ? "accent" : "solid"}`} onClick={a.onClick}>
              {a.label}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
