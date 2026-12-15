import { useEffect, useState } from "react";
import type { TFunction } from "../../lib/booth/i18n";
import type { ShareStatusDto } from "../../lib/booth/shareQr";
import { subscribeUploads } from "../../lib/booth/uploads";
import { showQr } from "../../lib/manual/api";

interface Props {
  t: TFunction;
  compositionId: number;
  onClose: () => void;
}

/** Shows the share QR again; a missing or failed upload is re-queued by the command and the QR appears on its push. */
export default function QrPanel({ t, compositionId, onClose }: Props) {
  const [status, setStatus] = useState<ShareStatusDto | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const off = subscribeUploads((e) => {
      if (e.type === "share" && e.compositionId === compositionId) setStatus({ state: "done", shareUrl: e.shareUrl, qrSvg: e.qrSvg });
    });
    showQr(compositionId).then(setStatus, (e) => setError(String(e)));
    return off;
  }, [compositionId]);

  const failed = status?.state === "failed" || status === null;
  return (
    <div className="man-dialog" role="dialog" aria-modal="true">
      <div className="man-dialog-box">
        <h2>{t("manualQrTitle")}</h2>
        {status?.qrSvg ? (
          <div className="man-qr" dangerouslySetInnerHTML={{ __html: status.qrSvg }} />
        ) : (
          <p>{failed || error ? t("manualQrOffline") : t("manualQrPending")}</p>
        )}
        {status?.shareUrl && <p className="man-path">{status.shareUrl}</p>}
        {error && <p className="api-error">{error}</p>}
        <div className="settings-actions">
          <button type="button" className="btn btn-secondary" onClick={onClose} autoFocus>
            {t("manualBack")}
          </button>
        </div>
      </div>
    </div>
  );
}
