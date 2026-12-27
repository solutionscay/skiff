/**
 * The page of one schedule, in the Ledger's Schedules tab, and the empty page
 * of a new one. A page to read first: the name, When, For and the whole task,
 * each changed where it stands. The runs come under it (ledgerSchedules.ts).
 *
 * What the person types or picks is a draft until the Host has it. The draft
 * is kept by schedule and Host, apart from the elements: a refresh, the way
 * back, another tab, a folded panel or another Host never loses it. A field
 * saves when the person leaves it, a pick saves at once, one call at a time.
 * A save sends only the field that changed, so the command, the gate and a
 * pane target from `skiff schedule` stay as they are. Who gets the task is one
 * field: its kind and its picks go in one call, once all are picked. A failed save leaves the
 * draft in its field with the CLI's line under it, and it goes again the next
 * time the person leaves the field.
 *
 * A new schedule is only a draft: nothing goes to the Host before Create.
 */
import { hostInvoke } from "../app/hostCaps";
import { render } from "../app/renderRequest";
import { S } from "../app/state";
import { skiffAgentName } from "../app/skiffAgent";
import { forSentence, skipperChoices, whenSentence } from "../appearance/scheduleFields";
import { fromCron, whenWords } from "../appearance/whenSentence";
import { type MessageKey, t } from "../i18n";
import { pageRoute, routeOf, withinHost, type HostRoute } from "../platform/invoke";
import { smallButton } from "../ui/controls";
import { button, h, setHidden, setText } from "../ui/dom";
import { BACK, failure, keepKeys, lead, moreButton, stateLine, tag, targetText, type ScheduleCtl } from "./ledgerSchedules";
import { addSchedule, editSchedule, scheduleActs, textFlag } from "./scheduleActions";
import { loadSchedules, scheduleError, schedules, targetProject, type Schedule } from "./scheduleStore";
import { targetFaults, type Target } from "./scheduleTarget";
import { skipperFace } from "./skipperFace";

/** The page of a schedule that is not made yet. */
export const NEW = "new";

/** `target` holds a Target as text (`packed`). */
type Field = "name" | "cron" | "target" | "text";
const FIELDS: Field[] = ["name", "cron", "target", "text"];

/** A target as one draft value. The same target always gives the same text. */
const packed = (x: Target) => JSON.stringify(x.to === "skipper" ? [x.to, x.owner] : [x.to, x.project, x.type]);
function unpacked(text: string): Target {
  const [to, a, b] = JSON.parse(text) as [Target["to"], string, string];
  return to === "skipper" ? { to, owner: a } : { to, project: a, type: b };
}

interface Page {
  uid: string;
  on: HostRoute | null;
  /** The schedule as the Host has it. Null on a new one. */
  s: Schedule | null;
  /** What the person changed and the Host does not have. */
  draft: Partial<Record<Field, string>>;
  /** A saved value that `s` does not show yet. */
  sent: Partial<Record<Field, { value: string; s: Schedule }>>;
  error: Partial<Record<Field | "read", string>>;
  /** The task on the Host. Null: not read yet. */
  text: string | null;
  /** The newest read of the task, and the schedule it was for. */
  read: number;
  readFor: Schedule | null;
  /** The fields to save, and the calls that save them. */
  queue: Set<Field>;
  saving: Promise<void> | null;
  /** Create runs. */
  making: boolean;
  /** The person picked Custom for When. */
  custom: boolean;
  /** The last target of each kind: a change of kind and back keeps the picks. */
  kept: Partial<Record<Target["to"], string>>;
}

const pages = new Map<string, Page>();
/** Moves with each change the panel shows. */
export let pageGeneration = 0;

const keyOf = (uid: string, on: HostRoute | null) => `${on?.entry ?? ""} ${uid}`;

function pageOf(uid: string, on: HostRoute | null, s: Schedule | null, owner: string): Page {
  const k = keyOf(uid, on);
  let p = pages.get(k);
  if (!p) pages.set(k, (p = { uid, on, s, draft: s ? {} : { name: "", cron: "0 9 * * *", target: packed({ to: "skipper", owner }), text: "" }, sent: {}, error: {}, text: null, read: 0, readFor: null, queue: new Set(), saving: null, making: false, custom: false, kept: {} }));
  if (s) p.s = s;
  p.on = on;
  return p;
}

