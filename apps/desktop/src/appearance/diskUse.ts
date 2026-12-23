import { accepts, pageRoute } from "../platform/invoke";
import { Channel, invoke } from "../platform/invoke";
import { h } from "../ui/dom";
import { picker, smallButton } from "../ui/controls";
import { isRemote } from "../app/hosts";
import { actionDialog } from "../ui/dialogParts";
import { rune } from "../ui/runes";
import { size } from "./skiffFolderDialog";
import { canFlush, expected, find, groups, idleReason, plan, rowState, visibleRows, type DiskNode, type Expected } from "./diskTree";
import { locale, type PluralKey, sentences, t, tn,  } from "../i18n";
import { dirname } from "../workspace/paths";

/** `disk_usage`: the Skiff agent's folder as a tree, each file with the rule's verdict. */
export interface DiskUsage {
  /** The folder with `~` for home. */
  shown: string;
  tree: DiskNode;
  /** When it was counted, in Unix seconds. */
  now: number;
  /** The daemon answered: the panes were checked. */
  daemon: boolean;
  ledger_error: string | null;
  unreadable: number;
  /** Auto flush's age in days. 0: off. */
  cache_days: number;
  /** The ledger: this computer's only. `null`: no ledger file. */
  ledger?: { bytes: number; open: number; closed: number; days: number; error?: string } | null;
  /** The selected Host's session log and event log. A Host without `disk_use@1` has neither. */
  stores?: { session_log?: Store; event_log?: Store };
  /** The tree's paths of Skipper folders whose project or fleet is gone. */
  gone?: string[];
}

/** A store that skiffd writes: size with its side files, rows or events (`null`: unread), its reserve, its age limit (0: all stay). */
interface Store {
  bytes: number;
  count?: number | null;
  reserve: number;
  days: number;
}

/** The ledger's Prune, open under its row: the age, and the rows it takes (`null` while it counts). */
interface Confirm {
  days: number;
  rows: number | null;
}

/** What the page sets: each age, in days. 0: keep all. */
export interface DiskActs {
  setCacheDays: (days: number) => void;
  setLedgerDays: (days: number) => void;
  setLogDays: (days: number) => void;
}

/** `disk_usage`'s running totals, sent while it counts. */
interface Counting {
  /** The folder with `~` for home. */
  shown: string;
  files: number;
  bytes: number;
  /** Git checkouts found, and checked. */
  repos: number;
  checked: number;
  /** The walk is done: only git checks remain. */
  walked: boolean;
}

/** `flush_disk`'s answer. */
interface Flushed {
  files: number;
  bytes: number;
  kept: number;
  rows: number;
  errors: string[];
}

/** `disk_open`'s answer: what `open_file` says. */
type Opened = { kind: "run"; script: string; cwd: string } | { kind: "default" } | { kind: "no_app"; message: string };

/**
 * How the rows open and show what they name. `local`: false while a remote
 * Host is shown, where this computer's openers are refused. `peek` runs an
 * Open with command in the peek: Settings closes for it.
 */
interface DiskOpen {
  local: boolean;
  peek: (script: string, cwd: string, name: string) => void;
}

/** The page's state. It survives every redraw of Settings. */
interface DiskState {
  usage: DiskUsage | null;
  counting: boolean;
  /** The running totals of the count that runs. `null` until the first comes. */
  progress: Counting | null;
  /** Writes new totals into the drawn page, without a redraw. */
  paint: (() => void) | null;
  /** The count that runs: a second ask waits for it. */
  pending: Promise<void> | null;
  /** "Removing N files (X)…" while a flush runs. */
  flushing: string | null;
  /** "Removed N files, X." after a flush. */
  removed: string | null;
  error: string | null;
  /** The open folders, by path. The agent folder and its top level open first. */
  open: Set<string> | null;
  /** The current row's path. */
  cur: string;
  /** Room under the tree, in pixels: a fold near the end leaves the row it folds where it was. */
  slack: number;
  /** The ledger's Prune confirm, when it is open. */
  confirm: Confirm | null;
}

