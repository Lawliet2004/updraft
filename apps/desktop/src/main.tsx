import { getCurrentWindow } from "@tauri-apps/api/window";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { Bar } from "./Bar";
import { Overlay } from "./Overlay";
import { SettingsWindow } from "./Settings";
import "./styles.css";
import { useTheme } from "./theme";

const { label } = getCurrentWindow();
document.documentElement.dataset["window"] = label.startsWith("overlay") ? "overlay" : label;

function App() {
  useTheme();
  if (label === "bar") return <Bar />;
  if (label === "settings") return <SettingsWindow />;
  return <Overlay />;
}

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