/** The value on the Host. */
function saved(p: Page, f: Field): string {
  const s = p.s;
  if (!s) return "";
  const sent = p.sent[f];
  if (sent?.s === s) return sent.value;
  if (f === "target") return s.target === "skipper" ? packed({ to: "skipper", owner: s.owner ?? "grand" }) : s.target === "type" ? packed({ to: "type", project: s.project ?? "", type: s.type ?? "" }) : "";
  return { name: s.name, cron: s.cron, text: p.text ?? "" }[f];
}

/** The value on the page. */
const value = (p: Page, f: Field): string => p.draft[f] ?? saved(p, f);

/** The target on the page. Null: a named pane or no agent step, which the page does not change. */
function targetOf(p: Page): Target | null {
  const v = value(p, "target");
  if (!v) return null;
  const x = unpacked(v);
  return x.to === "type" && p.s?.command ? { ...x, project: p.s.project ?? "" } : x;
}

/** Reads the lists of the page's own Host: a save can run after a change of Host. */
function onHost<T>(p: Page, read: () => T): T {
  const live = p.on && routeOf(p.on.entry);
  return live ? withinHost(live, read) : read();
}

/** The rule of `skiff schedule` for a name. */
const NAME = /^[A-Za-z0-9][\w.-]{0,59}$/;
const nameError = (name: string) => (NAME.test(name) ? null : t("schedules.badName"));

const skipperArg = (scope: string) => skipperChoices(skiffAgentName()).find((x) => x.scope === scope)?.arg ?? scope;

/**
 * The flags of a whole target. `was`: the target that it replaces. A command
 * runs in the schedule's project, so with one the project stays as it is.
 */
export function targetFlags(x: Target, was: Target["to"] | null, command: boolean): string[] {
  if (x.to === "type") return ["--to", "type", ...(command ? [] : [`--project=${x.project}`]), `--type=${x.type}`];
  // The CLI keeps the project of the fresh pane unless it is cleared.
  return ["--to", "skipper", "--skipper", skipperArg(x.owner), ...(was === "type" && !command ? ["--project="] : [])];
}

/** The one flag that a changed text field sends. */
export function fieldFlags(f: Exclude<Field, "target">, v: string): string[] {
  if (f === "name") return [`--name=${v}`];
  if (f === "cron") return ["--cron", v];
  return [textFlag(v)];
}

function flagsOf(p: Page, f: Field, v: string): string[] {
  if (f !== "target") return fieldFlags(f, v);
  const was = saved(p, "target");
  return onHost(p, () => targetFlags(targetOf(p)!, was ? unpacked(was).to : null, !!p.s?.command));
}

/** Why the target cannot be saved, or null. */
const targetError = (p: Page): string | null => {
  const x = targetOf(p);
  return (x && onHost(p, () => targetFaults(x))[0]?.text) ?? null;
};

function redraw(p: Page) {
  pageGeneration++;
  if (view?.p === p) update(view);
  render("ledger");
}

// ── Saves ───────────────────────────────────────────────────────────────────

/** Saves the drafts of `fields`, one after the other. A new schedule keeps them until Create. */
function save(p: Page, fields: Field[]): Promise<void> {
  if (!p.s) return Promise.resolve();
  for (const f of fields) if (p.draft[f] !== undefined) p.queue.add(f);
  if (!p.saving && p.queue.size) {
    p.saving = drain(p).finally(() => {
      p.saving = null;
      redraw(p);
      // A field that came in with the last answer.
      if (p.queue.size) void save(p, [...p.queue]);
    });
  }
  return p.saving ?? Promise.resolve();
}

