import { h } from "../ui/dom";
import { picker, smallButton, switchButton, textBox, type PickEntry } from "../ui/controls";
import { confirmAction, promptAction } from "../ui/confirm";
import { showError } from "../ui/alerts";
import type { AgentInfo } from "../platform/types";
import type { InstructionFile, SkiffAgentSettings, TaskType } from "../app/skiffAgent";
import { DEFAULT_NAME, mainName, skiffAgentChoice } from "../app/skiffAgent";
import { continueLine } from "../terminal/resume";
import { rowTable, sectionHead, type RowTableState } from "./rowTable";
import { t } from "../i18n";
import { badTaskTypeName, fileSize, modelError, modelFlag, TASK_TYPE_NAME } from "./taskTypes";
import { avatarFinish, avatarScopes, setAvatarDialog, setAvatarFinish, skipperFace } from "../workspace/skipperFace";
import { AVATAR_SWATCHES, FINISHES, parseFinish } from "./skipperAvatar";
import { scopeName } from "../workspace/model";
import type { SkipperRow } from "./settingsFiles";
import { refusal } from "./skipperRefusal";
import { hostStore, invoke } from "../platform/invoke";
import { ctxMenu } from "../ui/contextMenu";
import { rune } from "../ui/runes";
import { S, sessions } from "../app/state";
import { locale, sentences, tn } from "../i18n";
import { actionDialog } from "../ui/dialogParts";

/** A task type row as `set_skiff_agent` takes it. Null model: the agent's default. */
interface TaskEdit {
  type: string;
  agent: string;
  model: string | null;
}

/** One edit, as `set_skiff_agent` takes it. */
export type SkiffAgentEdit =
  | { key: "name" | "skipper_name" | "agent" | "model" | "project_agent" | "project_model"; value: string | null }
  | { key: "continue_on_restore"; value: boolean }
  | { key: "add_task" | "task"; value: TaskEdit }
  | { key: "rename_task"; value: { from: string; to: string } }
  | { key: "remove_task_checked"; value: TaskEdit }
  | { key: "cache_days"; value: number }
  | { key: "skippers_order"; value: string[] }
  /** One Skipper's own agent and model, by scope. Null agent: the row goes. */
  | { key: "skipper"; value: { scope: string; agent: string | null; model: string | null } };

/** What a Skipper's row does with its instruction file. */
interface InstructionActs {
  files: InstructionFile[];
  /** One error line under a row, by its file. */
  errors: Map<string, string>;
  /** False on a Host whose Skiff cannot send its files: the rows show, with no buttons. */
  editable: boolean;
  edit: (f: InstructionFile) => void;
  reset: (f: InstructionFile) => void;
}

/** Task types › Edit: opens a row's file. `errors`: one line under a row, by type. */
interface TypeFileActs {
  edit: (t: TaskType) => void;
  errors: Map<string, string>;
}

/** What the Skippers page does with its rows. */
interface SkippersPageActs {
  save: (e: SkiffAgentEdit) => void;
  /** Draws the page again after a face changes. */
  redraw: () => void;
  files: InstructionActs;
  /** The rows of `skipper_rows`, and a read of them and the files again. `rows` null: a Host without the cleanup. */
  cleanup?: { rows: SkipperRow[] | null | undefined; supported: boolean; reload: () => Promise<void> };
}

/** What the Task types page does with its rows. */
interface TaskTypesPageActs {
  current: () => boolean;
  saveTask: (e: SkiffAgentEdit) => Promise<string | null>;
  render: () => void;
  tasksTable: RowTableState;
  types: TypeFileActs;
}

/**
 * Settings › Appearance: the Finish of every face (plush, gummy or flat), an
 * app look kept in localStorage, then sample faces in it, in one row. It
 * changes every face at once. `seeds`: the strip's random faces, one per face;
 * the strip adds seeds as it needs more.
 */
export function finishRow(redraw: () => void, seeds: number[]): HTMLElement {
  const row = h("div", "set-row set-open set-agent on set-finish");
  row.append(
    h("span", "c-name", t("skipper.finish")),
    fieldCell(picker({
      label: t("skipper.finish"),
      value: avatarFinish(),
      entries: () => FINISHES.map((f) => ({ value: f, label: t(`skipper.finish.${f}`) })),
      pick: (v) => {
        setAvatarFinish(parseFinish(v));
        redraw();
      },
    })),
    finishSamples(seeds),
  );
  return row;
}