export const diskState = (): DiskState => ({ usage: null, counting: false, progress: null, paint: null, pending: null, flushing: null, removed: null, error: null, open: null, cur: "", slack: 0, confirm: null });

/** A count or a flush runs: the page shows the last numbers, and Flush waits. */
const busy = (s: DiskState) => s.counting || s.flushing !== null;

/** A plural line with its count written as the locale writes numbers: "1,204 files". */
const count = (key: PluralKey, n: number) => tn(key, n, { count: n.toLocaleString(locale()) });

/** Only git checks remain. */
const checking = (p: Counting | null) => !!p && p.walked && p.repos > p.checked;

/** What the count does now: "Counting ~/skiff-agent…" or "Checking git worktrees: 12 of 36". */
function phase(p: Counting | null): string {
  if (!p) return t("disk.countingStart");
  if (checking(p)) return t("disk.checking", { done: p.checked.toLocaleString(locale()), all: p.repos.toLocaleString(locale()) });
  return t("disk.counting", { folder: p.shown });
}

/** The head while it counts: "Counting ~/skiff-agent… 48,210 files · 2.1 GB", "Checking git worktrees: 12 of 36 · 120,013 files · 7.3 GB". */
function countingLine(p: Counting | null): string {
  if (!p) return phase(p);
  return `${phase(p)}${checking(p) ? " · " : " "}${count("disk.files", p.files)} · ${size(p.bytes)}`;
}

/**
 * Counts the folder. Until the answer comes, the page says what the count
 * does and the files and bytes it has walked. A count that runs already is
 * not started again. `keepError`: the error line of the flush before it stays.
 */
export function countDisk(s: DiskState, redraw: () => void, keepError = false): Promise<void> {
  if (s.pending) return s.pending;
  s.counting = true;
  s.progress = null;
  redraw();
  // Totals from this count only: a late one after its answer changes nothing.
  let runs = true;
  const route = pageRoute();
  const totals = new Channel<Counting>();
  totals.onmessage = (p) => {
    if (!runs || !accepts(route)) return;
    // The drawn page takes the new totals in place.
    s.progress = p;
    s.paint?.();
  };
  s.pending = (async () => {
    try {
      s.usage = await invoke<DiskUsage>("disk_usage", { onProgress: totals });
      if (!keepError) s.error = null;
    } catch (e) {
      s.error = String(e);
    } finally {
      runs = false;
      s.counting = false;
      s.progress = null;
      s.pending = null;
      // A new count can sort the rows again: the current row stays where it was on screen.
      keepRow(s, s.cur, redraw);
    }
  })();
  return s.pending;
}

/**
 * Runs a flush from the dialog. While it runs, the status line says what it
 * removes and every Flush waits. Then the line says what went, and the page
 * counts again. A failed flush shows its error.
 */
async function runFlush(s: DiskState, items: Expected[], line: string, redraw: () => void) {
  s.flushing = line;
  s.removed = null;
  s.error = null;
  redraw();
  try {
    const out = await invoke<Flushed>("flush_disk", { items });
    s.removed = flushedLine(out);
    s.error = out.errors.length ? out.errors.join("\n") : null;
  } catch (e) {
    s.error = String(e);
  } finally {
    s.flushing = null;
  }
  await countDisk(s, redraw, true);
}

/** The status line after a flush. */
function flushedLine(out: Flushed): string {
  const lines = [t("disk.removed", { files: count("disk.files", out.files), size: size(out.bytes) })];
  if (out.kept) lines.push(t("disk.kept", { items: count("disk.items", out.kept) }));
  if (out.rows) lines.push(count("disk.rowsFlushed", out.rows));
  return sentences(lines);
}

