import { useCallback, useEffect, useState } from "react";
import { verifyOperatorPin } from "../lib/booth/api";
import type { TFunction } from "../lib/booth/i18n";
import { pinAttempts, pinLockSeconds, resetPinAttempts } from "../lib/booth/operator";
import { useIdleTimeout } from "./useIdleTimeout";

interface Props {
  t: TFunction;
  onSuccess: () => void;
  onCancel: () => void;
}

const MAX_LEN = 8;

export default function PinDialog({ t, onSuccess, onCancel }: Props) {
  const [pin, setPin] = useState("");
  const [lockedUntil, setLockedUntil] = useState(pinAttempts.lockedUntil);
  const [now, setNow] = useState(Date.now());
  const [wrong, setWrong] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(id);
  }, []);

  useIdleTimeout(true, onCancel);

  const lockLeft = Math.max(0, Math.ceil((lockedUntil - now) / 1000));
  const locked = lockLeft > 0;

  const submit = useCallback(async () => {
    if (busy || locked || pin.length < 4) return;
    setBusy(true);
    try {
      if (await verifyOperatorPin(pin)) {
        resetPinAttempts();
        onSuccess();
        return;
      }
      pinAttempts.failures += 1;
      setWrong(true);
      const lock = pinLockSeconds(pinAttempts.failures);
      if (lock > 0) {
        pinAttempts.lockedUntil = Date.now() + lock * 1000;
        setLockedUntil(pinAttempts.lockedUntil);
      }
    } finally {
      setPin("");
      setBusy(false);
    }
  }, [busy, locked, pin, onSuccess]);

  const press = useCallback(
    (d: string) => {
      if (locked) return;
      setWrong(false);
      setPin((p) => (p.length < MAX_LEN ? p + d : p));
    },
    [locked],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (/^\d$/.test(e.key)) press(e.key);
      else if (e.key === "Backspace") setPin((p) => p.slice(0, -1));
      else if (e.key === "Enter") void submit();
      else if (e.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [press, submit, onCancel]);

  return (
    <div className="op-pin-backdrop" role="dialog" aria-modal="true" aria-label={t("pinTitle")}>
      <div className="op-pin-card">
        <h2 className="ui-display">{t("pinTitle")}</h2>
        <p className="op-pin-dots" aria-label={t("pinPrompt")}>
          {pin.length === 0 ? t("pinPrompt") : "●".repeat(pin.length)}
        </p>
        <p className="op-pin-msg" role="alert">
          {locked ? t("pinLocked", { s: lockLeft }) : wrong ? t("pinWrong") : " "}
        </p>
        <div className="op-keypad">
          {["1", "2", "3", "4", "5", "6", "7", "8", "9"].map((d) => (
            <button key={d} type="button" onClick={() => press(d)} disabled={locked}>
              {d}
            </button>
          ))}
          <button type="button" onClick={() => setPin((p) => p.slice(0, -1))} disabled={locked}>
            ⌫<span className="sr-only">{t("pinDelete")}</span>
          </button>
          <button type="button" onClick={() => press("0")} disabled={locked}>
            0
          </button>
          <button type="button" className="enter" onClick={() => void submit()} disabled={locked || pin.length < 4}>
            {t("pinEnter")}
          </button>
        </div>
        <button type="button" className="op-pin-cancel" onClick={onCancel}>
          {t("pinCancel")}
        </button>
      </div>
    </div>
  );
}