/**
 * The sample strip: the Admiral, then random crew faces, in the finish, at
 * one row's size. As many faces as fit the strip's width, on one line; a resize
 * or a zoom adds or drops faces. Each crew face wears another avatar swatch,
 * in an order the first seed shuffles.
 */
const SAMPLE_PX = 28;
function finishSamples(seeds: number[]): HTMLElement {
  const strip = h("div", "set-finish-faces");
  const admiral = skipperFace(null, SAMPLE_PX);
  strip.append(admiral);
  const fill = () => {
    if (!strip.isConnected) return seen.disconnect();
    const css = getComputedStyle(strip);
    const face = admiral.getBoundingClientRect().width;
    const gap = parseFloat(css.columnGap) || 0;
    const room = strip.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight);
    if (!face) return;
    const crew = Math.max(0, Math.floor((room + gap) / (face + gap)) - 1);
    while (seeds.length < Math.max(crew, 1)) seeds.push(1 + Math.floor(Math.random() * 0xffffff));
    const order = shuffled([...AVATAR_SWATCHES], seeds[0]);
    while (strip.children.length > crew + 1) strip.lastElementChild!.remove();
    for (let i = strip.children.length - 1; i < crew; i++) {
      strip.append(skipperFace("", SAMPLE_PX, seeds[i], order[i % order.length]));
    }
  };
  // The strip for its width, the Admiral for the zoom.
  const seen = new ResizeObserver(fill);
  seen.observe(strip);
  seen.observe(admiral);
  return strip;
}