/** One REMOVE or KEEP section of the dialog. */
function section(title: string, nodes: DiskNode[], scope: DiskNode): HTMLElement[] {
  const gs = groups(nodes, scope);
  if (!gs.length) return [];
  const files = gs.reduce((a, g) => a + g.files, 0);
  const bytes = gs.reduce((a, g) => a + g.bytes, 0);
  const band = h("div", "disk-band");
  band.append(h("span", "disk-band-title", title), h("span", "disk-band-count", `${count("disk.files", files)} · ${size(bytes)}`));
  return [
    band,
    ...gs.map((g) => {
      const line = h("div", "disk-line");
      const words = h("span", "disk-line-words");
      const more = g.names.length > 3 ? ` · ${t("disk.more", { count: g.names.length - 3 })}` : "";
      words.append(h("span", "disk-line-why", g.name), h("span", "disk-line-names mono", g.names.slice(0, 3).join(" · ") + more));
      const n = h("span", "disk-line-size");
      n.append(h("span", "", size(g.bytes)), h("span", "disk-line-files", count("disk.files", g.files)));
      line.append(h("i", `disk-mk ${g.kind}`), words, n);
      return line;
    }),
  ];
}

/**
 * Flush on a row: the dialog lists what goes and what stays, by reason.
 * On Remove, `flush_disk` counts again and removes only what is still stale
 * and unchanged. Esc or Cancel gives the keys back to the row.
 */
function askFlush(s: DiskState, n: DiskNode, redraw: () => void) {
  const { go, keep } = plan(n);
  const files = go.reduce((a, x) => a + x.files, 0);
  const bytes = go.reduce((a, x) => a + x.bytes, 0);
  const items: Expected[] = go.map(expected);
  const scope = h("div", "disk-scope mono", t("disk.in", { folder: `${s.usage?.shown ?? "~/skiff-agent"}/${n.path ? n.path + "/" : ""}` }));
  const list = h("div", "disk-list");
  list.append(...section(t("disk.sectionRemove"), go, n), ...section(t("disk.sectionKeep"), keep, n));
  const back = () => document.querySelector<HTMLElement>(`.set-disk-row[data-path="${CSS.escape(n.path)}"]`)?.focus();
  actionDialog({
    title: t("disk.removeTitle", { files: count("disk.files", files), size: size(bytes) }),
    content: [scope, list],
    action: t("disk.remove"),
    tone: "danger",
    // The dialog closes at once: the page shows the flush as it runs.
    submit: () => void runFlush(s, items, t("disk.removing", { files: count("disk.files", files), size: size(bytes) }), redraw),
    onClose: back,
  });
}

/**
 * A file row's click: `disk_open` checks that the file is in the agent
 * folder, then opens it as Settings › Open with says. It changes nothing.
 */
async function openFile(s: DiskState, n: DiskNode, redraw: () => void, o: DiskOpen) {
  try {
    const out = await invoke<Opened>("disk_open", { path: n.path });
    if (out.kind === "run") return o.peek(out.script, out.cwd, n.name);
    if (out.kind === "default") return;
    s.error = out.message;
  } catch (e) {
    s.error = String(e);
  }
  redraw();
}

/** A folder row's Show in file manager: `disk_reveal` checks that the folder is in the agent folder. */
function revealFolder(s: DiskState, n: DiskNode, redraw: () => void) {
  invoke("disk_reveal", { path: n.path }).catch((e) => {
    s.error = String(e);
    redraw();
  });
}

const rowAt = (path: string) => document.querySelector<HTMLElement>(`.set-disk-row[data-path="${CSS.escape(path)}"]`);

/**
 * Draws again and keeps the row at `path` where it was on screen: an open
 * pushes only the rows below it down, a fold pulls them up. Near the end of
 * the tree, `slack` adds the room the scroll needs for that.
 */
