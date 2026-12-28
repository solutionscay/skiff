import { accepts, invokeAt, pageRoute } from "../platform/invoke";
import { Channel } from "@tauri-apps/api/core";

import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";

import { coverLedgerMotion } from "../workspace/ledgerMotion";
import { remoteWheelInput } from "./remoteWheel";
import { handleOsc52 } from "./osc52";
import { park } from "./terminalHost";

import { toBytes } from "../platform/ipcBytes";

import { applyPaneTheme } from "../appearance/themes";
import { appKey } from "../app/keyboard";
import { render, scheduleRender } from "../app/render";
import { traceEcho, traceGl, traceKey, traceOutput, traceRender, traceSend } from "../diagnostics/latency";
import { viewOpened, work } from "../diagnostics/stalls";
import { markClear, watchSelection } from "../diagnostics/clipTrace";

import { FONT_DEFAULT, S, sessions } from "../app/state";
import { alignCellWidth } from "./terminalFit";
import { paneFontSize } from "./terminalFont";
import { place, shownIds } from "../app/stateQueries";
import { bySessionPriority } from "../workspace/model";
import { isSlot } from "../workspace/layoutSlots";
import type { SessionInfo } from "../platform/types";
import { guardPasteEvents } from "./pasteClean";
import { opening, type Pane, panes } from "./terminalState";
import { type GlassRenderer, startFrame } from "./terminalGlass";
import { hostInvoke } from "../app/hostCaps";

/** `builtin:foot` (skiff-core/themes/foot.toml), until a theme applies. The peek wears it too: its ground is in terminal.css. */
export const TERM_THEME = {
  background: "#130d21",
  foreground: "#dac6f9",
  cursor: "#e0ccff",
  cursorAccent: "#130d21",
  selectionBackground: "#604e79",
  selectionForeground: "#ffffff",
  black: "#302c36",
  red: "#fa9390",
  green: "#76cb89",
  yellow: "#f2b036",
  blue: "#82b7fd",
  magenta: "#d59ae8",
  cyan: "#27ccce",
  white: "#cabde0",
  brightBlack: "#8f82a3",
  brightRed: "#febab6",
  brightGreen: "#98e2a8",
  brightYellow: "#ffcf84",
  brightBlue: "#aed0fe",
  brightMagenta: "#ecb7fd",
  brightCyan: "#69e4e5",
  brightWhite: "#f6f4fb",
};

/**
 * Set when skiffd restarts. A restored session keeps its id, so a key or a
 * mouse report sent meanwhile would reach the new shell as text.
 */
let inputOff = false;

/** Drops all terminal input while `off`. A restart reloads the page after. */
export function muteInput(off: boolean) {
  inputOff = off;
}

export function openPane(id: string): Promise<Pane> {
  const existing = panes.get(id);
  if (existing) return Promise.resolve(existing);
  let pending = opening.get(id);
  if (!pending) {
    const requests = opening;
    pending = createPane(id).finally(() => requests.delete(id));
    opening.set(id, pending);
  }
  return pending;
}

/** Covers of the terminal area, including panes still opening. */
const covers = new Set<string>();
let panesCovered = false;
/** These two covers also hide the side panel, the banner and the Ledger. */
export const panelsCovered = () => covers.has("mission") || covers.has("settings");

/** True when the last cover was removed and the owner can repaint the panes. */
export function coverPanes(covered: boolean, by = "preview") {
  const wasCovered = panesCovered;
  const panelsWereCovered = panelsCovered();
  if (covered && !covers.has(by)) viewOpened();
  if (covered) covers.add(by);
  else covers.delete(by);
  panesCovered = covers.size > 0;
  if (panelsWereCovered !== panelsCovered()) {
    document.body.classList.toggle("panels-covered", !panelsWereCovered);
    coverLedgerMotion(!panelsWereCovered);
    if (panelsWereCovered) render("uncover");
  }
  if (!panesCovered && (glWanted.size || warming)) scheduleWebgl();
  return wasCovered && !panesCovered;
}

