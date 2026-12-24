import { accepts, pageRoute } from "../platform/invoke";
/**
 * The peek: what the main area shows over the panes for a file, folder or
 * change row. It is not a session to the user: no sidebar row, no group, no
 * split. skiffd owns its PTY, flagged `peek`, so it is not saved or listed.
 *
 * The current row owns the preview. `select()` in keyboard.ts starts it. A
 * render only ends it, when the current row is no longer its row. One
 * generation number guards every change to what shows, so a late reply from
 * a row the user left cannot show anything.
 *
 * A preview is a card (folder, an app that opens the file, or a placeholder),
 * a command in a terminal (a diff, a terminal tool), or a card with a command
 * over it. A remote Host's diff is a card too: its git's text, drawn by
 * diffView.ts, with no command on this Mac. A local diff with a renderer
 * (Settings › Open with › Diffs) runs Skiff's diff runner (`skiff open-with
 * render`): a terminal tool from the start, it shows at once, its row owns
 * it, and it ends with its preview. Any other command starts hidden, and
 * what it does decides what shows:
 * - It takes the terminal (raw input or the alternate screen), as `micro`,
 *   `less` or a pager does: a terminal tool. The peek shows. When the tool
 *   exits, the peek closes.
 * - It prints and exits: the peek shows the output until a key.
 * - It prints nothing and exits, or keeps running without the terminal: an
 *   app with a window of its own. The peek never shows, and the app runs on.
 *   If it prints and exits later, while its row is still current, its
 *   output shows then.
 */
import { Channel, invoke } from "../platform/invoke";
import { handleOsc52 } from "./osc52";
import { copyText, pasteText } from "../platform/clipboard";
import { traceCopy, tracePaste } from "../diagnostics/clipTrace";
import { showError } from "../ui/alerts";
import { appKey, currentRow, itemKey } from "../app/keyboard";
import { render } from "../app/renderRequest";
import type { Action } from "../app/keys";
import { S, sessions } from "../app/state";
import type { SessionInfo } from "../platform/types";
import { toBytes } from "../platform/ipcBytes";
import { traceEcho } from "../diagnostics/latency";
import { openUrl } from "../platform/os";
import type { Preview } from "../workspace/rowActs";
import { rowActs } from "../workspace/rowActs";

import { pasteInto } from "./pasteClean";
import { panes } from "./terminalState";
import { fitShown } from "./terminal";
import { coverPanes, FONT, TERM_THEME } from "./terminalRuntime";
import { t } from "../i18n";
import { hostInvoke } from "../app/hostCaps";
import { dataEpoch } from "../app/dataPlane";
import { isRemote } from "../app/hosts";
import type { HostFile } from "../platform/types";
import { allChanges, buildCard, cardAction, clearCard, mountCard, peekOverSettings, peekRoot, slot } from "./peekCard";
import { exitAction, newPeek, tookTerminal, type Peek } from "./peekTerminal";
import type { Gate } from "./peekHostView";
import { showDiff, showFile, showRead } from "./peekHostReads";
import { splitPath } from "../workspace/paths";

/** Where to find tools for a row that has none. */
const TOOLS_URL = "https://github.com/solutionscay/skiff/wiki/Open-with";

/** A command that has not taken the terminal by now is an app with its own window. */
const APP_AFTER_MS = 3000;
/** The diff runner's last output: `skiff_core::open::RENDER_DONE_OSC`. */
const RENDER_DONE_OSC = 7750;
/** The diff runner's exit codes that name a stage: `skiff_core::open::render_exit`. */
const RENDER_EXIT = { cannotRun: 126, producer: 90, cwd: 91, signal: 92, interrupted: 130 } as const;
/** After an exit, output still on its way comes within this. A runner's done mark ends the wait sooner. */
const DRAIN_MAX_MS = 2000;
/** With no done mark, output is drained once none came for this long. */
const DRAIN_QUIET_MS = 150;

type Opened =
  | { kind: "run"; script: string; cwd: string }
  | { kind: "render"; program: string; args: string[]; cwd: string; label: string }
  | { kind: "default" }
  | { kind: "no_app"; message: string };

type FilePreview = { script: string | null; cwd: string; app: string; peek: boolean };

/** The preview of the current row. Closed: the user closed it, the row stays current. */
interface Active {
  key: string;
  gen: number;
  /** The preview takes the keys when it is ready. */
  keys: boolean;
  closed: boolean;
  /** A ledger result shown over the row: its own preview, read again on a new data connection. */
  result?: { uid: string; title: string; hostId?: string };
}

let active: Active | null = null;
let gen = 0;
/** Runs once when the peek of {@link peekText} leaves the screen. */
let afterPeek: (() => void) | null = null;

