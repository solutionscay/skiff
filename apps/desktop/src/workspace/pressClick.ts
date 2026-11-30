/**
 * A click on a row that the side panel draws again during the press.
 *
 * A press on another Host's tree switches to that Host on pointerdown. The
 * switch changes what a row shows (the Admiral's watcher state reads the
 * Host's daemon), so the next frame draws a new row in the old one's place
 * while the button is down. The browser then sends the click to no row, and
 * the first click on a remote Skipper only switched the Host. Here the new
 * row with the same key gets the click at release.
 */

/** The row button under `target`: a button with a session id or a row key. A button inside a row (⋯) is not the row. */
function rowOf(target: EventTarget | null): HTMLElement | null {
  const b = (target as Element | null)?.closest?.("button") as HTMLElement | null | undefined;
  return b && (b.dataset.session || b.dataset.key) ? b : null;
}

const keyOf = (row: HTMLElement) => (row.dataset.session ? "s:" + row.dataset.session : "k:" + row.dataset.key);

/** A press that moves further than this is a drag, not a click. */
const SLOP = 4;

export function keepPressedClick(tree: HTMLElement) {
  let down: { row: HTMLElement; key: string; x: number; y: number } | null = null;
  // The new row that got the click at release. A trusted click that still
  // reaches it is the same click, so it does not run twice.
  let sent: HTMLElement | null = null;
  tree.addEventListener("pointerdown", (ev: PointerEvent) => {
    sent = null;
    const row = ev.button === 0 ? rowOf(ev.target) : null;
    down = row ? { row, key: keyOf(row), x: ev.clientX, y: ev.clientY } : null;
  }, true);
  tree.addEventListener("pointerup", (ev: PointerEvent) => {
    const d = down;
    down = null;
    if (!d || ev.button !== 0 || d.row.isConnected) return;
    const row = rowOf(ev.target);
    if (!row || row === d.row || keyOf(row) !== d.key) return;
    if (Math.abs(ev.clientX - d.x) > SLOP || Math.abs(ev.clientY - d.y) > SLOP) return;
    sent = row;
    row.click();
  }, true);
  tree.addEventListener("click", (ev: MouseEvent) => {
    if (!ev.isTrusted) return;
    const twice = !!sent && sent.contains(ev.target as Node);
    sent = null;
    if (twice) ev.stopPropagation();
  }, true);
}
