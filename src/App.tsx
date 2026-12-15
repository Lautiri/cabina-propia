import { useState } from "react";
import CameraTest from "./CameraTest";
import CompositionTest from "./CompositionTest";

function App() {
  const [screen, setScreen] = useState<"camera" | "composition">("camera");
  return (
    <>
      <nav>
        <button onClick={() => setScreen("camera")} disabled={screen === "camera"}>
          Cámara
        </button>{" "}
        <button onClick={() => setScreen("composition")} disabled={screen === "composition"}>
          Composición
        </button>
      </nav>
      {screen === "camera" ? <CameraTest /> : <CompositionTest />}
    </>
  );
}

export default App;