function keepRow(s: DiskState, path: string, redraw: () => void) {
  const before = rowAt(path)?.getBoundingClientRect().top;
  redraw();
  const main = document.querySelector<HTMLElement>(".set-main");
  const r = rowAt(path);
  if (before === undefined || !main || !r) return;
  const want = main.scrollTop + r.getBoundingClientRect().top - before;
  s.slack = Math.max(0, s.slack + want - (main.scrollHeight - main.clientHeight));
  const pad = main.querySelector<HTMLElement>(".disk-slack");
  if (pad) pad.style.height = `${s.slack}px`;
  main.scrollTop = want;
}

/** Scrolls the least that shows the row at `path` between the column heads and the foot. */
function reveal(path: string) {
  const main = document.querySelector<HTMLElement>(".set-main");
  const r = rowAt(path)?.getBoundingClientRect();
  if (!main || !r) return;
  const top = main.querySelector(".set-disk .set-cols")?.getBoundingClientRect().bottom ?? main.getBoundingClientRect().top;
  const end = main.querySelector(".set-disk-foot")?.getBoundingClientRect().top ?? main.getBoundingClientRect().bottom;
  if (r.top < top) main.scrollTop -= top - r.top;
  else if (r.bottom > end) main.scrollTop += r.bottom - end;
}

const CHEVRON = '<svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path d="M6 4l4 4-4 4" fill="none" stroke="currentColor" stroke-width="1.5"/></svg>';

/**
 * Settings › Disk use: the Skiff agent's folder as a tree. SIZE, CAN FLUSH,
 * STATE and Flush… on each row; CAN FLUSH shows the size, so the button has
 * none. The rule is in `skiff_client::disk`.
 * A click on a file row opens the file. A folder row has Show in file
 * manager. `setDays` saves `[skiff_agent] cache_days`, `setLogDays`
 * `[sessions] log_days`.
 */
