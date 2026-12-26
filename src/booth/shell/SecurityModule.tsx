import { useEffect, useState, type FormEvent } from "react";
import { changeOperatorPin, operatorPinIsDefault } from "../../lib/booth/api";
import type { TFunction } from "../../lib/booth/i18n";
import { errorText } from "./labels";

export default function SecurityModule({ t }: { t: TFunction }) {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [isDefault, setDefault] = useState(false);
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    void operatorPinIsDefault().then(setDefault, () => undefined);
  }, []);

  async function change(e: FormEvent) {
    e.preventDefault();
    try {
      await changeOperatorPin(current, next);
      setCurrent("");
      setNext("");
      setDefault(false);
      setStatus(t("pinChanged"));
    } catch (err) {
      setStatus(errorText(err));
    }
  }

  const input = (label: string, value: string, onChange: (v: string) => void) => (
    <label className="sh-row">
      <strong>{label}</strong>
      <input type="password" className="sh-input" inputMode="numeric" autoComplete="off" value={value} onChange={(e) => onChange(e.target.value)} />
    </label>
  );

  return (
    <div className="sh-module">
      <header>
        <h1 className="ui-display sh-h1" tabIndex={-1}>
          {t("sectionSecurity")}
        </h1>
        <p className="sh-muted">{t("opEquipmentHint")}</p>
      </header>
      {isDefault && <p className="sh-notice">{t("pinDefaultWarning")}</p>}
      <form className="sh-card" onSubmit={(e) => void change(e)}>
        {input(t("currentPin"), current, setCurrent)}
        {input(t("newPin"), next, setNext)}
        <div className="sh-actions">
          <button type="submit" className="ui-pill accent" disabled={!current || !next}>
            {t("changePin")}
          </button>
          <span role="status">{status}</span>
        </div>
      </form>
    </div>
  );
}
