import { hostCounts } from "../app/attention";
import { button } from "../ui/dom";
import { ctxMenu } from "../ui/contextMenu";
import type { MenuEntry } from "../ui/menu";
import { showError } from "../ui/alerts";
import { canDisconnect, connection, disconnect, focusConnection, orderedConnections, titleOfHost } from "../app/connections";
import { keepPressedClick } from "./pressClick";
import { clipboardAllowed, loadHosts, manageHost, toggleClipboard } from "../app/hosts";
import { hostIcon } from "../app/hostsPanel";
import { pageRoute, routeOf, withinHost } from "../platform/invoke";
import { lineIndex, worktreeLines } from "./sidebarLines";
/** The session tree and its focus, caret, and hover restoration. */
import { agentKind } from "../appearance/agentIcon";
import { appliedTheme } from "../appearance/themes";
import { agentName, taskTitle } from "./model";
import { $, h } from "../ui/dom";
import { launchMenu } from "../app/panels";
import { itemKey, listItems } from "../app/keyboard";
import { DEFAULT_ACCENT, S, selectedWorktree, sessions } from "../app/state";
import { accent, currentWorktree, place } from "../app/stateQueries";
import { bareWorktree, fleetKey, hiddenSplit, isOpen, openToFocused, outsideSessions, rollCounts, projectsHidden, sectionKey, treeDrag, treeSections } from "./tree";
import { renderWorkspaceStatus, shows, workspaceOpen } from "./profile";
import { fleetScope, fleetSkipperOf, skiffAgentFolder, syncSkiffAgent } from "../app/skiffAgent";
import { step, tally } from "../diagnostics/stalls";
import { t } from "../i18n";
import { renderPinned, renderSkippers, renderViewToggle, skippersOn } from "./skippersView";
import { anchorOf, keepAnchor, restoreFocus, type Anchor, type Caret } from "./sidebarFocus";
import { applyLook, look, sessionBlock, setChildren } from "./sessionRows";
import { projectSkipperRow, skiffAgentRow, skipperSig, syncSkipperRow } from "./skipperRows";
import { AGENT_BLOCK, OTHER_BLOCK, OUTSIDE_BLOCK, listGeneration, outsideSig, projectBlockKey, sidebarSig } from "./sidebarSig";
import { bareBlock, projectBlock, worktreeBlock } from "./projectRows";
import { otherHead, outsideBlock, outsideHead, projectsNote, sectionHead, shownBlock } from "./sectionRows";

interface TreeCache {
  lastSig: string;
  blocks: Map<string, HTMLElement>;
  blockSigs: Map<string, string>;
  sectionKids: Map<string, HTMLElement>;
}
const trees = new WeakMap<HTMLElement, TreeCache>();
const sections = new Map<number, HTMLElement>();
/** With pins, the Hosts scroll in their own box, under the Pinned section. */
const hostBox = h("div", "sk-hosts");
// Focus mode and Maximize read the kind of the roved row for the native menu.
// A live pane and an absent row allow both. Other rows need the current tree structure.
const menuInputs = () => [pageRoute()?.entry, S.projects, S.groups, sessions.size, S.roveKey, S.groupPicked, S.focused, S.renaming?.id, S.renamingSession, skippersOn()];
let drawnInputs: unknown[] = [];

export function menuNeedsSidebar(causes: Set<string>) {
  if (!S.groupPicked && (!S.roveKey || sessions.has(S.roveKey))) return false;
  const key = S.roveKey ?? "";
  return menuInputs().some((x, i) => x !== drawnInputs[i]) || causes.has("workspace") ||
    (causes.has("files") && /^files?:/.test(key)) || (causes.has("git") && /^changes?:/.test(key)) ||
    (causes.has("skipper-pins") && skippersOn());
}

/** The status bar and the agent's settings stay current under a cover. */
export function syncSidebar() {
  renderWorkspaceStatus();
  syncSkiffAgent();
}