export function diskUseSection(s: DiskState, redraw: () => void, acts: DiskActs, opener: DiskOpen, folder: HTMLElement[] = []): HTMLElement[] {
  const u = s.usage;
  const head = h("div", "set-head");
  const title = h("div", "set-h", t("settings.tab.disk"));
  title.id = "set-h-disk";
  head.append(title);
  // While it counts, the head and the first row show the running totals.
  const live: [HTMLElement, () => string][] = [];
  const shows = (el: HTMLElement, text: () => string) => {
    el.textContent = text();
    live.push([el, text]);
    return el;
  };
  s.paint = s.counting ? () => live.forEach(([el, text]) => (el.textContent = text())) : null;
  if (s.counting) head.append(shows(h("span", "set-band-count"), () => countingLine(s.progress)));
  else if (u) head.append(h("span", "set-band-count", size(storesTotal(u))));

  const table = h("div", "set-disk" + (u && busy(s) ? " busy" : ""));
  table.setAttribute("aria-busy", String(busy(s)));
  table.setAttribute("role", "treegrid");
  table.setAttribute("aria-labelledby", title.id);
  const cols = h("div", "set-row set-cols");
  cols.setAttribute("role", "row");
  cols.append(h("span", "", (t("disk.colName"))), h("span", "c-num", (t("disk.colSize"))), h("span", "c-num", (t("disk.colCanFlush"))), h("span", "", (t("disk.colState"))), h("span"));
  table.append(cols);

  if (!u) {
    const r = h("div", "set-row set-agent set-disk-row");
    r.setAttribute("role", "row");
    const name = h("span", "c-name");
    name.style.paddingLeft = `calc(12 * var(--u))`;
    name.append(h("span", "disk-leaf"), shows(h("span", "disk-name mono dim"), () => (s.progress ? `${s.progress.shown.split("/").pop() || s.progress.shown}/` : "")));
    const state = h("span", "c-state");
    state.append(shows(h("span", "disk-state dim"), () => (s.counting ? phase(s.progress) : "")));
    r.append(name, shows(h("span", "c-num dim"), () => (s.progress ? size(s.progress.bytes) : "")), h("span", "c-num"), state, h("span"));
    table.append(r);
  } else {
    const tree = { ...u.tree, name: `${u.shown.split("/").pop() || u.shown}/` };
    if (!s.open) s.open = new Set(["", ...(tree.children ?? []).filter((c) => c.path === "results" || c.path === "projects").map((c) => c.path)]);
    if (!find(tree, s.cur)) s.cur = "";
    const rows = visibleRows(tree, s.open);
    const toggle = (n: DiskNode) => {
      if (!n.children?.length) return;
      if (s.open!.has(n.path)) s.open!.delete(n.path);
      else s.open!.add(n.path);
      s.cur = n.path;
      keepRow(s, n.path, redraw);
    };
    for (const { node: n, depth } of rows) {
      const cur = n.path === s.cur;
      const r = h("div", "set-row set-agent on set-disk-row" + (cur ? " cur" : "") + (n.path === "" ? " root" : ""));
      r.setAttribute("role", "row");
      r.setAttribute("aria-level", String(depth + 1));
      r.setAttribute("aria-selected", String(cur));
      if (n.children?.length) r.setAttribute("aria-expanded", String(s.open.has(n.path)));
      r.dataset.path = n.path;
      r.tabIndex = cur ? 0 : -1;
      const name = h("span", "c-name");
      name.style.paddingLeft = `calc(${12 + depth * 16} * var(--u))`;
      if (n.children?.length) {
        const chev = h("button", "disk-chev" + (s.open.has(n.path) ? " open" : ""));
        chev.type = "button";
        chev.tabIndex = -1;
        chev.innerHTML = CHEVRON;
        chev.setAttribute("aria-label", t(s.open.has(n.path) ? "disk.fold" : "menu.open"));
        // The keys go to the row, not to the chevron.
        chev.addEventListener("mousedown", (e) => {
          e.preventDefault();
          r.focus({ preventScroll: true });
        });
        chev.addEventListener("click", (e) => {
          e.stopPropagation();
          toggle(n);
        });
        name.append(chev);
      } else name.append(h("span", "disk-leaf"));
      name.append(h("span", "disk-name mono", n.name));
      const st = rowState(n, u.now);
      const state = h("span", "c-state");
      // A Skipper folder whose project or fleet is gone says so in the label's place.
      const gone = u.gone?.includes(n.path) ? t(n.path.startsWith("fleets/") ? "disk.fleetGone" : "disk.projectGone") : "";
      state.append(h("i", `disk-mk ${st.kind}`), h("span", "disk-state", st.text), h("span", "dim", gone || st.label));
      const flush = canFlush(n);
      const acts = h("span", "c-acts");
      if (flush > 0) {
        const b = smallButton(t("disk.flushButton"), () => {}, { danger: true });
        b.dataset.key = `flush:${n.path}`;
        b.disabled = busy(s);
        b.addEventListener("click", (e) => {
          e.stopPropagation();
          s.cur = n.path;
          askFlush(s, n, redraw);
        });
        acts.append(b);
      } else acts.append(h("span", "disk-why", idleReason(n, u.now)));
      if (n.dir && opener.local) {
        const b = smallButton(t("menu.showInFileManager"), () => {}, { icon: rune("indicators-square-arrow-out-up-right"), label: t("menu.showInFileManager") });
        b.dataset.key = `reveal:${n.path}`;
        b.addEventListener("click", (e) => {
          e.stopPropagation();
          const moved = s.cur !== n.path;
          s.cur = n.path;
          revealFolder(s, n, redraw);
          if (moved) keepRow(s, n.path, redraw);
        });
        acts.append(b);
      }
      r.append(name, h("span", "c-num", size(n.bytes)), h("span", "c-num" + (flush ? " disk-can" : " disk-zero"), flush ? size(flush) : "—"), state, acts);
      r.addEventListener("click", () => {
        const moved = s.cur !== n.path;
        s.cur = n.path;
        if (!n.dir && opener.local) void openFile(s, n, redraw, opener);
        if (moved) keepRow(s, n.path, redraw);
      });
      r.addEventListener("dblclick", () => toggle(n));
      table.append(r);
    }
    const slack = h("div", "disk-slack");
    slack.setAttribute("aria-hidden", "true");
    slack.style.height = `${s.slack}px`;
    table.append(slack);
    // Up and Down move the current row. Right opens, Left closes or goes up.
    // Space opens or closes. Enter opens the flush dialog.
    table.addEventListener("keydown", (e: KeyboardEvent) => {
      const i = Math.max(0, rows.findIndex((x) => x.node.path === s.cur));
      const n = rows[i].node;
      const go = (to: string) => {
        e.preventDefault();
        s.cur = to;
        redraw();
        reveal(to);
      };
      if (e.key === "ArrowDown") go(rows[Math.min(rows.length - 1, i + 1)].node.path);
      else if (e.key === "ArrowUp") go(rows[Math.max(0, i - 1)].node.path);
      else if (e.key === "ArrowRight" && n.children?.length && !s.open!.has(n.path)) {
        e.preventDefault();
        toggle(n);
      } else if (e.key === "ArrowLeft") {
        if (s.open!.has(n.path) && n.children?.length) {
          e.preventDefault();
          toggle(n);
        } else if (n.path) go(dirname(n.path));
      } else if (e.key === " " && n.children?.length) {
        e.preventDefault();
        toggle(n);
      } else if (e.key === "Enter" && canFlush(n) > 0 && !busy(s)) {
        e.preventDefault();
        askFlush(s, n, redraw);
      }
    });
  }

  const status = h("div", "set-hint", s.flushing ?? s.removed ?? (u && !s.counting && canFlush(u.tree) === 0 ? t("disk.nothing") : ""));
  status.setAttribute("role", "status");
  if (s.removed) status.dataset.kind = "added";
  const errors = [
    s.error,
    u?.ledger_error ? t("disk.ledgerError", { error: u.ledger_error }) : null,
    u && !u.daemon ? t("disk.noDaemon") : null,
    u?.unreadable ? t("disk.unreadable", { files: count("disk.files", u.unreadable) }) : null,
  ]
    .filter((e): e is string => !!e)
    .map((e) => {
      const el = h("div", "set-error", e);
      el.setAttribute("role", "alert");
      return el;
    });

  // The status and the errors stay at the bottom as the tree scrolls.
  const foot = h("div", "set-disk-foot");
  foot.append(status, ...errors);
  const stores = storesTable(s, u, acts, redraw);
  // A remote Host: its stores only. Its cache is the File cache row.
  if (isRemote()) return [head, stores, foot];
  // The tree keeps its page: a head band names it, and the folder row sits on the tree's grid.
  const band = h("div", "set-band");
  band.append(h("span", "set-band-title", t("disk.workFolders")));
  for (const f of folder) f.classList.add("on-tree");
  return [head, stores, band, ...folder, table, foot];
}