async function drain(p: Page) {
  for (const f of p.queue) {
    p.queue.delete(f);
    const typed = p.draft[f];
    if (typed === undefined || !p.s) continue;
    const v = f === "cron" ? typed.trim().replace(/\s+/g, " ") : f === "target" ? typed : typed.trim();
    if (v === saved(p, f).trim()) {
      delete p.draft[f];
      delete p.error[f];
      continue;
    }
    const bad = f === "name" ? nameError(v) : f === "target" ? targetError(p) : null;
    if (bad) {
      p.error[f] = bad;
      continue;
    }
    try {
      await editSchedule(p.s, flagsOf(p, f, v), p.on);
    } catch (e) {
      p.error[f] = e instanceof Error ? e.message : String(e);
      continue;
    }
    // A read that started before the save has the old text.
    p.read++;
    p.s = (pageRoute()?.entry === p.on?.entry && schedules.find((x) => x.uid === p.uid)) || p.s;
    if (f === "text") p.text = v;
    else p.sent[f] = { value: v, s: p.s };
    delete p.error[f];
    // The person typed on during the save: that draft stays for its own save.
    if (p.draft[f] === typed) delete p.draft[f];
  }
}

/** Saves what is open on this schedule. True: the Host has the task and its target as the page shows them. Run now waits for it. */
export async function settled(s: Schedule, on: HostRoute | null): Promise<boolean> {
  const p = pages.get(keyOf(s.uid, on));
  if (!p) return true;
  await save(p, FIELDS);
  return p.draft.text === undefined && p.draft.target === undefined;
}

/** The line of a save that failed, for the schedule's row in the list. */
export function unsaved(s: Schedule, on: HostRoute | null): string | null {
  const p = pages.get(keyOf(s.uid, on));
  const f = p && FIELDS.find((x) => p.error[x]);
  return f ? p.error[f]! : null;
}

/** The schedule is gone. */
export const forget = (s: Schedule, on: HostRoute | null) => void pages.delete(keyOf(s.uid, on));

/** Reads the task again. A draft on the page stays. */
function readText(p: Page) {
  const s = p.s;
  if (!s?.target) return;
  p.readFor = s;
  const mine = ++p.read;
  const done = (text: string | null, error?: string) => {
    if (mine !== p.read) return;
    if (text !== null) p.text = text;
    if (error && p.text === null) p.error.read = error;
    else delete p.error.read;
    redraw(p);
  };
  if (s.prompt === null) {
    // No draw from here: the page is in a draw already.
    p.text = "";
    delete p.error.read;
    return;
  }
  hostInvoke<string>("skipper_file", "schedule_prompt", { uid: s.uid }).then((x) => done(x), (e) => done(null, String(e)));
}

async function make(p: Page, opened: (uid: string | null) => void) {
  if (p.making) return;
  const name = value(p, "name").trim();
  const bad = nameError(name);
  if (bad) {
    p.error.name = bad;
    return redraw(p);
  }
  const fault = targetError(p);
  if (fault) {
    p.error.target = fault;
    return redraw(p);
  }
  p.making = true;
  delete p.error.name;
  redraw(p);
  try {
    await addSchedule({ name, cron: value(p, "cron"), target: targetFlags(targetOf(p)!, null, false), text: value(p, "text").trim() }, p.on);
  } catch (e) {
    p.making = false;
    p.error.name = e instanceof Error ? e.message : String(e);
    redraw(p);
    if (view?.p === p) focusName();
    return;
  }
  pages.delete(keyOf(NEW, p.on));
  const there = () => (pageRoute()?.entry === p.on?.entry ? schedules.find((x) => x.name === name) : undefined);
  // A newer read of the list can still be on its way.
  if (!there()) await loadSchedules();
  if (view?.p === p) opened(there()?.uid ?? null);
}

// ── The page ────────────────────────────────────────────────────────────────

interface PageCtl extends ScheduleCtl {
  back: () => void;
  /** Create is done: the page of the new schedule, or the list. */
  opened: (uid: string | null) => void;
  /** Who gets a new schedule's task before the person picks: the Skipper beside the panel. */
  owner: string;
}

/** The elements of the page on screen. They stay while it is open, so a refresh never takes a field away. */
interface View {
  p: Page;
  c: PageCtl;
  bar: HTMLElement;
  body: HTMLElement;
  name: HTMLTextAreaElement;
  text: HTMLTextAreaElement;
  /** What each part shows now: the same is not built again. */
  shows: Map<string, string>;
}
let view: View | null = null;

/** A text field as high as its text. The box draws the text once more, unseen, and that gives the height. */
function grow(cls: string, label: string): HTMLTextAreaElement {
  const box = h("div", `sp-grow ${cls}`);
  const el = h("textarea");
  el.rows = 1;
  el.spellcheck = false;
  el.setAttribute("aria-label", label);
  box.append(el);
  return el;
}

