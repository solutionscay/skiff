import { button, h } from "../ui/dom";
import { t } from "../i18n";
import { copyText } from "../platform/clipboard";
import { showError } from "../ui/alerts";
import { canDisconnect, connectEndpoint, disconnect, orderedConnections, retry, type Connection } from "./connections";
import { hostLabel, knownHosts, type HostsPage } from "./hosts";

type RowAction = "connect" | "cancel" | "disconnect";
const rowAction = (c: Connection | undefined): RowAction => (!c ? "connect" : c.phase === "up" ? "disconnect" : "cancel");
const ACTION_LABEL = { connect: "hosts.connect", cancel: "dialog.cancel", disconnect: "hosts.disconnect" } as const;

interface HostSlot {
  id: string | null;
  wrap: HTMLElement;
  square: HTMLElement;
  name: HTMLElement;
  state: HTMLElement;
  action: HTMLButtonElement;
  /** What the action button says it does. */
  shown: RowAction;
  detail: HTMLElement | null;
  detailPhase: "connecting" | "failed" | null;
  linesEl: HTMLElement | null;
  errorEl: HTMLElement | null;
  timeEl: HTMLElement | null;
  linesCount: number;
  lastLine: string;
}

export function hostIcon(remote: boolean) {
  const el = h("span", "host-icon");
  el.innerHTML = remote
    ? '<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="7"/><rect x="3" y="13" width="18" height="7"/><path d="M7 7.5h1M7 16.5h1"/></svg>'
    : '<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="12"/><path d="M8 20h8M12 16v4"/></svg>';
  return el;
}