/** The day choices of a Kept picker: Keep all, then the ages. A value set elsewhere shows too. */
const DAYS = [7, 14, 30, 60, 90, 180, 365];

function daysPicker(label: string, value: number, pick: (days: number) => void, choices = DAYS, keepAll = true): HTMLElement {
  const list = [...new Set([...choices, ...(value > 0 ? [value] : [])])].sort((a, b) => a - b);
  const cell = h("span", "c-field");
  cell.append(picker({
    label,
    value: String(value),
    entries: () => [...(keepAll ? [{ value: "0", label: t("disk.keepAll") }] : []), ...list.map((d) => ({ value: String(d), label: count("disk.days", d) }))],
    pick: (v) => pick(Number(v)),
  }));
  return cell;
}

/** The ledger's files in the agent folder's top level: the tree counts them in the folder's size. */
const LEDGER_FILES = ["ledger.db", "ledger.db-wal", "ledger.db-shm"];

/** The work folders' size: the agent folder without the ledger, which has its own row. */
function workBytes(u: DiskUsage): number {
  const ledger = (u.tree.children ?? []).filter((c) => !c.dir && LEDGER_FILES.includes(c.name)).reduce((a, c) => a + c.bytes, 0);
  return u.tree.bytes - ledger;
}

/** Each work folder: a folder right under a `results` folder. */
function workFolders(n: DiskNode, inResults = false): DiskNode[] {
  const kids = n.children ?? [];
  if (inResults) return kids.filter((c) => c.dir);
  return kids.filter((c) => c.dir).flatMap((c) => workFolders(c, c.name.replace(/\/$/, "") === "results"));
}