function setField(el: HTMLTextAreaElement, text: string) {
  const box = el.parentElement!;
  box.dataset.text = text;
  box.classList.toggle("empty", !text);
  // Text under the caret stays as it is: only a draft differs from it, and a draft came from here.
  if (el.value !== text && document.activeElement !== el) el.value = text;
}

/** Text is typed: it is a draft from now. */
function typed(v: View, f: "name" | "text", el: HTMLTextAreaElement) {
  v.p.draft[f] = el.value;
  setField(el, el.value);
  if (!v.p.s) update(v);
}

function build(p: Page, c: PageCtl): View {
  const bar = h("div", "sp-bar");
  const body = h("div", "sp");
  const name = grow("sp-name", t("schedules.colName"));
  name.placeholder = t("schedules.colName");
  const text = grow("sp-text", t("schedules.task"));
  const v: View = { p, c, bar, body, name, text, shows: new Map() };
  const back = button("sr-back", "", () => v.c.back());
  back.innerHTML = BACK;
  back.append(h("span", "", t("ledger.tabSchedules")));
  back.setAttribute("aria-label", t("schedules.back"));
  keepKeys(back);
  bar.append(back, h("span", "sp-acts"));

  name.addEventListener("input", () => {
    // A name has no spaces: one that is typed is a "-".
    const at = name.selectionStart;
    const next = name.value.replace(/^\s+/, "").replace(/\s+/g, "-");
    if (next !== name.value) {
      const cut = name.value.length - next.length;
      name.value = next;
      name.setSelectionRange(at - cut, at - cut);
    }
    typed(v, "name", name);
  });
  name.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || e.isComposing) return;
    e.preventDefault();
    void save(v.p, ["name"]);
  });
  text.addEventListener("input", () => typed(v, "text", text));
  for (const [el, f] of [[name, "name"], [text, "text"]] as const) {
    el.addEventListener("blur", () => {
      if (v.p.draft[f] !== undefined) void save(v.p, [f]);
      // A refresh that waited for the caret to leave.
      else setField(el, value(v.p, f));
    });
  }

  const top = h("div", "sp-top" + (p.s ? "" : " new"));
  const lines = h("div", "sp-lines");
  lines.append(name.parentElement!, part("nameError"), part("state"));
  top.append(part("face"), lines);
  body.append(top, part("when"), part("command"), part("owner"), part("task"));
  return v;

  function part(id: string) {
    const el = h("div");
    el.dataset.part = id;
    return el;
  }
}

/** Fills a part of the page when what it shows changed. The picker that had the keys keeps them. */
function fill(v: View, id: string, sig: unknown, parts: () => (Node | null)[]) {
  const now = JSON.stringify(sig);
  if (v.shows.get(id) === now) return;
  v.shows.set(id, now);
  const el = v.body.querySelector<HTMLElement>(`[data-part="${id}"]`)!;
  const held = el.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.pick : undefined;
  el.replaceChildren(...parts().filter((x): x is Node => !!x));
  setHidden(el, !el.childElementCount);
  if (held) focusPick(el, held);
}

const focusPick = (el: HTMLElement, id: string) => (el.querySelector<HTMLElement>(`[data-pick="${id}"]`) ?? el.querySelector<HTMLElement>(".pk"))?.focus();

const label = (text: string) => h("div", "sp-label", text);
function errorLine(text: string | undefined): HTMLElement | null {
  if (!text) return null;
  const e = h("div", "sc-err", text);
  e.setAttribute("role", "alert");
  return e;
}

/** A pick is a change of its own: the draft shows at once and saves at once. A target with a pick to go waits for it. */
function picked(v: View, f: "cron" | "target", next: string, id: string): Promise<void> {
  v.p.draft[f] = next;
  if (f === "target") delete v.p.error.target;
  v.shows.delete(id);
  update(v);
  const el = v.body.querySelector<HTMLElement>(`[data-part="${id}"]`)!;
  focusPick(el, v.body.dataset.pick ?? "");
  if (f === "cron" || !targetError(v.p)) void save(v.p, [f]);
  return Promise.resolve();
}

