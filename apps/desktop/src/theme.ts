import { useEffect } from "react";
import { useOverview } from "./api";

/** Applies the chosen theme and size to the whole page. */
export function useTheme() {
  const overlay = useOverview()?.settings.overlay;
  useEffect(() => {
    if (!overlay) return;
    const { dataset, style } = document.documentElement;
    if (overlay.theme === "system") delete dataset["theme"];
    else dataset["theme"] = overlay.theme;
    if (dataset["window"] === "bar") style.fontSize = `${16 * overlay.scale}px`;
  }, [overlay]);
}
