/**
 * A touchpad pinch on Linux. The app sends each step as `skiff:pinch`
 * (src-tauri `pinch.rs`), with WebKitGTK's own page zoom off. Over a view
 * marked `data-pinch` (the Recorder lanes, the Mission Control canvas) the
 * step becomes the Ctrl+wheel that view already zooms with; elsewhere it does
 * nothing. WebKit on macOS sends a pinch as Ctrl+wheel itself.
 */
import { listen } from "@tauri-apps/api/event";

/** The wheel `deltaY` per unit of log scale, the inverse of the views' 0.0015. */
const DELTA_PER_LOG_SCALE = 1 / 0.0015;

/** The Ctrl+wheel `deltaY` for a pinch step: spreading the fingers (`ratio` > 1) goes up, as in Chromium. */
function pinchDeltaY(ratio: number): number {
  return -Math.log(ratio) * DELTA_PER_LOG_SCALE;
}

void listen<{ ratio: number; x: number; y: number }>("skiff:pinch", ({ payload: { ratio, x, y } }) => {
  const at = document.elementFromPoint(x, y);
  if (!at?.closest("[data-pinch]")) return;
  at.dispatchEvent(new WheelEvent("wheel", {
    deltaY: pinchDeltaY(ratio), deltaMode: WheelEvent.DOM_DELTA_PIXEL, ctrlKey: true,
    clientX: x, clientY: y, bubbles: true, cancelable: true,
  }));
});