/** The peek left the screen. True when Settings sent the file: Settings reads its page again and keeps the keys. */
function peekEnded(): boolean {
  const f = afterPeek;
  afterPeek = null;
  peekOverSettings(false);
  f?.();
  return !!f;
}
/** The command of the active preview. */
let open: Peek | null = null;
/** File tools kept running off screen while another row is current. */
const parked = new Map<string, Peek>();
/** Commands that ended before their start call returned. */
const early = new Map<string, number | null>();
/** Commands that took the terminal before their start call returned. Tools such as micro do it within milliseconds. */
const earlyInteractive = new Set<string>();
/** Apps let go from the peek. Their session goes when they exit. */
const released = new Set<string>();
/** Where this page keeps its commands for the next page after a reload. */
const STORE = "skiff.peekSessions";
/** The last page's commands, by session. Each is a `run` request. */
let storeKey = "";
const reloaded = new Map<string, string>();
/** Terminal tools of the last page that still run, by request. Their row shows them again. */
const orphans = new Map<string, string>();
/**
 * The last command let go as an app, still hidden and subscribed, with the
 * row it opened on. A terminal tool can be quiet for a while before it takes
 * the terminal: it shows then, if nothing opened on that row since.
 */
let held: { p: Peek; key: string } | null = null;
/** One number per subscription, as panes count theirs. */
let stream = 0;

function readStore() {
  const host = pageRoute()?.host;
  const key = host ? `${STORE}.${host}` : STORE;
  if (storeKey === key) return;
  storeKey = key;
  reloaded.clear();
  try {
    const raw = sessionStorage.getItem(key) ?? sessionStorage.getItem(STORE);
    if (!raw) return;
    for (const [id, request] of Object.entries(JSON.parse(raw) as Record<string, string>)) reloaded.set(id, request);
    if (key !== STORE && sessionStorage.getItem(key) === null) {
      sessionStorage.setItem(key, raw);
      sessionStorage.removeItem(STORE);
    }
  } catch { /* No saved tools. */ }
}

/** Keeps what the next page needs if this one reloads. */
function saveStore() {
  const kept: Record<string, string> = {};
  for (const [request, session] of orphans) kept[session] = request;
  for (const p of [open, ...parked.values()]) if (p?.session) kept[p.session] = p.request;
  try {
    readStore();
    sessionStorage.setItem(storeKey, JSON.stringify(kept));
  } catch (e) {
    console.error(e);
  }
}

let owner: Promise<string> | null = null;
/** This app run's id. A page reload keeps it. */
export function peekOwner(): Promise<string> {
  return (owner ??= invoke<string>("peek_owner"));
}

/** The current row's key; "" with no row. */
function currentKey(): string {
  const row = currentRow();
  return row ? itemKey(row) : "";
}

const live = (g: number) => !!active && active.gen === g && !active.closed;

/** A preview covers the panes. No pane takes the keys, and none counts as seen. */
export function previewOnScreen(): boolean {
  return !!active && !active.closed;
}

/** Which preview is on screen, 0 for none. A new preview or Open changes it. */
export function previewToken(): number {
  return active && !active.closed ? active.gen : 0;
}

/**
 * A peek session that is not the open peek's: left behind, an app let go, the
 * last page's, or another app run's. A session list names the owner only while
 * it lives, so no name means that any app may clean up.
 */
export function strayPeek(s: SessionInfo, me: string) {
  if (s.id === open?.session || s.id === held?.p.session || [...parked.values()].some((p) => p.session === s.id)) return;
  if (s.peek_owner && s.peek_owner !== me) return;
  // A start is in flight: this can be its command, ahead of the reply.
  if (open && !open.session) return;
  readStore();
  const request = reloaded.get(s.id);
  if (request) {
    if (s.peek_owner === me && s.interactive && s.state !== "done") return void orphans.set(request, s.id);
    reloaded.delete(s.id);
    orphans.delete(request);
  }
  // An app still running keeps its window. Its session goes when it exits.
  // A terminal tool out of the peek has no screen left: it ends.
  if (s.state === "done" || s.interactive) hostInvoke("session_lifecycle", "kill_session", { session: s.id }).catch(console.error);
  else released.add(s.id);
}

/**
 * A tool that Settings sent shows over it. It takes Close pane, which closes
 * it as in any peek. The leave keys have nowhere to go but Settings, and a
 * tool left there would end with its edits, so they do nothing. Settings and
 * the tree behind take no keys.
 */
export function peekOverSettingsShown(): boolean {
  return !!afterPeek && !!open?.shown && live(open.gen);
}