/**
 * xterm 6 has no public render pause. Gate its final render callback so even
 * a frame queued before the preview opened cannot paint through it. Keep
 * refreshRows running: it owns the synchronized-output timeout and modes.
 * DOM selection and focus updates also draw rows directly, so gate each
 * renderer when xterm installs it. Parsing, acknowledgements,
 * selection and the viewport remain live; uncover requests one full refresh.
 */
function gatePaneRendering(term: Terminal) {
  type Renderer = GlassRenderer & { renderRows(start: number, end: number): void };
  const { _renderService: service } = (term as unknown as {
    _core: { _renderService: {
      _renderer: { value: Renderer | undefined };
      _renderRows(start: number, end: number): void;
      setRenderer(renderer: Renderer | undefined): void;
    } };
  })._core;
  const gateRenderer = (renderer: Renderer | undefined) => {
    if (!renderer) return;
    const renderRows = renderer.renderRows;
    renderer.renderRows = (start, end) => {
      if (panesCovered) return;
      startFrame(renderer, term);
      renderRows.call(renderer, start, end);
    };
  };
  gateRenderer(service._renderer.value);
  const setRenderer = service.setRenderer;
  service.setRenderer = (renderer) => {
    gateRenderer(renderer);
    setRenderer.call(service, renderer);
  };
  const renderRows = service._renderRows;
  service._renderRows = (start, end) => {
    // A queued frame can start xterm's mode 2026 timeout without drawing.
    if (!panesCovered || term.modes.synchronizedOutputMode) renderRows.call(service, start, end);
  };
}

/** The room between two lines of text, in every pane. */
export const LINE_HEIGHT = 1.3;
export const FONT = "JetBrains Mono, ui-monospace, monospace";

/**
 * xterm measures a cell once, when the terminal opens. A font that is not
 * loaded yet gives the fallback's width, and the fit leaves an empty margin
 * until a reload. So every terminal waits for the bundled font.
 */
const fontReady = Promise.all(
  ["400", "700"].map((w) => document.fonts.load(`${w} ${FONT_DEFAULT}px "JetBrains Mono"`)),
).catch(() => undefined);

async function createPane(id: string): Promise<Pane> {
  const route = pageRoute();
  await fontReady;
  if (route && !accepts(route)) throw new Error("The Host changed. The page subscribes again.");
  const el = document.createElement("div");
  el.className = "pane";
  park.appendChild(el);

  const info = sessions.get(id);
  const term = new Terminal({
    cols: info?.cols ?? 80,
    rows: info?.rows ?? 24,
    theme: TERM_THEME,
    fontFamily: FONT,
    fontSize: paneFontSize(id),
    lineHeight: LINE_HEIGHT,
    cursorBlink: true,
    // The daemon's snapshot holds 2000 lines. A pane shown again after it
    // was parked keeps that much, so every pane keeps that much.
    scrollback: 2000,
    allowProposedApi: true,
  });
  handleOsc52(term, id);
  const fit = new FitAddon();
  term.loadAddon(fit);
  const search = new SearchAddon();
  term.loadAddon(search);
  const box = document.createElement("div");
  box.className = "term-box";
  el.appendChild(box);
  const pane: Pane = { hostId: info?.hostId, el, term, fit, search, parked: false, stream: 0, wrote: 0, unacked: 0, acking: false, sub: Promise.resolve() };
  applyPaneTheme(id, pane);
  term.open(box);
  alignCellWidth(term);
  guardPasteEvents(term, box);
  watchSelection(id, term);
  gatePaneRendering(term);

  // Returning false keeps the key out of the PTY. The window listener acts on it.
  term.attachCustomKeyEventHandler((e) => {
    // A key can reach the old textarea before focus catches up with a
    // keyboard jump. Check the pane itself, even for equal ids on two Hosts.
    if (S.focused !== id || panes.get(id) !== pane || pane.parked || S.groupPicked) {
      e.preventDefault();
      return false;
    }
    traceKey(id, e);
    // Ctrl+Backspace deletes a word, as in VS Code: ^W works in bash, zsh,
    // fish, vim and the agents. xterm.js would send ^H, one character.
    if (e.key === "Backspace" && e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      if (e.type === "keydown") term.input("\x17");
      e.preventDefault();
      return false;
    }
    return appKey(e) === null;
  });

  const send = (data: string) => {
    if (inputOff) return;
    const sent = traceSend(id);
    hostInvoke("session_terminal", "pty_write", { session: id, data, origin: "terminal" }, info?.hostId).then(sent, console.error);
  };
  if (route?.endpoint) {
    term.onData(remoteWheelInput(term, send, () => {
      const owner = pageRoute();
      const stream = pane.stream;
      return () => !inputOff && accepts(owner) && panes.get(id) === pane && !pane.parked && pane.stream === stream;
    }));
  } else {
    term.onData(send);
  }
  term.onRender(() => {
    traceRender(id);
    if (!pane.parked && pane.wrote === pane.stream && el.parentElement !== park) {
      notePicture(pane);
    }
  });

  const drop = () => {
    term.dispose();
    el.remove();
  };
  try {
    await streamOutput(id, pane);
  } catch (e) {
    drop();
    throw e;
  }
  // session_removed may have arrived during the await.
  if ((route && !accepts(route)) || !sessions.has(id)) {
    if (route) stopOutput(id, pane, route);
    drop();
    throw new Error(`session ${id} is gone`);
  }

  panes.set(id, pane);
  return pane;
}

