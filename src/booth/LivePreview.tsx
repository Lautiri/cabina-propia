import { useEffect, useRef } from "react";
import { startPreview } from "../lib/camera";

interface Props {
  deviceId: string | undefined;
  width: number;
  height: number;
  mirror: boolean;
  active: boolean;
  onStatus: (ok: boolean) => void;
}

const RETRY_MS = 4000;

/** Full-bleed live camera feed. Retries on failure so a replugged camera recovers on its own. */
export default function LivePreview({ deviceId, width, height, mirror, active, onStatus }: Props) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const onStatusRef = useRef(onStatus);
  onStatusRef.current = onStatus;

  useEffect(() => {
    if (!active || !deviceId) return;
    let cancelled = false;
    let stop: (() => Promise<void>) | null = null;
    let retry: ReturnType<typeof setTimeout> | null = null;

    const begin = async () => {
      try {
        const stopFn = await startPreview({ deviceId, width, height, mirror }, async (jpeg) => {
          const bitmap = await createImageBitmap(new Blob([jpeg], { type: "image/jpeg" }));
          const canvas = canvasRef.current;
          if (canvas) {
            if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
            if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
            canvas.getContext("2d")?.drawImage(bitmap, 0, 0);
          }
          bitmap.close();
        });
        if (cancelled) {
          await stopFn();
          return;
        }
        stop = stopFn;
        onStatusRef.current(true);
      } catch {
        if (cancelled) return;
        onStatusRef.current(false);
        retry = setTimeout(() => void begin(), RETRY_MS);
      }
    };
    void begin();

    return () => {
      cancelled = true;
      if (retry) clearTimeout(retry);
      if (stop) void stop().catch(() => undefined);
    };
  }, [deviceId, width, height, mirror, active]);

  return <canvas ref={canvasRef} className="booth-preview" aria-hidden="true" />;
}