/** Navigation can leave a tool. Other app keys stay out of its terminal. */
export function peekBlocksAction(action: Action | number | null): boolean {
  if (!open?.shown || open.exited || !live(open.gen)) return false;
  return typeof action !== "number" && action !== "close-pane" && action !== "session-next" && action !== "session-prev"
    && action !== "list-project" && action !== "list-back" && action !== "list-main"
    && action !== "region-next" && action !== "region-prev";
}

// ── The controller ──────────────────────────────────────────────────────────

/**
 * The current row became `key`. Its preview shows; any other ends. The same
 * row again keeps what shows, even an Open over it, and only moves the keys.
 * `fresh` (Show diff, Review all changes) shows the row's own preview again.
 * A closed preview starts again.
 */
export function startPreview(key: string | null, keys: boolean, fresh = false) {
  if (key && active?.key === key && !active.closed && !fresh) {
    if (keys) giveKeys();
    else active.keys = false;
    return;
  }
  endPreview();
  const t = rowActs(key)?.preview;
  if (!key || !t) return;
  active = { key, gen: ++gen, keys, closed: false };
  begin(active.gen, t, fresh);
  if (keys) giveKeys();
}

/** After a render: a preview whose row is no longer current ends. Nothing starts here. */
export function syncPreview() {
  if (!active) return;
  if (currentKey() !== active.key) endPreview();
}

function begin(mine: number, preview: Preview, fresh = false) {
  if (preview.kind === "folder") {
    if (preview.local === false) showCard(mine, "folder", preview.path);
    else showCard(mine, "folder", preview.path, t("menu.showInFileManager"), () => openPath(preview.path));
  } else if (preview.kind === "host-diff" && preview.wait && !fresh) {
    const key = active!.key;
    showCard(mine, "diff", `${preview.wt}/${preview.file ?? allChanges(preview.base)}`, t("menu.reviewChanges"), () => startPreview(key, true, true));
  } else if (preview.kind === "host-diff") {
    showDiff(gate(mine), closePreview, preview);
  } else if (preview.kind === "host-file") {
    showFile(gate(mine), closePreview, preview, openHostCopy);
  } else if (preview.kind === "diff" && preview.wait && !fresh) {
    // Landing on the row shows the card. Enter, or Review all changes, runs the diff.
    const key = active!.key;
    showCard(mine, "diff", `${preview.wt}/${preview.file ?? allChanges(preview.base)}`, t("menu.reviewChanges"), () => startPreview(key, true, true));
  } else if (preview.kind === "diff") {
    showCard(mine, "diff", `${preview.wt}/${preview.file ?? allChanges(preview.base)}`);
    void invoke<Opened>("open_diff", { path: preview.wt, file: preview.file ?? null })
      .then((o) => { if (live(mine)) handle(o, "diff", preview.file ?? allChanges(preview.base), preview.branch); })
      .catch(failed(mine));
  } else {
    const { path } = preview;
    const { name, dir } = splitPath(path);
    // Cover the panes before the setting is known, without an action yet.
    showCard(mine, "file", path);
    void invoke<FilePreview>("preview_file", { path }).then((p) => {
      if (!live(mine)) return;
      if (p.peek && p.script) return void run("file", name, dir, shellLaunch(p.script, p.cwd, "file"));
      // Selection starts terminal tools only. An app waits for an explicit open.
      showCard(mine, "file", path, t("peek.openIn", { app: p.app }), () => openPath(path));
    }).catch(failed(mine));
  }
}

/** The preview leaves the screen: a file tool parks, other commands end, apps run on. */
function endPreview() {
  if (!active) return;
  active = null;
  clearCard();
  const p = open;
  open = null;
  if (p) retire(p);
  repaintPanes();
  peekEnded();
}

/** Ctrl+Shift+Up/Down, Tab or F6 into the preview: the tool, the diff, or the card's button. */
export function giveKeys(): boolean {
  if (!active || active.closed) return false;
  active.keys = true;
  if (open?.shown) open.term.focus();
  else if (slot.el) (slot.el.querySelector<HTMLElement>(".diff-view-body") ?? cardAction() ?? slot.el).focus();
  // A command still starting takes the keys when it shows.
  return !!(open || slot.el);
}

// The keys left the preview (F6, a click, a menu or dialog): a late show does not take them back.
document.addEventListener("focusin", (e) => {
  if (!active?.keys) return;
  const t = e.target as Node;
  if (!slot.el?.contains(t) && !open?.el.contains(t)) active.keys = false;
});