/**
 * Subscribes the pane to its session: a snapshot, then live output.
 * `fromBottom`: the rows the view sat above the bottom. The snapshot resets
 * the view; once xterm has parsed what came, the view goes back there.
 */
function streamOutput(id: string, pane: Pane, fromBottom = 0): Promise<void> {
  const n = ++pane.stream;
  const route = pageRoute();
  const channel = new Channel<unknown>();
  let parsing = 0;
  let first = true;
  channel.onmessage = (m) => {
    if (!accepts(route)) return;
    // A chunk can still arrive after a park, or after session_removed
    // disposed the terminal.
    const s = sessions.get(id);
    if (!s || pane.stream !== n) return;
    // skiffd's times for the next chunk, sent while the trace runs.
    if (traceEcho(id, m)) return;
    const bytes = toBytes(m);
    // The first chunk of a stream is the snapshot, which redraws the screen.
    if (first) markClear(pane.term, "snapshot");
    first = false;
    const traced = traceOutput(id, bytes.length);
    parsing++;
    const queued = performance.now();
    pane.term.write(bytes, () => {
      traced?.();
      // xterm parses in slices between frames: a long wait here is output it fell behind on.
      work(`xterm parse ${bytes.length} B`, performance.now() - queued);
      if (!accepts(route) || pane.stream !== n) return;
      if (--parsing === 0 && fromBottom > 0) {
        const b = pane.term.buffer.active;
        pane.term.scrollToLine(Math.max(0, b.baseY - fromBottom));
        fromBottom = 0;
      }
      ackOutput(id, pane, n, bytes.length);
      pane.wrote = n;
    });
    const now = Date.now();
    if ((s.skipper || s.coordinator) && !s.retiring && s.state !== "done" &&
        Math.floor(now / 60_000) !== Math.floor(s.last_output_at / 60_000)) scheduleRender("skipper-output");
    s.last_output_at = now;
  };
  pane.unacked = 0;
  return hostInvoke("session_terminal", "subscribe_output", { session: id, stream: n, onOutput: channel }, pane.hostId);
}

/**
 * Tells Rust that xterm parsed `bytes`, so it keeps sending. One call is in
 * flight at a time; acks that arrive meanwhile add up for the next one.
 */
function ackOutput(id: string, pane: Pane, stream: number, bytes: number) {
  pane.unacked += bytes;
  if (pane.acking) return;
  pane.acking = true;
  const sent = pane.unacked;
  pane.unacked = 0;
  hostInvoke("session_terminal", "ack_output", { session: id, stream, bytes: sent }, pane.hostId)
    .catch(console.error)
    .finally(() => {
      pane.acking = false;
      // What is left belongs to the current stream: a new one resets it.
      if (pane.unacked) ackOutput(id, pane, pane.stream, 0);
    });
}

/** A pane out of the layout stops its stream; showing it again redraws it from a snapshot. */
export function parkPane(id: string, pane: Pane) {
  glWanted.delete(pane);
  park.appendChild(pane.el);
  if (pane.parked) return;
  pane.parked = true;
  stopOutput(id, pane);
}