/** Every store's size, for the page's head and its tab. */
export function storesTotal(u: DiskUsage): number {
  const st = u.stores ?? {};
  const local = isRemote() ? u.tree.bytes : workBytes(u) + (u.ledger?.bytes ?? 0);
  return local + (st.session_log?.bytes ?? 0) + (st.event_log ? st.event_log.bytes + st.event_log.reserve : 0);
}

/** One store row: name, size, kept, count, and the action, if it has one. */
function storeRow(name: string, bytes: number, kept: HTMLElement, counts: string[], action: HTMLElement | null): HTMLElement {
  const r = h("div", "set-row set-agent on");
  r.setAttribute("role", "row");
  // The first count reads bright, the rest after it.
  const c = h("span", "c-count");
  if (counts.length) c.append(h("b", "", counts[0]));
  if (counts.length > 1) c.append(h("span", "", ` · ${counts.slice(1).join(" · ")}`));
  const end = h("span", "c-acts");
  if (action) end.append(action);
  r.append(h("span", "c-name", name), h("span", "c-num", size(bytes)), kept, c, end);
  return r;
}

/** Kept as text: a store whose age is not set here. */
const keptText = (text: string) => h("span", "c-kept", text);

/** Opens the ledger's Prune under its row, at 7 days, and counts what it takes. */
async function openPrune(s: DiskState, days: number, redraw: () => void) {
  s.confirm = { days, rows: null };
  redraw();
  try {
    const out = await invoke<{ rows: number }>("prune_count", { days });
    if (s.confirm?.days === days) s.confirm.rows = out.rows;
  } catch (e) {
    s.error = String(e);
    s.confirm = null;
  }
  redraw();
  document.querySelector<HTMLElement>(".set-stores .confirm .act-danger, .set-stores .confirm .ctl-pick")?.focus();
}

/** Prune: the rows of the closed work at the age go. The line says how many went, read in the same step. */
async function runPrune(s: DiskState, redraw: () => void) {
  const c = s.confirm;
  if (!c) return;
  s.confirm = null;
  s.flushing = t("disk.pruning");
  s.removed = null;
  s.error = null;
  redraw();
  try {
    const out = await invoke<{ rows: number }>("prune_ledger", { days: c.days });
    s.removed = tn("disk.pruned", out.rows, { count: out.rows.toLocaleString(locale()) });
  } catch (e) {
    s.error = String(e);
  } finally {
    s.flushing = null;
  }
  await countDisk(s, redraw, true);
  document.querySelector<HTMLElement>('.set-stores [data-key="prune"]')?.focus();
}

/** The confirm row under the ledger: the rows it takes, the age, Cancel and Prune. Esc closes it. */
function pruneRow(s: DiskState, redraw: () => void): HTMLElement {
  const c = s.confirm!;
  const r = h("div", "set-row set-agent on confirm");
  r.setAttribute("role", "row");
  const close = () => {
    s.confirm = null;
    redraw();
    document.querySelector<HTMLElement>('.set-stores [data-key="prune"]')?.focus();
  };
  const age = daysPicker(t("disk.pruneAge"), c.days, (d) => void openPrune(s, d, redraw), [7, 14, 30, 60, 90], false);
  const end = h("span", "c-acts");
  end.append(smallButton(t("dialog.cancel"), close));
  if (c.rows) {
    const go = smallButton(t("disk.pruneAction"), () => void runPrune(s, redraw));
    go.classList.add("act-danger");
    end.append(go);
  }
  const n = h("span", "c-num", c.rows === null ? "" : tn("disk.rows", c.rows, { count: c.rows.toLocaleString(locale()) }));
  r.append(h("span", "c-name", t("disk.pruneLedger")), n, age, h("span", "c-says"), end);
  r.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
    }
  });
  return r;
}