/** Enter on the row or the card: the card's action runs; a tool or diff takes the keys. */
export function enterPreview() {
  if (!active || active.closed) return;
  const b = !open?.shown ? cardAction() : null;
  if (b) b.click();
  else giveKeys();
}

/**
 * Takes the keys for a new preview of the current row under its own
 * generation. An Open from a row with no preview, or a closed one, still
 * shows its tool there.
 */
function claim(): Active {
  if (!active || active.closed) {
    endPreview();
    active = { key: currentKey(), gen: 0, keys: true, closed: false };
  }
  active.gen = ++gen;
  active.keys = true;
  return active;
}

/**
 * An Edit in Settings with Open with › Text files in the peek: runs `script`
 * over Settings, which stays open under it. `ended` runs once when the peek
 * leaves the screen. An app opens its own window, and the peek never shows.
 */
export function peekText(script: string, cwd: string, path: string, ended: () => void) {
  const a = claim();
  if (open) open.gen = a.gen;
  afterPeek = ended;
  peekOverSettings(true);
  const { name, dir } = splitPath(path);
  handle({ kind: "run", script, cwd }, "file", name, dir);
}

/** Shift+Enter, double-click, the card's button, a menu's Open: opens the path over the current row. */
export function openPath(path: string) {
  openHere(() => invoke<Opened>("open_file", { path }).then((opened) => ({ path, opened })));
}

/** Opens a file of this computer as Settings › Open with says. `ask` starts the opener and names the file. */
function openHere(ask: () => Promise<{ path: string; opened: Opened }>) {
  // Its own generation: a reply still due for the row's preview, or an older Open, shows nothing.
  const a = claim();
  a.result = undefined;
  const mine = a.gen;
  // The command on screen, or still starting, belongs to the Open now: it may be the same tool.
  if (open) open.gen = mine;
  void ask()
    .then(({ path, opened: o }) => {
      if (!live(mine)) return;
      const { name, dir } = splitPath(path);
      handle(o, "file", name, dir);
      if (o.kind !== "run") settle(mine);
    })
    .catch((e) => {
      if (!live(mine)) return console.error(e);
      settle(mine);
      showError(e);
    });
}

/** An Open that shows nothing here (an app, an error) leaves no empty preview behind: only a card with an action stays. */
function settle(mine: number) {
  if (!live(mine) || open || cardAction()) return;
  active!.closed = true;
  clearCard();
  repaintPanes();
}

/** A failed request for a preview the user left says nothing. */
const failed = (mine: number) => (e: unknown) => (live(mine) ? showError(e) : console.error(e));

/**
 * Closes the peek and ends its tool. A card under it stays; without one, the
 * preview closes. `hold`: the command runs on hidden, as an app may.
 */
function closePeek(hold = false) {
  const p = open;
  if (!p) return;
  const hadKeys = keysIn(p.el) || !!slot.el?.contains(document.activeElement);
  open = null;
  if (hold) {
    if (held) drop(held.p, false);
    held = { p, key: active?.key ?? "" };
  } else drop(p, p.shown);
  // A diff leaves its card when it closes, so its row still owns the main area. Enter shows it again.
  const preview = active && !active.closed ? rowActs(active.key)?.preview : undefined;
  if (active && preview?.kind === "diff" && !cardAction()) {
    const key = active.key;
    showCard(active.gen, "diff", `${preview.wt}/${preview.file ?? allChanges(preview.base)}`, preview.file ? t("menu.showDiff") : t("menu.reviewChanges"), () => startPreview(key, true, true));
  }
  // A card with an action stays: the app opened from it runs on.
  if (slot.el && cardAction()) {
    coverPanes(true);
    slot.el.hidden = false;
    if (hadKeys || active?.keys) giveKeys();
    return peekEnded();
  }
  if (active) active.closed = true;
  clearCard();
  repaintPanes();
  returnPeekKeys(hadKeys);
}

/**
 * The Esc button, and Esc on a card or on a command that did not take the
 * terminal: the preview closes, its command ends, the row stays current.
 * Enter or a click on the row shows it again.
 */
export function closePreview() {
  if (!active || active.closed) return;
  const hadKeys = !!slot.el?.contains(document.activeElement) || (!!open && keysIn(open.el));
  active.closed = true;
  clearCard();
  const p = open;
  open = null;
  if (p) drop(p, p.shown);
  repaintPanes();
  render();
  returnPeekKeys(hadKeys);
}

/** End the peek and return the keys to the row or the focused pane. */
function returnPeekKeys(hadKeys: boolean) {
  if (peekEnded() || !hadKeys) return;
  const row = currentRow();
  if (row) row.focus();
  else if (S.focused) panes.get(S.focused)?.term.focus();
}

