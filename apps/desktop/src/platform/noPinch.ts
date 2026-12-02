/**
 * A trackpad pinch does nothing. WebKit sends one as a wheel with `ctrlKey`
 * set while the Control key is up; that wheel stops here, before any view
 * zooms or scrolls with it. The key's state comes from key and pointer
 * events, which carry the real modifiers. (On Linux the app drops the pinch
 * before the page: src-tauri `pinch.rs`.)
 */

let controlDown = false;
const track = (e: KeyboardEvent | PointerEvent) => (controlDown = e.ctrlKey);
for (const type of ["keydown", "keyup", "pointermove", "pointerdown"] as const) {
  window.addEventListener(type, track, { capture: true, passive: true });
}
window.addEventListener("blur", () => (controlDown = false));

window.addEventListener("wheel", (e) => {
  if (!e.ctrlKey || controlDown) return;
  e.preventDefault();
  e.stopImmediatePropagation();
}, { capture: true, passive: false });