export function renderSidebar() {
  if (treeDrag.active) return;
  drawnInputs = menuInputs();
  syncSidebar();
  renderViewToggle();
  const side = $<HTMLElement>("sidebar-scroll");
  const hosts = orderedConnections();
  if (!hosts.length) return drawTree(side, true);
  const active = pageRoute()?.entry;
  const nodes: HTMLElement[] = [];
  // Only the Skippers list has pins. Their section stays above every Host.
  const pinned = skippersOn() ? renderPinned() : null;
  for (const c of hosts) {
    const route = routeOf(c.entry)!;
    let section = sections.get(c.entry);
    if (!section) {
      section = h("section","host-section");
      section.dataset.hostEntry = String(c.entry);
      const head = h("div","host-head");
      const fold = button("host-fold","",() => { c.folded = !c.folded; renderSidebar(); });
      fold.append(hostIcon(c.endpoint !== null),h("span","host-head-name"),h("span","hp-state"),h("span","host-chevron"));
      const more = button("host-more","⋯",() => {
        const box = more.getBoundingClientRect();
        const entries: MenuEntry[] = [];
        if (c.endpoint) entries.push({label:t("hosts.checkHost",{name:titleOfHost(c)}),run:() => manageHost({check:c.endpoint!})});
        if (c.endpoint && c.phase === "up") entries.push({label:t(pageRoute()?.entry === c.entry && clipboardAllowed() ? "hosts.clipboardBlock" : "hosts.clipboardAllow"),run:async () => { focusConnection(c); await loadHosts(); await toggleClipboard(); }});
        entries.push({label:t("hosts.disconnect"),disabled:!canDisconnect(c),run:() => void disconnect(c).catch(showError)},
          {label:t("hosts.manage"),run:() => manageHost({})});
        ctxMenu.open(box.left,box.bottom,titleOfHost(c),entries);
      });
      head.append(fold,more);
      const tree = h("div","host-tree");
      for (const event of ["pointerdown","focusin","contextmenu","click"]) {
        tree.addEventListener(event,() => focusConnection(c,false),true);
      }
      keepPressedClick(tree);
      section.append(head,tree);
      sections.set(c.entry,section);
    }
    const head = section.firstElementChild as HTMLElement;
    const tree = section.lastElementChild as HTMLElement;
    head.hidden = hosts.length === 1;
    head.style.display = head.hidden ? "none" : "";
    head.querySelector(".host-head-name")!.textContent = titleOfHost(c);
    head.querySelector(".hp-state")!.textContent = c.phase === "up" ? "" : t(c.phase === "failed" ? "hosts.needsAttention" : "connect.connecting",{host:titleOfHost(c)});
    const counts = head.querySelector(".tree-roll");
    counts?.remove();
    if (c.folded && c.phase === "up") withinHost(route,() => {
      const { waiting, working, unread } = hostCounts();
      const marks = rollCounts(waiting, working, unread);
      if (marks) head.querySelector(".host-chevron")!.before(marks);
    });
    head.querySelector(".host-chevron")!.textContent = c.folded ? "▸" : "▾";
    head.querySelector("button")!.setAttribute("aria-expanded",String(!c.folded));
    tree.hidden = hosts.length > 1 && c.folded;
    tree.classList.toggle("offline",c.phase !== "up" && !!route.host);
    section.classList.toggle("focused-host",active === c.entry);
    if (!tree.hidden) {
      if (route.host) withinHost(route,() => drawTree(tree,active === c.entry));
      else tree.replaceChildren(h("div","note-row",t("sidebar.waitingFor",{host:titleOfHost(c)})));
    }
    nodes.push(section);
  }
  for (const id of sections.keys()) if (!connection(id)) sections.delete(id);
  // The list that scrolls is the side panel itself, or the Hosts' box under the pins. A change of one for the other keeps the place.
  const before = hostBox.isConnected ? hostBox : side;
  const scroll = before === (pinned ? hostBox : side) ? null : before.scrollTop;
  side.classList.toggle("pins",!!pinned);
  if (pinned) {
    setChildren(side,[pinned,hostBox]);
    setChildren(hostBox,nodes);
  } else setChildren(side,nodes);
  if (scroll) (pinned ? hostBox : side).scrollTop = scroll;
}