const keysIn = (el: HTMLElement) => el.contains(document.activeElement) || document.activeElement === document.body;

function repaintPanes() {
  coverPanes(false);
  // Refit and repaint the live panes after the overlay leaves the screen.
  fitShown();
  for (const pane of panes.values()) {
    if (!pane.parked && pane.el.isConnected) pane.term.refresh(0, pane.term.rows - 1);
  }
}

function showCard(mine: number, kind: string, path: string, label?: string, act?: () => void) {
  if (!live(mine)) return;
  mount(buildCard(kind, path, closePreview, label, act));
}

/** Puts `el` up as the card. Under a shown command it is hidden. */
function mount(el: HTMLElement) {
  coverPanes(true);
  const hadKeys = mountCard(el, { close: closePreview, fold: () => { if (active) rowActs(active.key)?.fold?.(); } });
  if (open?.shown) el.hidden = true;
  else if (hadKeys || active?.keys) giveKeys();
}

/** What a Host view asks the controller about preview `mine`. */
const gate = (mine: number): Gate => ({ live: () => live(mine), keys: () => !!active?.keys, epoch: dataEpoch, mount });

/**
 * Opens a local copy of a Host's file as Settings › Open with says: a
 * configured command (a peek tool runs here, over the row), else the
 * default app. Only the copy's path reaches an opener, never the Host's.
 */
export function openHostCopy(wt: string, file: string, hostId?: string) {
  const a = claim();
  a.result = undefined;
  const mine = a.gen;
  if (open) open.gen = mine;
  const { name } = splitPath(file);
  hostInvoke<Opened>("files", "open_file_copy", { worktree: wt, file }, hostId)
    .then((o) => {
      if (!live(mine)) return;
      handle(o, "file", name, wt);
    })
    .catch((e) => (live(mine) ? showError(e) : console.error(e)));
}

/**
 * A ledger row's result, for every place that opens one: Tasks, a schedule's
 * run, the Recorder. On this computer the file opens as Settings › Open with
 * says; the app finds and checks its path from the row. A remote Host sends a
 * result as a preview only, with no name (`ledger@1`), so it shows in the
 * page's own viewer over the current row. `title` names the work there.
 */
export function openLedgerResult(uid: string, title: string, hostId?: string) {
  if (!isRemote()) return openHere(() => invoke<{ path: string; opened: Opened }>("open_ledger_result", { uid }, hostId));
  const a = claim();
  a.result = { uid, title, hostId };
  // A tool on screen gives way to the result.
  const p = open;
  open = null;
  if (p) retire(p);
  showLedgerResult(a.gen, a.result);
}

/** Skipper's watcher log in the page's own viewer. The selected Host reads
 * its own bounded log; no remote path is handed to an opener on this Mac. */
export function openSkipperWatchLog() {
  const a = claim();
  a.result = undefined;
  showRead(gate(a.gen), closePreview, t("peek.watchLog"), () => hostInvoke<HostFile>("skipper_watch_log", "skipper_watch_log"), null);
}

function showLedgerResult(mine: number, r: { uid: string; title: string; hostId?: string }) {
  const { uid } = r;
  showRead(gate(mine), closePreview, t("peek.result", { title: r.title }), () => hostInvoke<HostFile>("ledger", "ledger_result", { uid }, r.hostId), null);
}

/** The data plane is back: a Host diff, file or ledger result on screen is read again from it. */
export function refreshHostDiff() {
  if (!active || active.closed || !slot.el?.classList.contains("diff-view")) return;
  // A result keeps its own uid and title: the row's preview does not replace it.
  if (active.result) return showLedgerResult(active.gen, active.result);
  const p = rowActs(active.key)?.preview;
  if (p?.kind === "host-diff") showDiff(gate(active.gen), closePreview, p);
  if (p?.kind === "host-file") showFile(gate(active.gen), closePreview, p, openHostCopy);
}

// ── Commands ────────────────────────────────────────────────────────────────

/** Takes the peek down. Its command ends, unless it is an app that runs on. */
function drop(p: Peek, end: boolean) {
  if (open === p) open = null;
  if (held?.p === p) held = null;
  if (parked.get(p.request) === p) parked.delete(p.request);
  clearTimeout(p.timer);
  p.resize.disconnect();
  p.term.dispose();
  p.el.remove();
  if (!p.session) return;
  saveStore();
  if (end || p.exited || p.render) hostInvoke("session_lifecycle", "kill_session", { session: p.session }).catch(console.error);
  else released.add(p.session);
}

/** A command whose preview is gone: an editor parks, a shown command ends, one still starting runs on as an app. */
function retire(p: Peek) {
  if (p.kind === "file" && p.interactive && !p.exited && !p.render) {
    p.el.hidden = true;
    parked.set(p.request, p);
  } else drop(p, p.shown);
}

