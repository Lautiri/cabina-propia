import type { ReactNode } from "react";

interface Props {
  eyebrow?: string;
  children: ReactNode;
  className?: string;
}

export default function Card({ eyebrow, children, className }: Props) {
  return (
    <section className={`ui-card${className ? ` ${className}` : ""}`}>
      {eyebrow && <h2 className="ui-eyebrow">{eyebrow}</h2>}
      {children}
    </section>
  );
}
