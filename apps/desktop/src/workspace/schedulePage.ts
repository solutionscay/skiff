/**
 * The page of one schedule, in the Ledger's Schedules tab, and the empty page
 * of a new one. A page to read first: the name, When, For and the whole task,
 * each changed where it stands. The runs come under it (ledgerSchedules.ts).
 *
 * What the person types or picks is a draft until the Host has it. The draft
 * is kept by schedule and Host, apart from the elements: a refresh, the way
 * back, another tab, a folded panel or another Host never loses it. A field
 * saves when the person leaves it, a pick saves at once, one call at a time.
 * A save sends only the field that changed, so the command, the gate and the
 * target from `skiff schedule` stay as they are. A failed save leaves the
 * draft in its field with the CLI's line under it, and it goes again the next
 * time the person leaves the field.
 *
 * A new schedule is only a draft: nothing goes to the Host before Create.
 */
import { hostInvoke } from "../app/hostCaps";
import { render } from "../app/renderRequest";
import { skiffAgentName } from "../app/skiffAgent";
import { skipperChoices, skipperPicker, whenSentence } from "../appearance/scheduleFields";
import { fromCron, whenWords } from "../appearance/whenSentence";
import { type MessageKey, t } from "../i18n";
import { pageRoute, type HostRoute } from "../platform/invoke";
import { smallButton } from "../ui/controls";
import { button, h, setHidden, setText } from "../ui/dom";
import { BACK, failure, keepKeys, lead, moreButton, stateLine, tag, targetText, type ScheduleCtl } from "./ledgerSchedules";
import { addSchedule, editSchedule, scheduleActs, textFlag } from "./scheduleActions";
import { loadSchedules, scheduleError, schedules, targetProject, type Schedule } from "./scheduleStore";
import { skipperFace } from "./skipperFace";

/** The page of a schedule that is not made yet. */
export const NEW = "new";

type Field = "name" | "cron" | "owner" | "text";
const FIELDS: Field[] = ["name", "cron", "owner", "text"];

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
}

const pages = new Map<string, Page>();
/** Moves with each change the panel shows. */
export let pageGeneration = 0;

const keyOf = (uid: string, on: HostRoute | null) => `${on?.entry ?? ""} ${uid}`;

function pageOf(uid: string, on: HostRoute | null, s: Schedule | null, owner: string): Page {
  const k = keyOf(uid, on);
  let p = pages.get(k);
  if (!p) pages.set(k, (p = { uid, on, s, draft: s ? {} : { name: "", cron: "0 9 * * *", owner, text: "" }, sent: {}, error: {}, text: null, read: 0, readFor: null, queue: new Set(), saving: null, making: false, custom: false }));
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
  return { name: s.name, cron: s.cron, owner: s.owner ?? "grand", text: p.text ?? "" }[f];
}

/** The value on the page. */
const value = (p: Page, f: Field): string => p.draft[f] ?? saved(p, f);

/** The rule of `skiff schedule` for a name. */
const NAME = /^[A-Za-z0-9][\w.-]{0,59}$/;
const nameError = (name: string) => (NAME.test(name) ? null : t("schedules.badName"));

const skipperArg = (scope: string) => skipperChoices(skiffAgentName()).find((x) => x.scope === scope)?.arg ?? scope;

/** The one flag that a changed field sends. */
export function fieldFlags(f: Field, v: string): string[] {
  if (f === "name") return [`--name=${v}`];
  if (f === "cron") return ["--cron", v];
  if (f === "owner") return ["--skipper", skipperArg(v)];
  return [textFlag(v)];
}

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
    const v = f === "cron" ? typed.trim().replace(/\s+/g, " ") : f === "owner" ? typed : typed.trim();
    if (v === saved(p, f).trim()) {
      delete p.draft[f];
      delete p.error[f];
      continue;
    }
    const bad = f === "name" ? nameError(v) : null;
    if (bad) {
      p.error[f] = bad;
      continue;
    }
    try {
      await editSchedule(p.s, fieldFlags(f, v), p.on);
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

/** Saves what is open on this schedule. True: the Host has the task and its Skipper as the page shows them. Run now waits for it. */
export async function settled(s: Schedule, on: HostRoute | null): Promise<boolean> {
  const p = pages.get(keyOf(s.uid, on));
  if (!p) return true;
  await save(p, FIELDS);
  return p.draft.text === undefined && p.draft.owner === undefined;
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
  p.making = true;
  delete p.error.name;
  redraw(p);
  try {
    await addSchedule({ name, cron: value(p, "cron"), skipper: skipperArg(value(p, "owner")), text: value(p, "text").trim() }, p.on);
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

/** A pick is a change of its own: the draft shows at once and saves at once. */
function picked(v: View, f: "cron" | "owner", next: string, id: string): Promise<void> {
  v.p.draft[f] = next;
  v.shows.delete(id);
  update(v);
  const el = v.body.querySelector<HTMLElement>(`[data-part="${id}"]`)!;
  focusPick(el, v.body.dataset.pick ?? "");
  void save(v.p, [f]);
  return Promise.resolve();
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
  const ready = !!value(p, "name").trim() && !!value(p, "text").trim() && !p.making;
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

  const owner = value(p, "owner");
  const scope = owner === "grand" ? null : owner;
  const toSkipper = !s || s.target === "skipper";
  // The face follows the pick at once.
  fill(v, "face", [toSkipper ? owner : null, s?.target, s?.type, s?.project, s?.command], () => [toSkipper ? skipperFace(scope, 48) : lead(s!)]);
  setField(v.name, value(p, "name"));
  fill(v, "nameError", p.error.name, () => [errorLine(p.error.name)]);
  const state = s && stateLine(s);
  const failed = s ? failure(s, { on: p.on }) : [];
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

  fill(v, "owner", [s?.target, s?.type, s?.pane, s?.project, owner, p.error.owner], () => {
    if (s && !s.target) return [];
    if (toSkipper) return [label(t("schedules.for")), skipperPicker(owner, skiffAgentName(), (x) => void picked(v, "owner", x.scope, "owner"), skipperFace(scope, 20)), errorLine(p.error.owner)];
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