function frame(mine: number, kind: string, title: string, where: string, program: string, script: string | null, request: string, render: boolean): Peek {
  const wasShown = open?.shown;
  if (open) retire(open);
  open = null;
  // A replacement command starts hidden. The panes can show until it takes the terminal.
  if (wasShown && (!slot.el || slot.el.hidden)) repaintPanes();
  const p = newPeek({
    gen: mine, kind, request, title, where, program, script, render, close: closePreview,
    theme: TERM_THEME, font: FONT, fontSize: S.fontSize, prepare: handleOsc52, onResize: resized,
  });
  const term = p.term;
  // The runner's last output: what came before it is all there is.
  if (render) term.parser.registerOscHandler(RENDER_DONE_OSC, () => (p.done = true));
  term.attachCustomKeyEventHandler((e) => {
    if (e.type !== "keydown") return true;
    // After the command ends, any key closes the peek.
    if (p.exited) {
      if (["Shift", "Control", "Alt", "Meta"].includes(e.key)) return false;
      e.preventDefault();
      if (open === p) closePeek();
      return false;
    }
    // Esc closes a diff or printed output. A tool that took the terminal keeps Esc: micro and vim need it.
    if (e.key === "Escape" && !p.interactive && !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) {
      e.preventDefault();
      if (open === p) closePreview();
      return false;
    }
    // Navigation runs in the window handler. Copy and paste work in the tool.
    const key = appKey(e);
    if (key === "copy" || key === "paste") {
      e.preventDefault();
      if (key === "copy") {
        const text = term.getSelection();
        const traced = traceCopy(p.session ?? null, term, text, "peek");
        void copyText(text, traced?.tr).then(() => traced?.end(), (e) => (traced?.end(e), showError(e)));
      } else {
        const traced = tracePaste(p.session ?? null, "peek");
        void pasteText(traced?.tr).then((text) => (traced?.end(text), text && pasteInto(term, text)), (e) => (traced?.end("", e), showError(e)));
      }
      return false;
    }
    return key === null;
  });
  term.onData((data) => {
    if (p.session && !p.exited) hostInvoke("session_terminal", "pty_write", { session: p.session, data, origin: "terminal" }).catch(console.error);
  });
  open = p;
  p.fit.fit();
  return p;
}

/** Puts the command on screen, if its preview is still the current one. */
function show(p: Peek) {
  if (open !== p || !live(p.gen)) return;
  if (p.shown && !p.el.hidden) return;
  coverPanes(true);
  // A parked tool shows again over Settings, or over the panes.
  const root = peekRoot();
  if (p.el.parentElement !== root) root.appendChild(p.el);
  p.el.hidden = false;
  p.shown = true;
  clearTimeout(p.timer);
  p.el.classList.remove("pending");
  if (!p.exited) p.el.classList.add("busy");
  // A placeholder card goes. A card with an action waits under the command.
  if (slot.el && cardAction()) slot.el.hidden = true;
  else clearCard();
  resized(p);
  if (active?.keys) p.term.focus();
}

function resized(p: Peek) {
  if (open !== p) return;
  p.fit.fit();
  if (p.session && !p.exited) hostInvoke("session_terminal", "pty_resize", { session: p.session, cols: p.term.cols, rows: p.term.rows }).catch(console.error);
}

/** What a peek command runs. */
interface Launch {
  command: string;
  args: string[];
  cwd: string;
  /** The program, for prompts and messages. */
  program: string;
  /** Skiff's diff runner: it shows at once and ends with its preview. */
  render: boolean;
}

/** A shell script, as the peek ran every command before the diff runner. */
const shellLaunch = (script: string, cwd: string, kind: string): Launch =>
  ({ command: "/bin/sh", args: ["-c", script], cwd, program: script.trim().split(/\s+/)[0] ?? kind, render: false });

/**
 * Starts a command for the active preview. A shell command starts hidden,
 * and what it does decides whether the peek shows. The diff runner shows at
 * once; the keys stay where they are until the user enters the preview.
 */