let closePanel: (() => void) | undefined;
export function openHostsPanel(anchor: HTMLElement, manage: (p: HostsPage) => void) {
  if (closePanel) {
    closePanel();
    return;
  }
  const panel = h("section", "hosts-panel");
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-label", t("settings.tab.hosts"));
  const rect = anchor.getBoundingClientRect();
  panel.style.top = rect.bottom + "px";
  panel.style.right = Math.max(0, innerWidth - rect.right) + "px";
  document.body.append(panel);
  anchor.setAttribute("aria-expanded", "true");
  function close() {
    clearInterval(timer);
    panel.remove();
    closePanel = undefined;
    anchor.setAttribute("aria-expanded", "false");
    window.removeEventListener("skiff-host-panel", draw);
    document.removeEventListener("pointerdown", outside, true);
    document.removeEventListener("keydown", key, true);
    anchor.focus();
  }
  const outside = (e: PointerEvent) => {
    if (!panel.contains(e.target as Node) && !anchor.contains(e.target as Node)) close();
  };
  const key = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopImmediatePropagation();
      close();
    }
  };
  const settings = (p: HostsPage) => {
    close();
    manage(p);
  };
  const list = h("div", "hp-list");
  panel.append(
    h("div", "hp-title", t("settings.tab.hosts")),
    list,
    button("hp-foot", t("hosts.addSsh"), () => settings({ add: true })),
    button("hp-foot", t("hosts.manage"), () => settings({})),
  );
  const slots = new Map<string | null, HostSlot>();
  const connectionFor = (id: string | null) => orderedConnections().find((it) => it.endpoint === id);

  function createSlot(id: string | null): HostSlot {
    const wrap = h("div", "hp-host");
    const row = h("div", "hp-row");
    const square = h("span", "host-square off");
    const name = h("span", "hp-name");
    const state = h("span", "hp-state");
    // The action under the pointer when the press started: the label can change before the release.
    let pressed: RowAction | null = null;
    const action = button("hp-act", "", () => {
      const c = connectionFor(id);
      const meant = pressed ?? slot.shown;
      pressed = null;
      // The host moved on since the person read the button, so a Cancel never disconnects a connected host.
      if (meant !== rowAction(c)) return draw();
      void (c ? disconnect(c) : connectEndpoint(id)).catch(showError);
    });
    action.addEventListener("pointerdown", () => (pressed = slot.shown));
    row.append(square, hostIcon(id !== null), name, state, action);
    wrap.append(row);
    const slot: HostSlot = {
      id,
      wrap,
      square,
      name,
      state,
      action,
      shown: "connect",
      detail: null,
      detailPhase: null,
      linesEl: null,
      errorEl: null,
      timeEl: null,
      linesCount: -1,
      lastLine: "",
    };
    return slot;
  }

  function updateTime(slot: HostSlot, c: Connection) {
    if (!slot.timeEl) return;
    const text = c.phase === "failed"
      ? t("connect.nextTry", { n: Math.max(0, Math.ceil((c.next - Date.now()) / 1000)) })
      : t("connect.elapsed", { n: Math.max(0, Math.floor((Date.now() - c.since) / 1000)) });
    if (slot.timeEl.textContent !== text) slot.timeEl.textContent = text;
  }

  function updateSlot(slot: HostSlot, c: Connection | undefined) {
    const label = hostLabel(slot.id);
    const squareClass = "host-square " + (c?.phase ?? "off");
    if (slot.square.className !== squareClass) slot.square.className = squareClass;
    if (slot.name.textContent !== label) slot.name.textContent = label;
    const stateText = c
      ? c.phase === "up"
        ? t("hosts.connected")
        : c.phase === "failed"
          ? t("hosts.needsAttention")
          : t("connect.connecting", { host: label })
      : t("hosts.disconnected");
    if (slot.state.textContent !== stateText) slot.state.textContent = stateText;
    slot.shown = rowAction(c);
    const actText = t(ACTION_LABEL[slot.shown]);
    if (slot.action.textContent !== actText) slot.action.textContent = actText;
    const disabled = !!c && !canDisconnect(c);
    if (slot.action.disabled !== disabled) slot.action.disabled = disabled;

    if (!c || c.phase === "up") {
      if (slot.detail) {
        slot.detail.remove();
        slot.detail = null;
        slot.detailPhase = null;
        slot.linesEl = null;
        slot.errorEl = null;
        slot.timeEl = null;
        slot.linesCount = -1;
        slot.lastLine = "";
      }
      return;
    }

    if (slot.detailPhase !== c.phase) {
      slot.detail?.remove();
      const detail = h("div", "hp-detail");
      const linesEl = h("div", "hp-lines");
      const timeEl = h("div", "hp-time");
      detail.append(linesEl);
      let errorEl: HTMLElement | null = null;
      if (c.phase === "failed") {
        errorEl = h("div", "hp-error", t("connect.cannot", { host: label }));
        const acts = h("div", "cp-acts");
        if (slot.id) acts.append(button("cp-btn", t("connect.check"), () => settings({ check: slot.id! })));
        acts.append(
          button("cp-btn", t("connect.tryAgain"), () => {
            const cur = connectionFor(slot.id);
            if (cur) retry(cur);
          }),
          button("cp-btn", t("connect.copyOutput"), () => {
            const cur = connectionFor(slot.id);
            if (cur) void copyText(cur.lines.join("\n"));
          }),
        );
        detail.append(errorEl, timeEl, acts);
      } else {
        detail.append(timeEl);
      }
      slot.wrap.append(detail);
      slot.detail = detail;
      slot.detailPhase = c.phase;
      slot.linesEl = linesEl;
      slot.errorEl = errorEl;
      slot.timeEl = timeEl;
      slot.linesCount = -1;
      slot.lastLine = "";
    }

    if (slot.errorEl) {
      const errText = t("connect.cannot", { host: label });
      if (slot.errorEl.textContent !== errText) slot.errorEl.textContent = errText;
    }

    const shown = c.phase === "failed" ? c.lines : c.lines.slice(-8);
    const last = shown.at(-1) ?? "";
    if (slot.linesCount !== c.lines.length || slot.lastLine !== last) {
      slot.linesCount = c.lines.length;
      slot.lastLine = last;
      slot.linesEl!.replaceChildren(...shown.map((line) => h("div", "", line)));
    }
    updateTime(slot, c);
  }

  function draw() {
    const hosts = orderedConnections();
    const ids: (string | null)[] = [null, ...knownHosts().map((h) => h.id)];
    const active = new Set(ids);
    for (const [id, slot] of slots) {
      if (!active.has(id)) {
        slot.wrap.remove();
        slots.delete(id);
      }
    }
    ids.forEach((id, i) => {
      let slot = slots.get(id);
      if (!slot) {
        slot = createSlot(id);
        slots.set(id, slot);
      }
      if (list.children[i] !== slot.wrap) list.insertBefore(slot.wrap, list.children[i] ?? null);
      updateSlot(slot, hosts.find((it) => it.endpoint === id));
    });
  }

  function tick() {
    const hosts = orderedConnections();
    for (const [id, slot] of slots) {
      if (!slot.timeEl) continue;
      const c = hosts.find((it) => it.endpoint === id);
      // A host is up before its first refresh ends, and the panel event comes only after it.
      if (c?.phase !== slot.detailPhase) return draw();
      updateTime(slot, c!);
    }
  }

  closePanel = close;
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("keydown", key, true);
  window.addEventListener("skiff-host-panel", draw);
  const timer = window.setInterval(tick, 1000);
  draw();
  panel.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
}