function stopOutput(id: string, pane: Pane, route = pageRoute()) {
  pane.stream++;
  if (route) pane.sub = pane.sub.then(() => invokeAt<void>(route, "unsubscribe_output", { session: id })).catch(console.error);
}

/** Release a removed session on its owning Host, including a subscribe still in flight. */
export function disposePane(id: string) {
  const pane = panes.get(id);
  if (!pane) return;
  if (!pane.parked) stopOutput(id, pane);
  forgetWebgl(pane);
  panes.delete(id);
  pane.term.dispose();
  pane.el.remove();
}

/**
 * After a reload: each shown pane streams again on the new connection, from
 * a snapshot, and keeps its scroll position. Parked panes stay parked.
 */
export function reattachPanes() {
  for (const [id, pane] of panes) {
    if (pane.parked) continue;
    const b = pane.term.buffer.active;
    const fromBottom = b.baseY - b.viewportY;
    pane.sub = pane.sub.then(() => streamOutput(id, pane, fromBottom)).catch(console.error);
  }
}

export function unparkPane(id: string, pane: Pane) {
  if (!pane.parked) return;
  pane.parked = false;
  // The app or pane font size may have changed while it was parked.
  const size = paneFontSize(id);
  if (pane.term.options.fontSize !== size) pane.term.options.fontSize = size;
  pane.sub = pane.sub.then(() => streamOutput(id, pane)).catch(console.error);
}

// WebKit drops contexts past 16. Count actual panes across Hosts, even
// when two Hosts use the same session id.
const GL_KEEP = 14;
const glOrder = new Set<Pane>();
const glWanted = new Set<Pane>();
const painted = new WeakMap<Pane, number>();
// A synchronous context load can block a key for 200 ms. Give the first
// burst of typing a head start. Only input can extend the wait after the
// first picture: a working agent can redraw every 100 ms indefinitely.
const FIRST_PICTURE_MS = 2000;
const WARM_DELAY_MS = 5000;
let visibleAfter = 0;
let warmAfter = performance.now() + WARM_DELAY_MS;
let scheduled = false;
let retry: ReturnType<typeof setTimeout> | undefined;

function notePicture(pane: Pane) {
  if (painted.get(pane) === pane.stream) return;
  painted.set(pane, pane.stream);
  const now = performance.now();
  visibleAfter = Math.max(visibleAfter, now + FIRST_PICTURE_MS);
  warmAfter = now + WARM_DELAY_MS;
  if (glWanted.size || warming) scheduleWebgl();
}

for (const type of ["keydown", "pointerdown", "wheel"]) {
  window.addEventListener(type, () => {
    const now = performance.now();
    visibleAfter = Math.max(visibleAfter, now + (type === "keydown" ? 1000 : 500));
    warmAfter = now + WARM_DELAY_MS;
  }, { capture: true, passive: true });
}

window.addEventListener("visibilitychange", () => {
  if (!document.hidden && (glWanted.size || warming)) scheduleWebgl();
});

export function forgetWebgl(pane: Pane) {
  glWanted.delete(pane);
  glOrder.delete(pane);
}

/** Keep a warm context or request one after the first picture. */
export function queueWebgl(pane: Pane) {
  if (pane.webgl) {
    glOrder.delete(pane);
    glOrder.add(pane);
    return;
  }
  glWanted.add(pane);
  scheduleWebgl();
}

// Yield a paint and an input turn between loads. Check activity again
// inside the callback: a keystroke may have arrived during the wait.
function scheduleWebgl() {
  if (scheduled) return;
  // A visible pane must not inherit a pending warm-up timer.
  if (retry !== undefined) {
    clearTimeout(retry);
    retry = undefined;
  }
  scheduled = true;
  requestAnimationFrame(() => {
    if (window.requestIdleCallback) window.requestIdleCallback(drainWebgl, { timeout: 100 });
    else setTimeout(drainWebgl, 0);
  });
}

/** True when each shown pane has written its screen. The board closes on that, or after a few frames. */
export function panesDrawn(): boolean {
  return shownIds().every((id) => {
    const pane = panes.get(id);
    return isSlot(id) || (!!pane && pane.wrote === pane.stream);
  });
}

