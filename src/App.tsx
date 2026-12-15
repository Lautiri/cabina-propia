import { useState } from "react";
import BoothApp from "./booth/BoothApp";
import CameraTest from "./CameraTest";
import CompositionTest from "./CompositionTest";
import PrintTest from "./PrintTest";

/** The booth is the product; the hardware test screens stay reachable at `#dev` for diagnostics. */
function DevScreens() {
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

function App() {
  return window.location.hash === "#dev" ? <DevScreens /> : <BoothApp />;
}

export default App;