/** The other kind of target, with its last picks. A new fresh pane takes the project of the panel's filter. */
function changeKind(v: View, to: Target["to"]) {
  const { p, c } = v;
  const now = targetOf(p)!;
  if (now.to === to) return;
  p.kept[now.to] = packed(now);
  const was = saved(p, "target");
  const next =
    p.kept[to] ??
    (was && unpacked(was).to === to
      ? was
      : packed(to === "skipper" ? { to, owner: c.owner } : { to, project: S.projects.find((x) => x.name === c.owner)?.name ?? "", type: "" }));
  void picked(v, "target", next, "owner");
}

/** The cron line of a Custom schedule. It saves when the person leaves it. */
function cronField(v: View, cron: string): HTMLElement {
  const f = h("input", "sent-cron");
  f.type = "text";
  f.value = cron;
  f.spellcheck = false;
  f.setAttribute("aria-label", t("schedules.cron"));
  f.addEventListener("input", () => void (v.p.draft.cron = f.value));
  f.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.isComposing) f.blur();
  });
  f.addEventListener("blur", () => {
    if (v.p.draft.cron !== undefined) void save(v.p, ["cron"]);
  });
  return f;
}

function update(v: View) {
  const { p, c } = v;
  const s = p.s;
  v.body.inert = p.making;

  // The bar: Create on a new schedule, else its actions.
  const acts = s ? scheduleActs(s, p.on) : null;
  const ready = !!value(p, "name").trim() && !!value(p, "text").trim() && !p.making && !targetError(p);
  const sig = JSON.stringify([s?.uid, acts?.runNow, acts?.pause, ready, c.menuOf]);
  if (v.shows.get("bar") !== sig) {
    v.shows.set("bar", sig);
    const box = v.bar.querySelector<HTMLElement>(".sp-acts")!;
    const at = [...box.children].indexOf(document.activeElement as Element);
    box.replaceChildren();
    if (s && acts) {
      for (const x of [acts.runNow, acts.pause]) {
        const b = smallButton(x.label, () => v.c.act(v.p.s!, x.act));
        b.disabled = x.off;
        keepKeys(b);
        box.append(b);
      }
      box.append(moreButton(s, c, false));
    } else {
      const b = smallButton(t("schedules.create"), () => void make(p, v.c.opened), { go: true });
      b.disabled = !ready;
      box.append(b);
    }
    (box.children[at] as HTMLElement | undefined)?.focus();
  }

  const target = targetOf(p);
  const scope = target?.to === "skipper" && target.owner !== "grand" ? target.owner : null;
  // The face follows the pick at once.
  fill(v, "face", [target, s?.target, s?.project, s?.command], () => [
    target?.to === "skipper" ? skipperFace(scope, 48) : lead(target ? ({ ...s, target: "type", project: target.project, type: target.type } as Schedule) : s!),
  ]);
  setField(v.name, value(p, "name"));
  fill(v, "nameError", p.error.name, () => [errorLine(p.error.name)]);
  const state = s && stateLine(s);
  // A pick that is only missing shows in its picker. It is an error once a save or Run now needed it.
  const faults = [...new Set([...(target ? targetFaults(target).filter((x) => !x.missing).map((x) => x.text) : []), ...(p.error.target ? [p.error.target] : [])])];
  // What For shows already is not shown twice.
  const failed = s ? failure(s, { on: p.on }).filter((x) => x.textContent !== faults.join(" ")) : [];
  fill(v, "state", [state?.outerHTML, failed.map((x) => x.textContent)], () => [state, ...failed]);

  const cron = value(p, "cron");
  const custom = p.custom || fromCron(cron).kind === "custom";
  // A refresh never takes the cron line away while the person types it.
  if (!document.activeElement?.matches("#ledger .sent-cron")) fill(v, "when", [cron, custom, s?.when, p.error.cron], () => [
    label(t("schedules.when")),
    whenSentence(cron, {
      root: "#ledger",
      custom,
      cronField: () => cronField(v, cron),
      save: (next, own) => {
        p.custom = own;
        return picked(v, "cron", next, "when");
      },
    }),
    // The Host's words for its own cron line.
    custom && s && cron === saved(p, "cron") ? h("div", "sp-note", whenWords(cron, s.when)) : null,
    errorLine(p.error.cron),
  ]);

  // A command, with its time limit and what makes its agent step run.
  fill(v, "command", [s?.command, s?.gate, s?.timeout, s?.target], () => {
    if (!s?.command) return [];
    const gate = s.target ? t(`schedules.gate.${s.gate ?? "always"}` as MessageKey) : null;
    return [label(t("schedules.command")), h("div", "sp-code", s.command), h("div", "sp-note", [gate, t("schedules.seconds", { n: String(s.timeout ?? 600) })].filter(Boolean).join(" · "))];
  });

  fill(v, "owner", [s?.target, s?.pane, s?.project, s?.command, target, faults], () => {
    if (s && !s.target) return [];
    if (target)
      return [
        label(t("schedules.for")),
        forSentence(target, {
          mainName: skiffAgentName(),
          face: skipperFace(scope, 20),
          fixedProject: !!s?.command,
          fresh: !s?.command || !!s.project,
          kind: (to) => changeKind(v, to),
          pick: (next) => void picked(v, "target", packed(next), "owner"),
        }),
        ...faults.map(errorLine),
      ];
    const line = h("div", "sp-plain");
    line.append(...[tag(targetProject(s!)), h("span", "", targetText(s!))].filter((x): x is HTMLElement => !!x));
    return [label(t("schedules.for")), line];
  });

  // The task's field stays: only its label and its line are built.
  const task = v.body.querySelector<HTMLElement>('[data-part="task"]')!;
  if (!task.childElementCount) task.append(label(t("schedules.task")), v.text.parentElement!, h("div", "sc-err"));
  setHidden(task, !!s && !s.target);
  const unread = !!s && p.text === null;
  const error = p.error.read ?? p.error.text;
  // Never an empty field in place of a task that was not read: a save would replace it.
  setHidden(v.text.parentElement!, unread && p.draft.text === undefined);
  setField(v.text, value(p, "text"));
  const line = task.lastElementChild as HTMLElement;
  setHidden(line, !error);
  setText(line, error ?? "");
  if (error) line.setAttribute("role", "alert");
}