/**
 * The stores table: one row for each store Skiff keeps, with one pattern:
 * Name | Size | Kept | Count | action. This computer: work folders, the
 * ledger, the session log, the event log. A remote Host: its file cache,
 * session log and event log; one without `disk_use@1` has the cache only.
 */
function storesTable(s: DiskState, u: DiskUsage | null, acts: DiskActs, redraw: () => void): HTMLElement {
  const table = h("div", "set-table set-stores");
  table.setAttribute("role", "table");
  const cols = h("div", "set-row set-cols");
  cols.setAttribute("role", "row");
  cols.append(h("span", "", t("disk.colName")), h("span", "c-num", t("disk.colSize")), h("span", "", t("disk.colKept")), h("span", "", t("disk.colCount")), h("span"));
  table.append(cols);
  if (!u || s.counting) return table;
  const busyNow = busy(s);
  const st = u.stores ?? {};
  if (isRemote()) {
    table.append(storeRow(t("disk.fileCache"), u.tree.bytes, keptText(t("disk.keepAll")), [count("disk.files", u.tree.files)], null));
  } else {
    const folders = workFolders(u.tree);
    const can = folders.filter((f) => canFlush(f) > 0).length;
    let flush: HTMLElement | null = null;
    if (canFlush(u.tree) > 0) {
      const b = smallButton(t("disk.flushButton"), () => askFlush(s, u.tree, redraw), { danger: true });
      b.dataset.key = "flush-all";
      b.disabled = busyNow;
      flush = b;
    }
    table.append(storeRow(t("disk.workFolders"), workBytes(u), daysPicker(t("disk.auto"), u.cache_days, acts.setCacheDays), [count("disk.folders", folders.length), tn("disk.canFlush", can, { count: can.toLocaleString(locale()) })], flush));
    const l = u.ledger;
    if (l) {
      let prune: HTMLElement | null = null;
      if (l.closed > 0 && !l.error) {
        const b = smallButton(t("disk.pruneButton"), () => void openPrune(s, 7, redraw), { danger: true });
        b.dataset.key = "prune";
        b.disabled = busyNow || !!s.confirm;
        prune = b;
      }
      const counts = l.error ? [] : [tn("disk.open", l.open, { count: l.open.toLocaleString(locale()) }), tn("disk.closed", l.closed, { count: l.closed.toLocaleString(locale()) })];
      table.append(storeRow(t("disk.ledger"), l.bytes, daysPicker(t("disk.ledgerKept"), l.days, acts.setLedgerDays), counts, prune));
      if (s.confirm) table.append(pruneRow(s, redraw));
    }
  }
  if (st.session_log) {
    const x = st.session_log;
    table.append(storeRow(t("disk.sessionLog"), x.bytes, daysPicker(t("disk.sessionLogKept"), x.days, acts.setLogDays), x.count == null ? [] : [tn("disk.rows", x.count, { count: x.count.toLocaleString(locale()) })], null));
  }
  if (st.event_log) {
    const x = st.event_log;
    const counts = [...(x.count == null ? [] : [tn("disk.events", x.count, { count: x.count.toLocaleString(locale()) })]), ...(x.reserve ? [t("disk.reserve", { size: size(x.reserve) })] : [])];
    table.append(storeRow(t("disk.eventLog"), x.bytes + x.reserve, keptText(count("disk.days", x.days)), counts, null));
  }
  return table;
}