function drawTree(side: HTMLElement, foreground: boolean) {
  let cache = trees.get(side);
  if (!cache) {
    cache = { lastSig:"", blocks:new Map(), blockSigs:new Map(), sectionKids:new Map() };
    trees.set(side,cache);
  }
  const {blocks,blockSigs,sectionKids} = cache;
  if (skippersOn()) {
    // The tree draws whole again when it comes back.
    cache.lastSig = "";
    const active = document.activeElement as HTMLElement | null;
    const key = active?.closest("#sidebar-scroll") ? active.dataset.session ?? active.dataset.key : undefined;
    const near = renderSkippers(side, key);
    if (foreground) restoreFocus(side, key, null, near);
    return;
  }
  if (foreground) openToFocused();
  const index = lineIndex();
  const sig = step("render.sidebar.sig", () => sidebarSig(index));
  if (cache.lastSig === sig.all) return tally("sidebar.same");
  cache.lastSig = sig.all;
  tally("sidebar.drawn");
  // Keep focus and the selected range in an inline control across re-renders,
  // so a render while a rename is open does not undo its select-all.
  const active = document.activeElement as HTMLElement | null;
  // The sidebar is rebuilt whenever sessions update. Keep focus on any list
  // row as well as inline rename fields, otherwise a selected session loses
  // its keyboard shortcuts after the next render.
  const activeKey = active?.dataset?.key ?? active?.dataset?.session ?? active?.dataset?.wt ?? active?.dataset?.group;
  const caret: Caret | null = active instanceof HTMLInputElement && active.selectionStart !== null
    ? [active.selectionStart, active.selectionEnd ?? active.selectionStart, active.selectionDirection ?? "none"]
    : null;
  // Read before the first row comes or goes: the rows, where the view is, and the
  // rows after the focused one, then before it, nearest first. If the focused row
  // goes (its session ended), the cursor moves to the next one left. A state
  // change alone moves no row: no read, no layout forced, no focus to put back.
  let items: HTMLElement[] | undefined;
  let near: string[] = [];
  let anchor: Anchor | null = null;
  const takeAnchor = () => {
    if (!foreground || items) return;
    items = listItems();
    const at = active ? items.indexOf(active) : -1;
    near = at < 0 ? [] : [...items.slice(at + 1), ...items.slice(0, at).reverse()].map(itemKey);
    anchor = anchorOf(side, items);
  };

  // The block drawn last time when what it shows is the same, else a new one.
  const next = new Map<string, HTMLElement>();
  const sigs = new Map<string, string>();
  // A block drawn again gets the old one: its session rows that still fit stay (sessionBlock).
  const keep = (key: string, sig: string, build: (old?: HTMLElement) => HTMLElement) => {
    const old = blocks.get(key);
    const el = old && blockSigs.get(key) === sig ? old : (tally("sidebar.block"), takeAnchor(), build(old));
    next.set(key, el);
    sigs.set(key, sig);
    return el;
  };
  const nodes: HTMLElement[] = [];
  const kidsNow = new Set<string>();
  if (skiffAgentFolder()) nodes.push(keep(AGENT_BLOCK, sig.parts.get(AGENT_BLOCK)!, skiffAgentRow));
  for (const sec of treeSections()) {
    // A head holds its projects. Folded, it counts what they wait on, work on and left unread.
    const fleetSkipper = sec.fleet ? fleetSkipperOf(sec.fleet) : null;
    // A fleet that hides its projects keeps its Skipper and the sessions that need a look.
    const split = sec.fleet && projectsHidden(sec.fleet) ? hiddenSplit(sec.projects) : null;
    // With none of them, or with no project under Projects, the head is alone: no chevron and no fold.
    const alone = sec.fleet ? !!split && !fleetSkipper && !split.shown.length : !sec.projects.length;
    // A lone fleet head has no rows. A lone Projects head keeps its empty box.
    const open = alone ? !sec.fleet : isOpen(sectionKey(sec.fleet));
    const headSig = JSON.stringify([
      listGeneration(), sec.fleet, open, workspaceOpen(), sec.projects.map((p) => p.name), split?.hidden ?? null, alone,
      open ? null : sec.projects.map((p) => [sig.parts.get(projectBlockKey(p.name)), sig.looks.get(projectBlockKey(p.name)) ?? null]),
      open || !sec.fleet ? null : [fleetSkipperOf(sec.fleet)?.state ?? null, fleetSkipperOf(sec.fleet)?.unread ?? false],
    ]);
    nodes.push(keep(`head:${sec.fleet ?? ""}`, headSig, () => sectionHead(sec, split?.hidden ?? null, alone)));
    if (!open) continue;
    const sk = sec.fleet ?? "";
    kidsNow.add(sk);
    let kids = sectionKids.get(sk);
    if (!kids) {
      kids = h("div", "tree-kids");
      if (sec.fleet) kids.dataset.kids = fleetKey(sec.fleet);
      sectionKids.set(sk, kids);
    }
    // A fleet's Skipper is the first row under its head.
    const skipperRow = sec.fleet && fleetSkipper
      ? [keep(`skipper:${sec.fleet}`, JSON.stringify([listGeneration(), skipperSig(fleetScope(sec.fleet))]), () => projectSkipperRow(fleetScope(sec.fleet!), fleetSkipper))]
      : [];
    const shownSig = split ? JSON.stringify([listGeneration(), appliedTheme(), S.selection, S.renamingSession, split.shown.map((x) => [x.id, x.state, x.unread, x.exit_code, x.agent_exit, taskTitle(x), agentName(x), agentKind(x), place(x)?.project.name])]) : "";
    setChildren(kids, [...skipperRow, ...(split
      ? split.shown.length ? [keep(`shown:${sec.fleet}`, shownSig, (old) => shownBlock(split.shown, old))] : []
      : sec.projects.map((p) => {
        const k = projectBlockKey(p.name);
        const block = keep(k, sig.parts.get(k)!, () => projectBlock(p, index));
        const kids = [...block.children].find((el) => el.classList.contains("tree-kids")) as HTMLElement | undefined;
        if (kids && !p.error && p.worktrees.length) {
          const bare = bareWorktree(p);
          const prefix = [...kids.children].filter((el) => !(el as HTMLElement).dataset.worktreeBlock) as HTMLElement[];
          const worktrees = p.worktrees.map((w) => {
            const wk = `worktree:${p.name}:${w.path}`;
            return keep(wk, sig.parts.get(wk)!, (old) => {
              const rows = old?.querySelector<HTMLElement>(":scope > .sessions-block, :scope > .wt-body > .sessions-block") ?? undefined;
              const body = bare === w ? bareBlock(p, w, index, rows) : worktreeBlock(p, w, w.path === selectedWorktree.get(p.name), accent(p), index, rows);
              body.dataset.worktreeBlock = w.path;
              return body;
            });
          });
          setChildren(kids, [...prefix, ...worktrees], takeAnchor);
        }
        return syncSkipperRow(block, p, takeAnchor);
      }))], takeAnchor);
    nodes.push(kids);
  }
  // A folded section's rows start over when it opens: the fold left them shrunk.
  for (const k of [...sectionKids.keys()]) if (!kidsNow.has(k)) sectionKids.delete(k);
  const note = projectsNote();
  if (note) nodes.push(note);
  else if (S.projects.length && !S.projects.some(shows)) nodes.push(h("div", "note-row", t("sidebar.noProjectsHere")));
  // Sessions the open workspace would hide: never out of sight (#229).
  const outside = outsideSessions();
  if (outside.length) {
    nodes.push(keep(`${OUTSIDE_BLOCK}-head`, "", outsideHead));
    const outsideKey = JSON.stringify([listGeneration(), appliedTheme(), S.selection, S.renamingSession, outsideSig()]);
    nodes.push(keep(OUTSIDE_BLOCK, outsideKey, (old) => outsideBlock(outside, old)));
  }
  // Sessions whose folder is in no project.
  if (worktreeLines(null, index).length) {
    nodes.push(keep(`${OTHER_BLOCK}-head`, "", otherHead));
    nodes.push(keep(OTHER_BLOCK, sig.parts.get(OTHER_BLOCK)!, (old) => sessionBlock(worktreeLines(null, index), DEFAULT_ACCENT, old)));
  }
  setChildren(side, nodes, takeAnchor);
  // Rows in kept blocks take the new state of their session.
  for (const row of side.querySelectorAll<HTMLElement>(".session-row[data-look]")) {
    const s = sessions.get(row.dataset.session!);
    if (s && row.dataset.look !== look(s)) {
      tally("sidebar.row");
      applyLook(row, s);
    }
  }
  cache.blocks = next;
  cache.blockSigs = sigs;
  if (anchor) keepAnchor(side, anchor);
  if (items) restoreFocus(side, activeKey, caret, near);
}

// Right-click on the empty part of the list: the + menu for the current worktree.
$<HTMLElement>("sidebar-scroll").addEventListener("contextmenu", (e) => {
  const on = e.target as Element;
  // The name on the Projects head has no menu of its own: it stays this empty part.
  if (e.defaultPrevented || (on.closest("button, input, .wt-count") && !on.closest(".projects-head .fleet-pick"))) return;
  const at = currentWorktree();
  if (!at) return;
  e.preventDefault();
  launchMenu.open({ x: e.clientX, y: e.clientY }, at.p, at.w);
});