/** The page of `uid`, or null when the Host has no such schedule. Its elements stay the same from draw to draw. */
export function drawPage(uid: string, c: PageCtl): { bar: HTMLElement; body: HTMLElement; s: Schedule | null } | null {
  const kept = pages.get(keyOf(uid, c.on));
  // A list that could not be read says nothing about this schedule.
  const s = uid === NEW ? null : schedules.find((x) => x.uid === uid) ?? (scheduleError ? kept?.s ?? null : null);
  if (uid !== NEW && !s) return null;
  const p = pageOf(uid, c.on, s, c.owner);
  if (view?.p !== p) {
    leavePage();
    p.readFor = null;
    view = build(p, c);
  }
  view!.c = c;
  if (s && p.readFor !== s) readText(p);
  update(view!);
  return { bar: view!.bar, body: view!.body, s };
}

/** The page is off the screen: what the person typed saves. */
export function leavePage(keep?: string | null) {
  if (!view) return;
  // An unchanged editor under a cover keeps its draft and its field elements.
  if (keep && view.p === pages.get(keyOf(keep, pageRoute())) &&
      (keep === NEW || scheduleError || schedules.some(s => s.uid === keep))) return;
  const { p } = view;
  view = null;
  void save(p, FIELDS);
}

/** A new schedule's page takes the keys in its name. */
export const focusName = () => view?.name.focus();

/** The Ledger takes a key on the page. False: the key is not the field's own. */
export function fieldKey(e: KeyboardEvent): boolean {
  const el = e.target as HTMLElement;
  return el.matches("textarea, .sent-cron") && !!view?.body.contains(el) && (e.isComposing || (e.key !== "Escape" && e.key !== "Tab"));
}

// The picker in use, by its name: a pick builds its sentence again, and the same picker takes the keys.
document.addEventListener("click", (e) => {
  const pick = (e.target as Element).closest?.<HTMLElement>("#ledger .pk")?.dataset.pick;
  if (pick && view) view.body.dataset.pick = pick;
}, true);

// Another program can change the task's file while the window is in the back.
window.addEventListener("focus", () => {
  if (view?.p.s && view.p.on?.entry === pageRoute()?.entry) readText(view.p);
});
