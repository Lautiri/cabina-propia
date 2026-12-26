import { useEffect, useState } from "react";
import Pill from "../../ui/Pill";
import type { TFunction } from "../../lib/booth/i18n";
import { listAlternatives, listVersions, recompose, retakeCapture, type CaptureRef, type Grading, type VersionInfo } from "../../lib/manual/api";
import type { GalleryItem } from "../../lib/manual/gallery";
import type { LayoutInfo } from "../../lib/compositor";
import { effectivePhotoCount } from "../../lib/booth/templateApi";
import Thumb from "./Thumb";

interface Props {
  t: TFunction;
  item: GalleryItem;
  layouts: LayoutInfo[];
  deviceId: string | undefined;
  onClose: () => void;
  onDone: () => void;
}

const IDENTITY: Grading = { brightness: 0, contrast: 1, saturation: 1, grayscale: false };

/** Builds a new version of a strip: other layout, a swapped or retaken photo, grading. The original is never changed. */
export default function RecomposePanel({ t, item, layouts, deviceId, onClose, onDone }: Props) {
  const [layoutId, setLayoutId] = useState(item.layoutId);
  const [alts, setAlts] = useState<CaptureRef[]>([]);
  const [versions, setVersions] = useState<VersionInfo[]>([]);
  const [swaps, setSwaps] = useState<Record<number, number>>({});
  const [slot, setSlot] = useState(0);
  const [grading, setGrading] = useState<Grading>(IDENTITY);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [counted, setCounted] = useState<{ layoutId: string; photos: number } | null>(null);
  // The event of the strip being recomposed decides, not the active one; the layout count stands in meanwhile.
  const slots = counted?.layoutId === layoutId ? counted.photos : (layouts.find((l) => l.id === layoutId)?.photo_count ?? 3);
  const selected = Math.min(slot, slots - 1);

  useEffect(() => {
    let alive = true;
    effectivePhotoCount(item.eventId, layoutId).then(
      (photos) => alive && setCounted({ layoutId, photos }),
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [item.eventId, layoutId]);

  useEffect(() => {
    void listAlternatives(item.id).then(setAlts, (e) => setError(String(e)));
    void listVersions(item.id).then(setVersions, () => undefined);
  }, [item.id]);

  const apply = async () => {
    setBusy(true);
    setError(null);
    try {
      const changedGrading = JSON.stringify(grading) !== JSON.stringify(IDENTITY);
      await recompose(item.id, {
        layoutId: layoutId !== item.layoutId ? layoutId : undefined,
        // A slot picked under another layout may not exist in this one.
        swaps: Object.entries(swaps)
          .map(([s, captureId]) => ({ slot: Number(s), captureId }))
          .filter((s) => s.slot < slots),
        grading: changedGrading ? grading : undefined,
      });
      onDone();
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
      setBusy(false);
    }
  };

  const retake = async () => {
    try {
      const c = await retakeCapture(item.id, deviceId);
      setAlts((a) => [...a, c]);
      setSwaps((s) => ({ ...s, [selected]: c.id }));
    } catch (e) {
      setError(String(e));
    }
  };

  const slider = (key: "brightness" | "contrast" | "saturation", label: Parameters<TFunction>[0], min: number, max: number) => (
    <label className="man-slider">
      {t(label)}
      <input type="range" min={min} max={max} step={0.05} value={grading[key]} onChange={(e) => setGrading({ ...grading, [key]: Number(e.target.value) })} />
    </label>
  );

  return (
    <div className="man-dialog" role="dialog" aria-modal="true">
      <div className="man-dialog-box man-wide">
        <h2>{t("manualRecomposeTitle", { id: item.id })}</h2>
        <p>{t("manualRecomposeHint")}</p>
        <div className="man-row">
          <label>
            {t("manualLayout")}
            <select value={layoutId} onChange={(e) => setLayoutId(e.target.value)}>
              {layouts.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            <input type="checkbox" checked={grading.grayscale} onChange={(e) => setGrading({ ...grading, grayscale: e.target.checked })} /> {t("manualGrayscale")}
          </label>
          {slider("brightness", "manualBrightness", -0.5, 0.5)}
          {slider("contrast", "manualContrast", 0.5, 1.5)}
          {slider("saturation", "manualSaturation", 0, 2)}
        </div>
        <div className="man-row">
          {Array.from({ length: slots }, (_, i) => (
            <Pill key={i} className={selected === i ? "man-on" : ""} onClick={() => setSlot(i)}>
              {t("manualSlot", { n: i + 1 })}
              {swaps[i] ? " *" : ""}
            </Pill>
          ))}
          <Pill onClick={() => void retake()} disabled={!deviceId}>
            {t("manualRetake")}
          </Pill>
        </div>
        <p>{t("manualPickPhoto")}</p>
        <div className="man-alts">
          {alts.map((c) => (
            <button key={c.id} type="button" className={`man-alt${swaps[selected] === c.id ? " man-on" : ""}`} onClick={() => setSwaps({ ...swaps, [selected]: c.id })}>
              <Thumb path={c.path} alt={`#${c.id}`} />
            </button>
          ))}
        </div>
        {versions.length > 1 && (
          <p className="man-path">
            {t("manualVersions")}: {versions.map((v) => t("manualVersionN", { n: v.version })).join(" · ")}
          </p>
        )}
        {error && <p className="op-error-text" role="alert">{error}</p>}
        <div className="settings-actions">
          <Pill variant="solid" disabled={busy} onClick={() => void apply()}>
            {t("manualRecomposeApply")}
          </Pill>
          <Pill onClick={onClose}>
            {t("manualCancel")}
          </Pill>
        </div>
      </div>
    </div>
  );
}
