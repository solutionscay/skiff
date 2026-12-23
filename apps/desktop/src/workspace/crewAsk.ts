/**
 * The question of a session that waits. Only what Skiff knows today: the
 * question is the program's own report (OSC 7501); with none, a row says only
 * that the agent waits. The time shows only when this app saw the wait begin.
 */
import { stateSince } from "../app/state";
import { t } from "../i18n";
import type { SessionInfo } from "../platform/types";
import { h } from "../ui/dom";
import { reported } from "./programStatus";

/** The question a waiting program reported, as it wrote it. "" when it reported none. */
export const askOf = (s: SessionInfo) => (s.state === "waiting" ? reported(s)?.msg ?? "" : "");

/** How long the session has waited: "12m". "" when this app did not see the wait begin. */
export function waited(s: SessionInfo, now = Date.now()): string {
  const at = s.state === "waiting" ? stateSince.get(s.id) : undefined;
  if (at === undefined) return "";
  const m = Math.floor(Math.max(0, now - at) / 60000);
  return m < 1 ? t("activity.now") : m < 60 ? t("activity.minutes", { n: m }) : t("activity.hours", { n: Math.round(m / 60) });
}

/** The room a question takes under its row, in units: one or two lines of 16, and 4 of air. */
export const askLines = (q: string) => (q.length > 34 ? 2 : 1);
export const askHeight = (s: SessionInfo) => (askOf(s) ? askLines(askOf(s)) * 16 + 4 : 0);

/**
 * A waiting session row takes its question under its line, and its time
 * before its mark. Called from `applyLook`: the row is kept, its parts change.
 * The mark stays the row's last child; CSS puts the question under the line.
 */
export function applyAsk(row: HTMLElement, s: SessionInfo) {
  const q = askOf(s), time = waited(s);
  const mark = row.lastElementChild;
  let tm = row.querySelector<HTMLElement>(":scope > .wait-time");
  if (time) {
    if (!tm) row.insertBefore((tm = h("span", "wait-time")), mark);
    if (tm.textContent !== time) tm.textContent = time;
  } else tm?.remove();
  let el = row.querySelector<HTMLElement>(":scope > .ask");
  if (q) {
    if (!el) row.insertBefore((el = h("span", "ask")), mark);
    if (el.textContent !== q) el.textContent = q;
    el.classList.toggle("two", askLines(q) === 2);
  } else el?.remove();
  row.classList.toggle("asks", !!q);
  const extra = askHeight(s), had = Number(row.dataset.askH ?? 0);
  if (extra === had) return;
  row.dataset.askH = String(extra);
  row.style.height = extra ? `calc(${20 + extra} * var(--u))` : "";
  // A kept row in a kept block: the block's fixed height takes the difference.
  const block = row.parentElement;
  const m = block?.classList.contains("sessions-block") ? /^calc\((\d+) \* var\(--u\)\)$/.exec(block.style.height) : null;
  if (m) block!.style.height = `calc(${Number(m[1]) + extra - had} * var(--u))`;
}