/** `colors` without repeats, in an order that `seed` picks. */
function shuffled(colors: string[], seed: number): string[] {
  const out = [...new Set(colors.map((c) => c.toLowerCase()))];
  let x = seed | 0 || 1;
  for (let i = out.length - 1; i > 0; i--) {
    x ^= x << 13; x ^= x >>> 17; x ^= x << 5;
    const j = (x >>> 0) % (i + 1);
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

/** A cell a control fills. */
function fieldCell(el: HTMLElement): HTMLElement {
  const c = h("span", "c-field");
  c.append(el);
  return c;
}

/** The agents to pick from, after `first` (value "") when given. */
function agentEntries(choices: AgentInfo[], first: string | null): PickEntry[] {
  const list = choices.map((a) => ({ value: a.id, label: a.custom ? t("skipper.custom", { id: a.id }) : a.id }));
  return first === null ? list : [{ value: "", label: first }, ...list];
}

/**
 * The model of a row: one word in a field. Empty is the agent's default. An
 * agent with no model flag shows "in the command" in place of the field.
 */
function modelCell(agent: AgentInfo | undefined, model: string | null, label: string, save: (v: string | null) => void): HTMLElement {
  if (!modelFlag(agent)) return h("span", "c-dim", agent ? t("skipper.inCommand") : "");
  return fieldCell(textBox({
    label,
    value: model ?? "",
    placeholder: t("skipper.agentDefault"),
    mono: true,
    save: (v) => {
      const bad = modelError(v);
      if (bad) return void showError(bad);
      save(v || null);
    },
  }));
}

/** The STATUS cell: a square and the word. */
function fileState(f: InstructionFile): HTMLElement {
  const cls = f.status === "none" ? " none" : f.status === "template" ? " tpl" : "";
  const cell = h("span", "c-state" + cls);
  cell.append(h("span", "sq"), t(f.status === "none" ? "skipper.status.none" : f.status === "template" ? "skipper.status.template" : "skipper.status.edited"));
  if (f.status === "edited-template-changed") cell.append(h("span", "dim", t("skipper.status.templateChanged")));
  return cell;
}

/** The Instructions cell: the file's state. A hover shows the file. */
function fileCell(f: InstructionFile | undefined): HTMLElement {
  const cell = h("span", "c-file");
  if (!f) return cell;
  cell.title = f.file;
  cell.append(fileState(f));
  return cell;
}

/** Edit and Reset… of one file. Reset… shows on an edited file only. */
function fileActs(f: InstructionFile | undefined, acts: InstructionActs): HTMLElement {
  const box = h("span", "c-acts");
  if (!f || !acts.editable) return box;
  box.append(smallButton(t("skipper.edit"), () => acts.edit(f), { label: t("skipper.editFile", { file: f.file }) }));
  if (f.status.startsWith("edited")) box.append(smallButton(t("skipper.reset"), () => acts.reset(f), { label: t("skipper.resetFile", { file: f.file }) }));
  return box;
}

/** One error row under the row it is about. */
function errorLine(why: string): HTMLElement {
  const meta = h("div", "set-error", why);
  meta.setAttribute("role", "alert");
  return meta;
}

/**
 * Settings › Skippers: one table, one row for each Skipper: its face, name,
 * agent, model and instructions. The Admiral first, then the row all project
 * and fleet Skippers take their agent and model from, then each of them, in
 * tree order. A row with its own agent (`[skiff_agent.skippers]`) shows it
 * bright; a row with none shows the all row's agent and model dim.
 */
export function skippersPage(set: SkiffAgentSettings, agents: AgentInfo[], a: SkippersPageActs): HTMLElement {
  // Enabled agents and the user's own. A custom agent is on when the user added it.
  const choices = agents.filter((x) => x.enabled || x.custom);
  const chosen = skiffAgentChoice(agents, set.agent) ?? undefined;
  const main = mainName(set.name);
  const word = set.skipper_name || "Skipper";
  const fileOf = (scope: string | null) =>
    a.files.files.find((f) => (scope === null ? f.scope.kind === "skipper" : f.scope.kind !== "skipper" && f.scope.kind !== "type" && (f.scope.kind === "fleet" ? `fleet:${f.scope.name}` : f.scope.name) === scope));
  const errorsOf = (f: InstructionFile | undefined) => {
    const why = f && a.files.errors.get(f.file);
    return why ? [errorLine(why)] : [];
  };

  const table = h("div", "g-skip");
  table.setAttribute("role", "table");
  table.setAttribute("aria-label", t("settings.tab.skippers"));
  const cols = h("div", "set-row set-cols");
  cols.append(h("span", "", t("skipper.colSkipper")), h("span", "", t("settings.agents.colAgent")), h("span", "", t("tasks.colModel")), h("span", "", t("tasks.colInstructions")), h("span"));
  table.append(cols);

  const who = (face: HTMLElement, rest: HTMLElement) => {
    const c = h("span", "c-who");
    c.append(face, rest);
    return c;
  };

  // The Admiral.
  const adminFile = fileOf(null);
  const admiral = h("div", "set-row set-agent on");
  admiral.append(
    who(skipperFace(null, 28), textBox({ label: t("skipper.nameAria"), value: set.name ?? "", placeholder: DEFAULT_NAME, name: true, save: (v) => a.save({ key: "name", value: v || null }) })),
    fieldCell(picker({
      label: t("skipper.agentOf", { name: main }),
      value: chosen?.id ?? "",
      shows: chosen ? undefined : t("skipper.noAgentOnShort"),
      disabled: !choices.length,
      entries: () => agentEntries(choices, null),
      pick: (v) => a.save({ key: "agent", value: v }),
    })),
    modelCell(chosen, set.model, t("skipper.modelOf", { name: main }), (v) => a.save({ key: "model", value: v })),
    fileCell(adminFile),
    fileActs(adminFile, a.files),
  );
  table.append(admiral, ...errorsOf(adminFile));

  // Continue on restore: the Admiral's. The line it runs, and the switch. A custom agent has no line: off.
  const line = chosen ? continueLine(chosen.id, chosen.command) : null;
  const on = !!line && set.continue_on_restore;
  const cont = h("div", "set-row set-agent set-cont" + (on ? " on" : "") + (line ? "" : " missing"));
  cont.append(
    h("span", "c-who-sub", t("skipper.continue")),
    h("span", "c-line mono", line ?? (chosen ? t("skipper.noContinue", { id: chosen.id }) : t("skipper.noAgentOn"))),
    switchButton({ label: t(on ? "skipper.continueOn" : "skipper.continueOff"), on, disabled: !line, toggle: () => a.save({ key: "continue_on_restore", value: !on }) }),
  );
  table.append(cont);

  const list = a.cleanup?.rows;
  const pending = a.cleanup && list === undefined;
  let fallback: string[] = [];
  if (!pending && !list) {
    fallback = a.files.files.flatMap((f) => (f.scope.kind === "fleet" ? [`fleet:${f.scope.name}`] : f.scope.kind === "project" ? [f.scope.name] : []));
    if (!fallback.length) fallback = avatarScopes().filter((s) => s);
  }
  const band = sectionHead(t("skipper.projectSkippers"), undefined, pending ? undefined : String(list?.length ?? fallback.length));
  table.append(band);
  const own = choices.find((x) => x.id === set.project_agent);
  const shared = own ?? chosen;
  const sharedRow = h("div", "set-row set-agent on");
  sharedRow.append(
    who(h("span", "c-kind-all", t("skipper.all")), textBox({ label: t("skipper.skipperNameAria"), value: set.skipper_name ?? "", placeholder: "Skipper", name: true, save: (v) => a.save({ key: "skipper_name", value: v || null }) })),
    fieldCell(picker({
      label: t("skipper.projectAgent"),
      value: own?.id ?? "",
      entries: () => agentEntries(choices, t("skipper.sameAs", { name: main })),
      pick: (v) => a.save({ key: "project_agent", value: v || null }),
    })),
    modelCell(shared, set.project_model, t("skipper.projectModel"), (v) => a.save({ key: "project_model", value: v })),
    h("span", "c-file"),
    h("span", "c-acts"),
  );
  table.append(sharedRow);

  /** One Skipper's row: its face and name, agent, model, instructions and actions. `extra` comes before the instructions cell. */
  const skipperRow = (scope: string, f: InstructionFile | undefined, extra: HTMLElement[], files: InstructionActs, mark: [string, string] | null = null): HTMLElement[] => {
    const name = skipperLabel(scope, word);
    const face = skipperFace(scope, 28);
    const label = h("span", "c-who-name", name);
    const title = t("skipper.avatarTitle", { name });
    const cell = h("button", "c-who" + (mark ? " gone" : ""));
    cell.type = "button";
    cell.title = title;
    cell.setAttribute("aria-label", title);
    cell.append(face, label);
    // The mark of a gone or closed project, and its short word for a narrow page.
    if (mark) {
      const g = h("span", "c-gone");
      g.append(h("span", "long", mark[0]), h("span", "short", mark[1]));
      cell.append(g);
    }
    cell.addEventListener("click", () => setAvatarDialog(scope, name, a.redraw));
    const r = h("div", "set-row set-agent on");
    r.dataset.scope = scope;
    r.append(cell, ...ownAgentCells(scope, name, set, choices, agents, shared, a.save), ...extra, fileCell(f), fileActs(f, files));
    return [r, ...errorsOf(f)];
  };

  if (list || (pending && a.cleanup?.supported)) {
    table.classList.add("with-used");
    cols.children[3].before(h("span", "", t("skipper.colLastUsed")));
    const admiralRuns = [...sessions.values()].some((x) => x.coordinator && x.state !== "done");
    admiral.children[3].before(usedCell(admiralRuns ? t("skipper.running") : ""));
    sharedRow.children[3].before(h("span"));
  }
  if (!list) {
    if (pending) table.append(h("div", "set-note", t("resume.loading")));
    for (const scope of fallback) table.append(...skipperRow(scope, fileOf(scope), [], a.files));
    return table;
  }
  addSkipperButton(band, list, a);
  cleanupRows(table, list, a, word, skipperRow, (r) => fileOf(r.scope) ?? fileOfRow(r));
  return table;
}

/** A Last used cell. */
function usedCell(text: string, dim = false): HTMLElement {
  return h("span", "c-used" + (dim ? " dim" : ""), text);
}

/** "Yesterday", "15 days ago", "5 weeks ago", "3 months ago". Today: "Today". */
function lastUsed(ms: number | null | undefined, now = Date.now()): string {
  if (!ms) return "—";
  const d = Math.max(0, Math.floor((now - ms) / 86_400_000));
  if (d === 0) return t("skipper.usedToday");
  if (d === 1) return t("skipper.usedYesterday");
  if (d < 30) return tn("skipper.usedDays", d, { count: d.toLocaleString(locale()) });
  if (d < 60) return tn("skipper.usedWeeks", Math.round(d / 7), { count: Math.round(d / 7).toLocaleString(locale()) });
  const m = Math.round(d / 30);
  return tn("skipper.usedMonths", m, { count: m.toLocaleString(locale()) });
}

/** The instruction file of a row the files list does not have: a closed or gone project's Skipper. */
function fileOfRow(r: SkipperRow): InstructionFile {
  const fleet = r.scope.startsWith("fleet:");
  return { scope: { kind: fleet ? "fleet" : "project", name: fleet ? r.scope.slice(6) : r.scope }, file: r.file, status: r.status, modified: null, size: null } as InstructionFile;
}

/** "The Skipper of NAME" for a project or fleet scope. `word`: the user's name for a Skipper. */
function skipperLabel(scope: string, word: string): string {
  return t(scope.startsWith("fleet:") ? "skipper.avatarFleet" : "skipper.avatarProject", { scope: scopeName(scope), skipper: word });
}

/** The Skippers page's own state: the fold, the last Remove's line and its refusals. */
let cleanup: { open: boolean; line: string | null; errors: string[] };
hostStore(() => ({ open: false, line: null, errors: [] }), (state) => { cleanup = state; });

/** A Skipper can go: it does not run and has no open work. The Host checks again when it removes. */
const removable = (r: SkipperRow) => !r.running && !r.open_work;

/** The Skippers the bulk Remove takes at `age`: not used for 30, 60 or 90 days, or with their project gone. */
function bulkPick(list: SkipperRow[], age: string, now = Date.now()): SkipperRow[] {
  return list.filter((r) => removable(r) && (age === "gone" ? r.project === "gone" : !!r.last_used && now - r.last_used >= Number(age) * 86_400_000));
}

/** The age of the last bulk Remove: the next one opens on it. */
let lastAge = "60";

/** A focus that leaves the scroll where it is. */
const still: FocusOptions = { preventScroll: true };

/** The keys go to `key`'s button on the page, else to the Not running band. The page does not scroll. */
function focusKey(key: string) {
  const at = (k: string) => document.querySelector<HTMLElement>(`.g-skip [data-key="${CSS.escape(k)}"]`);
  (at(key) ?? at("sk-fold"))?.focus(still);
}

/**
 * Remove: the setups of `scopes` on the Host. The line says how many went, and
 * each refusal has its own line. The page keeps its scroll.
 */
async function removeSetups(scopes: string[], a: SkippersPageActs) {
  cleanup.errors = [];
  cleanup.line = null;
  try {
    const out = await invoke<{ scope: string; error?: string | null }[]>("remove_skippers", { scopes });
    const done = out.filter((x) => !x.error).length;
    cleanup.line = tn("skipper.removed", done, { count: done.toLocaleString(locale()) });
    cleanup.errors = out.filter((x) => x.error).map((x) => refusal(x.scope, x.error!));
  } catch (e) {
    cleanup.errors = [String(e)];
  }
  await a.cleanup?.reload();
  const main = document.querySelector<HTMLElement>(".set-main");
  const top = main?.scrollTop ?? 0;
  a.redraw();
  const next = document.querySelector<HTMLElement>(".set-main");
  if (next) next.scrollTop = top;
}

/** Remove… on one row: the dialog names the Skipper and what goes. Cancel or Esc gives the keys back to the button. */
function askRemoveOne(r: SkipperRow, word: string, a: SkippersPageActs) {
  const key = `sk-remove:${r.scope}`;
  const says = [t("skipper.removeSays"), ...(r.status === "edited" ? [t("skipper.removeEdited")] : [])];
  actionDialog({
    title: t("skipper.removeTitle", { name: skipperLabel(r.scope, word) }),
    face: skipperFace(r.scope, 32),
    body: sentences(says),
    action: t("skipper.removeAction"),
    tone: "danger",
    submit: () => removeSetups([r.scope], a),
    onClose: () => focusKey(key),
  });
}

/**
 * Remove… on the band: the age picker, the count and a line for each Skipper
 * that goes. The action is off at zero. The dialog counts again on Remove.
 */
function askRemoveMany(idle: SkipperRow[], word: string, a: SkippersPageActs) {
  let age = lastAge;
  const count = h("span", "sk-remove-count");
  const pickRow = h("div", "sk-remove-age");
  const list = h("div", "confirm-skippers sk-remove-list");
  const warn = h("div", "confirm-body");
  const draw = () => {
    const goes = bulkPick(idle, age);
    const edited = goes.filter((r) => r.status === "edited").length;
    count.textContent = tn("skipper.count", goes.length, { count: goes.length.toLocaleString(locale()) });
    list.replaceChildren(...goes.map((r) => {
      const row = h("div", "confirm-skipper");
      row.append(skipperFace(r.scope, 20), h("span", "", skipperLabel(r.scope, word)));
      return row;
    }));
    list.hidden = !goes.length;
    warn.textContent = sentences([t("skipper.removeManySays"), ...(edited ? [tn("skipper.editedLost", edited, { count: edited.toLocaleString(locale()) })] : [])]);
    warn.hidden = !goes.length;
    act.disabled = !goes.length;
  };
  const pick = () => picker({
    label: t("skipper.removeAge"),
    value: age,
    entries: () => ["30", "60", "90"].map((d) => ({ value: d, label: t("skipper.notUsedFor", { count: d }) })).concat([{ value: "gone", label: t("skipper.projectGone") }]),
    pick: (v) => {
      age = lastAge = v;
      const next = pick();
      pickRow.firstElementChild!.replaceWith(next);
      next.focus();
      draw();
    },
  });
  const first = pick();
  pickRow.append(first, count);
  const dialog = actionDialog({
    title: t("skipper.removeManyTitle"),
    content: [pickRow, list, warn],
    action: t("skipper.removeAction"),
    tone: "danger",
    focus: first,
    submit: () => {
      const goes = bulkPick(idle, age);
      if (goes.length) return removeSetups(goes.map((r) => r.scope), a);
    },
    onClose: () => focusKey("sk-remove-many"),
  });
  const act = dialog.act;
  draw();
}

/**
 * The running Skippers in the order of the page, then one Not running
 * group, folded at first, newest first. A row that can go has Remove; the
 * band has Remove… for many at once, by age or with the project gone.
 */
function cleanupRows(
  table: HTMLElement,
  list: SkipperRow[],
  a: SkippersPageActs,
  word: string,
  skipperRow: (scope: string, f: InstructionFile | undefined, extra: HTMLElement[], files: InstructionActs, mark?: [string, string] | null) => HTMLElement[],
  fileFor: (r: SkipperRow) => InstructionFile,
) {
  const redraw = a.redraw;
  for (const r of list.filter((x) => x.running)) table.append(...skipperRow(r.scope, fileFor(r), [usedCell(t("skipper.running"))], a.files));
  const idle = list.filter((x) => !x.running).sort((x, y) => (y.last_used ?? 0) - (x.last_used ?? 0));
  if (!idle.length) return;
  const open = cleanup.open;
  const band = h("div", "set-band sk-fold");
  const fold = h("button", "sk-fold-btn");
  fold.type = "button";
  fold.dataset.key = "sk-fold";
  fold.setAttribute("aria-expanded", String(open));
  fold.append(h("span", "set-band-title", t("skipper.notRunning")), h("span", "set-band-count", String(idle.length)));
  const toggle = () => {
    cleanup.open = !cleanup.open;
    redraw();
  };
  fold.addEventListener("click", toggle);
  band.append(fold);
  if (open && idle.some(removable)) {
    const b = smallButton(t("skipper.removeMany"), () => askRemoveMany(idle, word, a), { danger: true });
    b.dataset.key = "sk-remove-many";
    band.append(b);
  }
  const chev = h("button", "sk-chev" + (open ? " open" : ""));
  chev.type = "button";
  chev.tabIndex = -1;
  chev.setAttribute("aria-hidden", "true");
  chev.innerHTML = '<svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path d="M6 4l4 4-4 4" fill="none" stroke="currentColor" stroke-width="1.5"/></svg>';
  chev.addEventListener("click", toggle);
  band.append(chev);
  table.append(band);
  if (!open) return;
  for (const r of idle) {
    const f = fileFor(r);
    const mark: [string, string] | null = r.project === "gone" ? [t("skipper.projectRemoved"), t("skipper.removedShort")] : r.project === "closed" ? [t("skipper.projectClosed"), t("skipper.closedShort")] : null;
    // A gone project's file has no template: no Edit and no Reset….
    const files = r.project === "gone" ? { ...a.files, editable: false } : a.files;
    // A Skipper with no file and no session yet never started: Never. One whose dates are not known: —.
    const used = !r.last_used && r.status === "none" ? t("skipper.usedNever") : lastUsed(r.last_used);
    const [row, ...rest] = skipperRow(r.scope, f, [usedCell(used, !!r.last_used && Date.now() - r.last_used > 60 * 86_400_000)], files, mark);
    const end = row.querySelector<HTMLElement>(".c-acts")!;
    if (removable(r)) {
      const b = smallButton(t("skipper.remove"), () => askRemoveOne(r, word, a), { icon: rune("tools-trash-2"), label: t("skipper.removeOf", { name: scopeName(r.scope) }) });
      b.dataset.key = `sk-remove:${r.scope}`;
      end.append(b);
    } else end.append(h("span", "sk-gap"));
    table.append(row, ...rest);
  }
  if (cleanup.line || cleanup.errors.length) {
    const line = h("div", "set-hint", cleanup.line ?? "");
    line.setAttribute("role", "status");
    if (cleanup.line) line.dataset.kind = "added";
    table.append(line, ...cleanup.errors.map(errorLine));
  }
}

/** Add Skipper…: a menu of the open projects and fleets whose Skipper has no row. A pick gives it its own agent row. */
function addSkipperButton(band: HTMLElement, list: SkipperRow[], a: SkippersPageActs) {
  const have = new Set(list.map((r) => r.scope));
  const open = S.projects.filter((p) => !p.error);
  const fleets = [...new Set(open.flatMap((p) => (p.fleet ? [`fleet:${p.fleet}`] : [])))];
  const free = [...fleets, ...open.map((p) => p.name)].filter((s) => !have.has(s));
  if (!free.length) return;
  const b = smallButton(t("skipper.add"), () => {
    const r = b.getBoundingClientRect();
    ctxMenu.open(r.left, r.bottom, t("skipper.add"), free.map((scope) => ({
      label: t(scope.startsWith("fleet:") ? "skipper.avatarFleet" : "skipper.avatarProject", { scope: scopeName(scope), skipper: "Skipper" }),
      run: () => void (async () => {
        try {
          await invoke("add_skipper", { scope });
          cleanup.open = true;
          cleanup.errors = [];
          cleanup.line = null;
        } catch (e) {
          cleanup.errors = [String(e)];
        }
        await a.cleanup?.reload();
        a.redraw();
      })(),
    })), () => b.focus(), { filter: free.length > 12 });
  });
  b.dataset.key = "sk-add";
  band.append(b);
}


/**
 * A project or fleet Skipper's Agent and Model cells. With a row of its own,
 * both show it bright. With none, both show the all row's choice dim, and a
 * model typed there makes a row with the all row's agent. "Same as all" in
 * the picker takes the row out.
 */
function ownAgentCells(
  scope: string,
  name: string,
  set: SkiffAgentSettings,
  choices: AgentInfo[],
  agents: AgentInfo[],
  shared: AgentInfo | undefined,
  save: (e: SkiffAgentEdit) => void,
): HTMLElement[] {
  const own = set.skippers?.[scope];
  const ownAgent = own ? choices.find((x) => x.id === own.agent) : undefined;
  const put = (agent: string | null, model: string | null) => save({ key: "skipper", value: { scope, agent, model } });
  // An agent that is off or gone still shows, so the picker shows the truth. The Skipper starts the all row's.
  const shows = !own ? shared?.id ?? "" : ownAgent ? undefined : t(agents.some((x) => x.id === own.agent) ? "tasks.agentOff" : "tasks.agentGone", { id: own.agent });
  const pick = fieldCell(picker({
    label: t("skipper.agentOf", { name }),
    value: own?.agent ?? "",
    shows,
    quiet: !own,
    disabled: !choices.length,
    entries: () => agentEntries(choices, t("skipper.sameAsAll")),
    // A new agent starts with its default model.
    pick: (v) => put(v || null, null),
  }));
  const modelLabel = t("skipper.modelOf", { name });
  if (own) return [pick, modelCell(ownAgent, own.model, modelLabel, (v) => put(own.agent, v))];
  if (!modelFlag(shared)) return [pick, h("span", "c-dim", shared ? t("skipper.inCommand") : "")];
  return [pick, fieldCell(textBox({
    label: modelLabel,
    value: "",
    placeholder: set.project_model ?? t("skipper.agentDefault"),
    mono: true,
    save: (v) => {
      const bad = modelError(v);
      if (bad) return void showError(bad);
      if (v && shared) put(shared.id, v);
    },
  }))];
}

/** Settings › Task types › Add task type…: asks for the name. The new row starts the Admiral's agent. */
export function addTaskButton(set: SkiffAgentSettings, agents: AgentInfo[], a: TaskTypesPageActs): HTMLElement {
  const choices = agents.filter((x) => x.enabled || x.custom);
  const chosen = skiffAgentChoice(agents, set.agent) ?? undefined;
  return smallButton(t("skipper.addTask"), () => {
    if (!choices.length) return void showError(t("skipper.noAgentOn"));
    promptAction({
      title: t("skipper.addTask"),
      placeholder: t("table.taskType.newName"),
      action: t("settings.names.addAction"),
      submit: async (name) => {
        if (!TASK_TYPE_NAME.test(name)) throw badTaskTypeName();
        const err = await a.saveTask({ key: "add_task", value: { type: name, agent: chosen?.id ?? choices[0].id, model: null } });
        if (err) throw err;
        a.render();
      },
    });
  }, { go: true });
}

/** Settings › Task types: one row for each task type. */
export function taskTable(set: SkiffAgentSettings, agents: AgentInfo[], a: TaskTypesPageActs): HTMLElement {
  const choices = agents.filter((x) => x.enabled || x.custom);
  const byId = (id: string) => agents.find((x) => x.id === id);
  const row = (task: TaskType, change: Partial<TaskEdit>): TaskEdit => ({ type: task.type, agent: task.agent, model: task.model, ...change });
  const table = rowTable<TaskType>(
    {
      grid: "g-tasks",
      labelledBy: "set-h-tasks",
      rows: set.tasks ?? [],
      id: (task) => task.type,
      rowClass: () => "set-agent on",
      cols: [
        { key: "type", head: t("tasks.colType"), name: t("tasks.type"), kind: "key", get: (task) => task.type, check: (v) => (TASK_TYPE_NAME.test(v) ? null : badTaskTypeName()) },
        {
          key: "agent",
          head: t("settings.agents.colAgent"),
          name: t("tasks.agent"),
          kind: "select",
          empty: t("skipper.noAgentOnShort"),
          options: (task) => {
            const list: [string, string][] = choices.map((x) => [x.id, x.custom ? t("skipper.custom", { id: x.id }) : x.id]);
            // A row keeps an agent that is off or gone, so the picker shows the truth.
            if (!choices.some((x) => x.id === task.agent)) list.unshift([task.agent, t(byId(task.agent) ? "tasks.agentOff" : "tasks.agentGone", { id: task.agent })]);
            return list;
          },
          get: (task) => task.agent,
        },
        {
          key: "model",
          head: t("tasks.colModel"),
          name: t("tasks.model"),
          kind: "text",
          mono: true,
          placeholder: () => t("skipper.agentDefault"),
          get: (task) => task.model ?? "",
          // A custom agent sets its model itself. A gone agent has none.
          note: (task) => {
            const x = byId(task.agent);
            return modelFlag(x) ? null : x ? t("tasks.setByAgent") : "";
          },
          check: modelError,
        },
        {
          key: "instructions",
          head: t("tasks.colInstructions"),
          name: t("tasks.instructions"),
          kind: "lead",
          draw: (task) => {
            const none = task.instructions == null;
            const state = h("span", "c-state" + (none ? " none" : ""));
            state.append(h("span", "sq"), none ? t("tasks.none") : fileSize(task.instructions!));
            return state;
          },
        },
      ],
      status: (task) => smallButton(t("skipper.edit"), () => a.types.edit(task), { label: t("tasks.editInstructions", { type: task.type }) }),
      edit: (task, key, v) => {
        if (key === "type") return a.saveTask({ key: "rename_task", value: { from: task.type, to: v } });
        // A new agent with no model flag drops the model: skiff-core saves none.
        return a.saveTask({ key: "task", value: row(task, key === "agent" ? { agent: v } : { model: v || null }) });
      },
      remove: async (task) => {
        const expected = row(task, { model: task.saved_model ?? task.model });
        const name = expected.type;
        if (!await confirmAction({
          title: t("tasks.removeTitle", { name }),
          body: t("tasks.removeBody", { name }),
          action: t("table.remove"),
          focus: "cancel",
        })) return;
        if (!a.current()) return;
        const now = set.tasks.find((r) => r.type === name);
        if (!now || now.agent !== expected.agent || (now.saved_model ?? now.model) !== expected.model) {
          return t("tasks.changed", { name });
        }
        return a.saveTask({ key: "remove_task_checked", value: expected });
      },
    },
    a.tasksTable,
    a.render,
  );
  // One 40px error row under the row it is about.
  for (const [type, why] of a.types.errors) {
    table.querySelector<HTMLElement>(`.set-row[data-id="${CSS.escape(type)}"]`)?.after(errorLine(why));
  }
  return table;
}

/**
 * Settings › Disk use › Folder: the path and Move…. Show in file manager
 * is on the folder's row in the tree under it.
 * A 40px error row under it says why only when the folder is not usable. The
 * path is a read-only text field, so it selects and copies as any field does,
 * with the keys and the field's own right-click menu. Only Move… changes the
 * folder. `move` is null when the Host cannot move it.
 */
export function folderRows(set: SkiffAgentSettings, move: (() => void) | null): HTMLElement[] {
  const row = h("div", "set-row set-open set-agent set-folder on");
  const path = h("input", "ctl-field mono set-path");
  path.type = "text";
  path.readOnly = true;
  path.spellcheck = false;
  path.value = set.configured;
  path.title = set.configured;
  path.setAttribute("aria-label", t("skipper.folderAria"));
  const acts = h("span", "c-acts");
  if (move) acts.append(smallButton(t("skipper.move"), move));
  row.append(h("span", "c-name", t("skipper.folder")), fieldCell(path), acts);
  const why =
    set.folder_status === "other"
      ? t("skipper.folderOther")
      : set.folder_status === "refused" || set.folder_status === "missing"
        ? (set.folder_error ?? t("skipper.refused"))
        : null;
  if (!why) return [row];
  const meta = errorLine(why);
  meta.id = "set-folder-why";
  path.setAttribute("aria-invalid", "true");
  path.setAttribute("aria-describedby", meta.id);
  return [row, meta];
}
