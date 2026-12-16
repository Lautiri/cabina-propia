import type { ButtonHTMLAttributes, ReactNode } from "react";

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "primary" | "secondary" | "ghost";
  /** Small second line under the label (e.g. retakes left). */
  note?: string;
}

/** Guest-sized pill button: 72px+ tall, display-weight label. */
export function GuestButton({ variant = "primary", note, className, type = "button", children, ...rest }: ButtonProps) {
  const cls = ["g-btn", variant, className ?? ""].filter(Boolean).join(" ");
  return (
    <button type={type} className={cls} {...rest}>
      <span className="g-btn-label">{children}</span>
      {note && <small className="g-btn-note">{note}</small>}
    </button>
  );
}

interface ChipProps {
  /** `live` = glowing coral dot, `rec` = pulsing red dot, none = plain. */
  tone?: "live" | "rec";
  children: ReactNode;
  className?: string;
}

/** Translucent monitor chip, like the operator stage ("Foto 1 de 4"). */
export function GuestChip({ tone, children, className }: ChipProps) {
  return (
    <span className={["g-chip", className ?? ""].filter(Boolean).join(" ")}>
      {tone && <span className={`g-dot ${tone}`} aria-hidden="true" />}
      {children}
    </span>
  );
}

/** Coral round sticker, rotated -9deg. */
export function Sticker({ children, className }: { children: ReactNode; className?: string }) {
  return <span className={["g-sticker", className ?? ""].filter(Boolean).join(" ")}>{children}</span>;
}