async function run(kind: string, title: string, where: string, launch: Launch) {
  if (!active || active.closed) return;
  const mine = active.gen;
  const request = JSON.stringify([kind, title, where, launch.command, launch.args, launch.cwd]);
  if (open?.request === request && !open.exited) return show(open);
  const saved = parked.get(request);
  if (saved) {
    if (open) retire(open);
    parked.delete(request);
    saved.gen = mine;
    open = saved;
    return show(saved);
  }
  const { program } = launch;
  const p = frame(mine, kind, title, where, program, launch.render ? null : launch.args[1], request, launch.render);
  if (launch.render) show(p);
  const back = orphans.get(request);
  if (back) {
    orphans.delete(request);
    reloaded.delete(back);
    p.session = back;
    saveStore();
    tookTerminal(p);
    await follow(p, back);
    return show(p);
  }
  let info: SessionInfo;
  try {
    const peek_owner = await peekOwner();
    info = await hostInvoke<SessionInfo>("session_lifecycle", "create_session", {
      spec: { label: program, role: "task", cwd: launch.cwd, command: launch.command, args: launch.args, peek: true, peek_owner, cols: p.term.cols, rows: p.term.rows },
    });
  } catch (e) {
    if (open !== p) return console.error(e);
    closePeek();
    return showError(e);
  }
  // The row changed meanwhile, or a newer command came: this one runs on its own.
  // The runner has no window: nothing shows it, so it ends.
  if (open !== p) {
    earlyInteractive.delete(info.id);
    early.delete(info.id);
    if (info.interactive || launch.render) hostInvoke("session_lifecycle", "kill_session", { session: info.id }).catch(console.error);
    else released.add(info.id);
    return;
  }
  // A skiffd from before the peek ran it as a plain session, with a shell after it.
  if (!info.peek) {
    hostInvoke("session_lifecycle", "kill_session", { session: info.id }).catch(console.error);
    closePeek();
    return showError(t("peek.oldDaemon"));
  }
  p.session = info.id;
  saveStore();
  // Still hidden and still running: an app with its own window. Let it go, but keep watching.
  if (!launch.render) p.timer = window.setTimeout(() => {
    if (open === p && !p.shown && !p.exited) closePeek(true);
  }, APP_AFTER_MS);
  await follow(p, info.id);
  if (info.interactive || earlyInteractive.delete(info.id)) peekUpdated({ ...info, interactive: true });
  if (early.has(info.id)) {
    const code = early.get(info.id) ?? null;
    early.delete(info.id);
    peekExited(info.id, code);
  }
}

/** Puts the session's output in the command's terminal. */
async function follow(p: Peek, session: string) {
  const n = ++stream;
  const route = pageRoute();
  const channel = new Channel<unknown>();
  channel.onmessage = (m) => {
    if (!accepts(route)) return;
    if (open !== p && held?.p !== p && parked.get(p.request) !== p) return;
    if (traceEcho(session, m)) return;
    const bytes = toBytes(m);
    if (bytes.length) {
      p.got = true;
      p.lastOutput = Date.now();
    }
    p.writing++;
    p.term.write(bytes, () => {
      p.writing--;
      if (accepts(route)) void invoke("ack_output", { session, stream: n, bytes: bytes.length }).catch(console.error);
    });
  };
  await hostInvoke("session_terminal", "subscribe_output", { session, stream: n, onOutput: channel }).catch(showError);
}

/**
 * After a daemon reload: each running command follows its session again on
 * the new connection, as a shown pane does. The snapshot redraws the
 * terminal; the tool and its unsaved text stay.
 */
export function reattachPeeks() {
  const live = new Set([open, held?.p, ...parked.values()]);
  for (const p of live) if (p?.session && !p.exited) follow(p, p.session).catch(console.error);
}

/** skiffd changed a peek session: the command took the terminal. */
export function peekUpdated(info: SessionInfo) {
  if (!info.interactive) return;
  if (held?.p.session === info.id) return reclaim(held);
  // A command let go as an app turned out to be a terminal tool: nothing shows it, so it ends.
  if (released.delete(info.id)) return void hostInvoke("session_lifecycle", "kill_session", { session: info.id }).catch(console.error);
  const p = open;
  if (!p) return;
  // A start is in flight: the update may be its command's, ahead of the reply.
  if (!p.session) return void earlyInteractive.add(info.id);
  if (p.session !== info.id || p.interactive) return;
  tookTerminal(p);
  show(p);
}

/**
 * A held command took the terminal late: a slow terminal tool, not an app.
 * It shows when its row is still current and nothing opened since. Else
 * nothing can show it, and it ends.
 */
function reclaim({ p, key }: { p: Peek; key: string }): boolean {
  held = null;
  if (open || p.gen !== gen || currentKey() !== key) {
    drop(p, true);
    return false;
  }
  if (!active || active.closed) active = { key, gen: p.gen, keys: true, closed: false };
  open = p;
  if (!p.exited) tookTerminal(p);
  show(p);
  return true;
}

/**
 * Resolves once the command's output is in its terminal: the runner's done
 * mark is parsed, or no output came for {@link DRAIN_QUIET_MS} and every
 * write is parsed. Output and the exit come on separate channels.
 */