function nextWebgl(shown: string[]) {
  const waiting = (id: string) => {
    const pane = panes.get(id);
    return pane && !pane.parked && glWanted.has(pane);
  };
  if (S.focused && shown.includes(S.focused) && waiting(S.focused)) return S.focused;
  return shown.find(waiting);
}

function drainWebgl() {
  scheduled = false;
  if (document.hidden || panesCovered) return;
  const shown = shownIds();
  // The last pane to draw wakes the queue. An attach reply alone does
  // not mean the snapshot has reached the screen.
  for (const id of shown) {
    if (isSlot(id)) continue;
    const p = panes.get(id);
    if (!p || p.parked || painted.get(p) !== p.stream) return;
  }
  const id = nextWebgl(shown);
  if (!id && !warming) return;
  const delay = (id ? visibleAfter : warmAfter) - performance.now();
  if (delay > 0) {
    retry = setTimeout(() => {
      retry = undefined;
      scheduleWebgl();
    }, delay);
    return;
  }
  if (id) {
    const pane = panes.get(id)!;
    glWanted.delete(pane);
    attachWebgl(id, pane);
    if (glWanted.size || warming) scheduleWebgl();
  } else if (warming) warmNext();
}

/** Gives the pane a WebGL renderer now, and drops the oldest contexts past the limit. */
function attachWebgl(id: string, pane: Pane, warm = false) {
  const t0 = performance.now();
  try {
    // WebKitGTK without DMA-BUF shows the WebGL canvas one frame late unless the
    // drawing buffer is kept. Echo drops from ~600 ms to ~30 ms.
    const gl = new WebglAddon(true);
    gl.onContextLoss(() => {
      if (pane.webgl !== gl) return;
      glOrder.delete(pane);
      gl.dispose();
      pane.webgl = undefined;
      // A shown pane gets a new context; a parked one when it shows again.
      if (panes.get(id) === pane && !pane.parked && shownIds().includes(id)) queueWebgl(pane);
    });
    const t1 = performance.now();
    pane.term.loadAddon(gl);
    pane.webgl = gl;
    traceGl(id, t1 - t0, performance.now() - t1, warm);
  } catch (e) {
    console.warn("WebGL renderer unavailable, using DOM renderer", e);
    return;
  }
  glOrder.add(pane);
  for (const old of glOrder) {
    if (glOrder.size <= GL_KEEP) break;
    if (!old.parked) continue;
    glOrder.delete(old);
    const addon = old.webgl;
    old.webgl = undefined;
    addon?.dispose();
  }
}

let warming = false;
const warmed = new WeakSet<Pane>();
const failed = new WeakSet<SessionInfo>();

/** Startup warming takes the same idle turns, after visible panes. */
export function warmPanes() {
  warming = true;
  scheduleWebgl();
}

function warmNext() {
  const id = glOrder.size < GL_KEEP && nextToWarm();
  if (!id) {
    warming = false;
    return;
  }
  const pane = panes.get(id);
  if (pane) {
    if (pane.parked && !pane.webgl) attachWebgl(id, pane, true);
    warmed.add(pane);
    scheduleWebgl();
    return;
  }
  const session = sessions.get(id)!;
  openPane(id).then(p => {
    if (panes.get(id) === p && !shownIds().includes(id)) parkPane(id, p);
  }).catch(() => failed.add(session)).finally(scheduleWebgl);
}

/** The next session with no warm pane, nearest project first. */
function nextToWarm(): string | null {
  const order = S.projects.map((p) => p.name);
  const at = Math.max(0, order.indexOf(S.selectedProject ?? ""));
  const rank = (s: SessionInfo) => {
    const i = order.indexOf(place(s)?.project.name ?? "");
    return i < 0 ? order.length : (i - at + order.length) % order.length;
  };
  const list = [...sessions.values()].sort((a, b) => rank(a) - rank(b) || bySessionPriority(a, b));
  for (const s of list) {
    if (failed.has(s)) continue;
    const p = panes.get(s.id);
    if (!p || (p.parked && !p.webgl && !warmed.has(p))) return s.id;
  }
  return null;
}
