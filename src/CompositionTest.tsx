import { useEffect, useState } from "react";
import { composeStrip, listLayouts, previewUrl, type CompositionRecord, type LayoutInfo } from "./lib/compositor";
import { listRecentCaptures } from "./lib/camera";

/** Prueba mínima del compositor: arma una tira con las últimas N fotos. */
export default function CompositionTest() {
  const [layouts, setLayouts] = useState<LayoutInfo[]>([]);
  const [layoutId, setLayoutId] = useState("");
  const [phone, setPhone] = useState("");
  const [grayscale, setGrayscale] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<CompositionRecord | null>(null);
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    listLayouts()
      .then((list) => {
        setLayouts(list);
        if (list.length > 0) setLayoutId(list[0].id);
      })
      .catch((e) => setError(String(e)));
  }, []);

  useEffect(() => {
    return () => {
      if (url) URL.revokeObjectURL(url);
    };
  }, [url]);

  async function onCompose() {
    const layout = layouts.find((l) => l.id === layoutId);
    if (!layout) return;
    setBusy(true);
    setError(null);
    try {
      const captures = await listRecentCaptures(layout.photo_count);
      if (captures.length < layout.photo_count) {
        throw new Error(`Hacen falta ${layout.photo_count} fotos y solo hay ${captures.length}. Sacá más fotos primero.`);
      }
      const record = await composeStrip({
        layoutId,
        // Las más recientes vienen primero: se invierte para respetar el orden de toma.
        captureIds: captures.map((c) => c.id).reverse(),
        texts: phone ? [{ slot: "phone", text: phone }] : [],
        options: { grading: { grayscale } },
      });
      setResult(record);
      setUrl(previewUrl(record));
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main>
      <h1>Prueba de composición</h1>
      <label>
        Diseño:{" "}
        <select value={layoutId} onChange={(e) => setLayoutId(e.target.value)}>
          {layouts.map((l) => (
            <option key={l.id} value={l.id}>
              {l.name || l.id} ({l.photo_count} fotos)
            </option>
          ))}
        </select>
      </label>{" "}
      <label>
        Teléfono: <input value={phone} onChange={(e) => setPhone(e.target.value)} />
      </label>{" "}
      <label>
        <input type="checkbox" checked={grayscale} onChange={(e) => setGrayscale(e.target.checked)} /> Blanco y negro
      </label>{" "}
      <button onClick={() => void onCompose()} disabled={busy || !layoutId}>
        {busy ? "Componiendo..." : "Componer con las últimas fotos"}
      </button>
      {url && result && (
        <div>
          <img src={url} alt="Vista previa de la tira" style={{ maxWidth: "100%", maxHeight: 480 }} />
          <p>
            Resultado: {result.width}x{result.height} en {result.path}
          </p>
        </div>
      )}
      {error && <p role="alert">Error: {error}</p>}
    </main>
  );
}