function drained(p: Peek): Promise<void> {
  const began = Date.now();
  return new Promise((resolve) => {
    const check = () => {
      const now = Date.now();
      const quiet = now - Math.max(p.lastOutput, began) >= DRAIN_QUIET_MS && p.writing === 0;
      if ((p.render ? p.done && p.writing === 0 : quiet) || now - began >= DRAIN_MAX_MS) return resolve();
      window.setTimeout(check, 25);
    };
    check();
  });
}

/**
 * What the end of `p` means, once its output is in its terminal. An app with
 * a window of its own that ended well stays out of the peek: what it printed
 * is a log. The app knows which programs those are (`opens_window`).
 */
async function endOf(p: Peek, code: number | null): Promise<ReturnType<typeof exitAction>> {
  await drained(p);
  const action = exitAction(p, code);
  if (action !== "show" || code !== 0 || p.shown || p.interactive || !p.script) return action;
  const app = await invoke<boolean>("opens_window", { script: p.script }).catch((e) => (console.error(e), false));
  return app ? "close" : "show";
}

/** skiffd says a peek command ended. True when the session was a peek's. */
export function peekExited(id: string, code: number | null): boolean {
  // A tool of the last page ended before its row showed it again.
  readStore();
  const request = reloaded.get(id);
  if (request && orphans.get(request) === id) {
    orphans.delete(request);
    reloaded.delete(id);
    saveStore();
    hostInvoke("session_lifecycle", "kill_session", { session: id }).catch(console.error);
    return true;
  }
  if (released.delete(id)) {
    hostInvoke("session_lifecycle", "kill_session", { session: id }).catch(console.error);
    return true;
  }
  // A held command ended. Output, or an error, shows on its row if that row
  // is still current and nothing opened since: a quiet command that printed
  // late. An app ends unseen.
  if (held?.p.session === id) {
    const h = held;
    h.p.exited = true;
    h.p.el.classList.remove("busy");
    void endOf(h.p, code).then((action) => {
      if (held !== h) return;
      if (action === "close" || typeof action === "object" || !reclaim(h)) return void (held === h && drop(h.p, true));
      if (h.p.shown) h.p.term.write(`\r\n\x1b[2m${exitLine(h.p, code)}\x1b[0m`);
    });
    return true;
  }
  const saved = [...parked.values()].find((p) => p.session === id);
  if (saved) {
    saved.exited = true;
    drop(saved, true);
    return true;
  }
  const p = open;
  if (!p) return false;
  // A start is in flight: the exit may be its command's, ahead of the reply.
  if (!p.session && !sessions.has(id)) {
    early.set(id, code);
    return true;
  }
  if (p.session !== id) return false;
  p.exited = true;
  p.el.classList.remove("busy");
  // The last output can still be on its way: it comes on another channel.
  void endOf(p, code).then((action) => {
    if (open !== p) return;
    if (action === "close") return closePeek();
    if (action !== "show") {
      closePeek();
      return showError(t("peek.notFound", { name: action.missing }), { label: t("peek.findTool"), run: () => openUrl(TOOLS_URL) });
    }
    show(p);
    if (p.shown) p.term.write(`\r\n\x1b[2m${exitLine(p, code)}\x1b[0m`);
  });
  return true;
}

/** Only a code from the program blames the program. */
function exitLine(p: Peek, code: number | null): string {
  if (code === null) return t("peek.ended");
  // The runner names the stage that failed. Git's own text is above.
  if (p.render) {
    if (code === RENDER_EXIT.producer) return t("peek.gitFailed");
    if (code === RENDER_EXIT.cwd) return t("peek.folderGone");
    if (code === RENDER_EXIT.signal) return t("peek.signaled", { program: p.program });
    if (code === RENDER_EXIT.cannotRun) return t("peek.cannotRun", { program: p.program });
    if (code === RENDER_EXIT.interrupted) return t("peek.ended");
  }
  return code ? t("peek.exited", { program: p.program, code }) : t("peek.pressKey");
}

function handle(o: Opened, kind: string, title: string, where: string) {
  if (o.kind === "run") {
    void run(kind, title, where, shellLaunch(o.script, o.cwd, kind));
    return;
  }
  if (o.kind === "render") {
    void run(kind, title, where, { command: o.program, args: o.args, cwd: o.cwd, program: o.label || kind, render: true });
    return;
  }
  if (o.kind === "no_app") {
    showError(t("peek.noApp", { title }), { label: t("peek.findTool"), run: () => openUrl(TOOLS_URL) });
  }
}
