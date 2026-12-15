import { useCallback, useEffect, useRef, useState } from "react";
import {
  capturePhoto,
  getSetting,
  listCameras,
  setSetting,
  startPreview,
  type CameraDevice,
  type CaptureRecord,
} from "./lib/camera";

const MIRROR_KEY = "preview.mirror";

/** Minimal end-to-end check of native capture: preview, selector, capture. */
export default function CameraTest() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const stopRef = useRef<(() => Promise<void>) | null>(null);
  const [cameras, setCameras] = useState<CameraDevice[]>([]);
  const [deviceId, setDeviceId] = useState("");
  const [mirror, setMirror] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [last, setLast] = useState<CaptureRecord | null>(null);
  const [error, setError] = useState<string | null>(null);

  const stop = useCallback(async () => {
    const stopFn = stopRef.current;
    stopRef.current = null;
    setPreviewing(false);
    if (stopFn) await stopFn();
  }, []);

  const start = useCallback(
    async (id: string, mirrorOn: boolean) => {
      await stop();
      if (!id) return;
      try {
        stopRef.current = await startPreview({ deviceId: id, mirror: mirrorOn }, async (jpeg) => {
          const bitmap = await createImageBitmap(new Blob([jpeg], { type: "image/jpeg" }));
          const canvas = canvasRef.current;
          if (canvas) {
            canvas.width = bitmap.width;
            canvas.height = bitmap.height;
            canvas.getContext("2d")?.drawImage(bitmap, 0, 0);
          }
          bitmap.close();
        });
        setPreviewing(true);
        setError(null);
      } catch (e) {
        setError(String(e));
      }
    },
    [stop],
  );

  useEffect(() => {
    (async () => {
      try {
        const [list, savedMirror] = await Promise.all([listCameras(), getSetting<boolean>(MIRROR_KEY)]);
        setCameras(list);
        setMirror(savedMirror ?? false);
        if (list.length > 0) setDeviceId(list[0].id);
      } catch (e) {
        setError(String(e));
      }
    })();
    return () => {
      void stop();
    };
  }, [stop]);

  useEffect(() => {
    if (deviceId) void start(deviceId, mirror);
  }, [deviceId, mirror, start]);

  async function onMirrorChange(next: boolean) {
    setMirror(next);
    await setSetting(MIRROR_KEY, next);
  }

  async function onCapture() {
    try {
      setLast(await capturePhoto({ deviceId }));
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <main>
      <h1>Prueba de cámara</h1>
      <label>
        Cámara:{" "}
        <select value={deviceId} onChange={(e) => setDeviceId(e.target.value)}>
          {cameras.length === 0 && <option value="">No se encontraron cámaras</option>}
          {cameras.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
      </label>{" "}
      <label>
        <input type="checkbox" checked={mirror} onChange={(e) => void onMirrorChange(e.target.checked)} /> Espejar
        vista previa
      </label>
      <div>
        <canvas ref={canvasRef} style={{ width: 640, maxWidth: "100%", background: "#000" }} />
      </div>
      <button onClick={() => void onCapture()} disabled={!previewing}>
        Sacar foto
      </button>
      {last && (
        <p>
          Foto guardada: {last.width}x{last.height} en {last.path}
        </p>
      )}
      {error && <p role="alert">Error: {error}</p>}
    </main>
  );
}
