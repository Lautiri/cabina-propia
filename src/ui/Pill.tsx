import type { ButtonHTMLAttributes } from "react";

interface Props extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "plain" | "solid" | "accent";
}

export default function Pill({ variant = "plain", className, type = "button", ...rest }: Props) {
  const cls = ["ui-pill", variant !== "plain" ? variant : "", className ?? ""].filter(Boolean).join(" ");
  return <button type={type} className={cls} {...rest} />;
}
