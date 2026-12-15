import { useState } from "react";
import CameraTest from "./CameraTest";
import CompositionTest from "./CompositionTest";
import PrintTest from "./PrintTest";

function App() {
  const [screen, setScreen] = useState<"camera" | "composition" | "print">("camera");
  return (
    <>
      <nav>
        <button onClick={() => setScreen("camera")} disabled={screen === "camera"}>
          Cámara
        </button>{" "}
        <button onClick={() => setScreen("composition")} disabled={screen === "composition"}>
          Composición
        </button>{" "}
        <button onClick={() => setScreen("print")} disabled={screen === "print"}>
          Impresión
        </button>
      </nav>
      {screen === "camera" ? <CameraTest /> : screen === "composition" ? <CompositionTest /> : <PrintTest />}
    </>
  );
}

export default App;
