import type { Terminal } from "@xterm/xterm";

/** Keep xterm's encoded wheel reports (including coordinates and modifiers) in order.
 * A TUI at the end of its history may never redraw, so bound the redraw wait. */
export function remoteWheelInput(term: Terminal, send: (data: string) => void, capture: () => () => boolean) {
  let active = () => false;
  let wheel: WheelEvent | undefined;
  let pending = "";
  let frame = 0;
  let waitUntil = 0;
  term.attachCustomWheelEventHandler(event => {
    wheel = event;
    return true;
  });
  term.onWriteParsed(() => { waitUntil = 0; });

  function flush() {
    frame = 0;
    if (!active() || term.modes.mouseTrackingMode === "none") {
      pending = "";
      return;
    }
    if (performance.now() < waitUntil) {
      frame = requestAnimationFrame(flush);
      return;
    }
    const batch = pending;
    pending = "";
    waitUntil = performance.now() + 100;
    send(batch);
  }

  return (data: string) => {
    if (wheel?.eventPhase && term.modes.mouseTrackingMode !== "none") {
      if (!frame || !active()) {
        active = capture();
        pending = "";
      }
      pending += data;
      if (!frame) frame = requestAnimationFrame(flush);
      return;
    }
    // A key following a wheel report sends both immediately, in input order.
    if (frame) {
      cancelAnimationFrame(frame);
      frame = 0;
      if (active() && term.modes.mouseTrackingMode !== "none") data = pending + data;
      pending = "";
    }
    send(data);
  };
}
