/**
 * The pickers of a schedule's page: the When sentence, and who gets the task.
 * A picker shows its value as text, and a click opens the app menu.
 */
import { skipperWord } from "../app/skiffAgent";
import { type MessageKey, t } from "../i18n";
import { S } from "../app/state";
import { ctxMenu } from "../ui/contextMenu";
import { h } from "../ui/dom";
import type { MenuEntry } from "../ui/menu";
import { fleetSkipperName } from "../workspace/ledgerSchedules";
import { skipperFace } from "../workspace/skipperFace";
import { treeSections } from "../workspace/tree";
import { ALL_DAYS, every, fromCron, HOURS, hhmm, MINUTES, MON_FRI, toCron, WEEK, weekOf, withEvery, type When } from "./whenSentence";

/** The menu of a picker. A menu that closes with no pick gives the keys back to the picker. */
function openPick(b: HTMLElement, label: string, entries: MenuEntry[]) {
  const r = b.getBoundingClientRect();
  b.classList.add("open");
  ctxMenu.open(r.left, r.bottom, label, entries, () => {
    b.classList.remove("open");
    b.focus();
    // The menu gives the keys to the terminal as it closes: the picker takes them after that.
    queueMicrotask(() => b.focus());
  });
}

/** A picker in a sentence: a soft button with its value. A click opens the app menu. */
function pk(id: string, label: string, shows: string, entries: () => MenuEntry[], o: { mono?: boolean; glyph?: HTMLElement } = {}): HTMLButtonElement {
  const b = h("button", "pk" + (o.mono ? " mono" : "")) as HTMLButtonElement;
  b.type = "button";
  b.dataset.pick = id;
  b.append(...(o.glyph ? [o.glyph] : []), shows);
  b.setAttribute("aria-label", `${label}: ${shows}`);
  b.setAttribute("aria-haspopup", "menu");
  b.addEventListener("click", () => openPick(b, label, entries()));
  return b;
}

/** A menu line with a check on the value in use. */
const choice = (label: string, on: boolean, run: () => void, hint?: string): MenuEntry => ({ label, run, hint, ...(on ? { icon: "indicators-check" } : {}) });

const word = (text: string, cls = "sent-w") => h("span", cls, text);

const EVERY_LABEL = (v: string): string => {
  const n = /^(\d+)([mh])$/.exec(v);
  if (n) return t(n[2] === "m" ? "schedules.everyMin" : "schedules.everyHour", { n: n[1] });
  return t(`schedules.every.${v}` as MessageKey);
};

/** The days menu: a click checks or clears a day, and the menu opens again in place once the Host has the change. */
function daysEntries(root: string, days: number, set: (d: number) => Promise<void>): MenuEntry[] {
  const reopen = () => document.querySelector<HTMLButtonElement>(`${root} .pk[data-pick="days"]`)?.click();
  const flip = (d: number) => () => {
    const next = days ^ d;
    // A week keeps one day at least.
    if (next) void set(next).then(() => requestAnimationFrame(reopen));
    else requestAnimationFrame(reopen);
  };
  return [
    ...WEEK.map(([n, name]) => choice(name, !!(days & (1 << n)), flip(1 << n))),
    { sep: true },
    choice(t("schedules.monFri"), days === MON_FRI, () => void set(MON_FRI)),
    choice(t("schedules.everyDay"), days === ALL_DAYS, () => void set(ALL_DAYS)),
  ];
}

type At = [number, number];

interface WhenOptions {
  /** The screen, as a selector: the days menu opens again in it. */
  root: string;
  /** The person picked Custom: the cron line shows, also one that a sentence could say. */
  custom: boolean;
  /** The field of a cron line. */
  cronField: () => HTMLElement;
  save: (cron: string, custom: boolean) => Promise<void>;
}

/** The When sentence. `save` stores a new cron line. */
export function whenSentence(cron: string, o: WhenOptions): HTMLElement {
  const w: When = o.custom ? { kind: "custom", cron } : fromCron(cron);
  const sent = h("div", "sent");
  const put = (next: When) => o.save(toCron(next), next.kind === "custom");
  const time = (at: At, set: (at: At) => When) => timePick(at, (next) => void put(set(next)));
  const firstEntries = (): MenuEntry[] => {
    const now = every(w);
    const item = (v: string) => choice(EVERY_LABEL(v), now === v, () => put(withEvery(w, v)));
    return [
      ...["day", "weekday", "week", "month"].map(item),
      { sep: true },
      ...MINUTES.map((m) => item(`${m}m`)),
      ...HOURS.map((x) => item(`${x}h`)),
      { sep: true },
      item("custom"),
    ];
  };
  const first = pk("every", t("schedules.when"), EVERY_LABEL(every(w)), firstEntries);
  if (w.kind === "custom") {
    sent.append(first, o.cronField());
    return sent;
  }
  sent.append(word(t("schedules.everyWord")), first);
  if (w.kind === "day" || w.kind === "weekday") sent.append(word(t("schedules.at")), time(w.at, (at) => ({ ...w, at })));
  if (w.kind === "week") {
    const days = pk("days", t("schedules.days"), weekWords(w.days), () => daysEntries(o.root, w.days, (d) => put(weekOf(d, w.at))));
    sent.append(word(t("schedules.on")), days, word(t("schedules.at")), time(w.at, (at) => ({ ...w, at })));
  }
  if (w.kind === "month") {
    const day = pk("day", t("schedules.dayOfMonth"), String(w.day), () => Array.from({ length: 28 }, (_, i) => choice(String(i + 1), w.day === i + 1, () => put({ ...w, day: i + 1 }))), { mono: true });
    sent.append(word(t("schedules.onDay")), day, word(t("schedules.at")), time(w.at, (at) => ({ ...w, at })));
  }
  if (w.kind === "interval") {
    const hour = (n: number) => hhmm([n, 0]);
    const all = (): MenuEntry => choice(t("schedules.allDay"), !w.window, () => put({ ...w, window: null }));
    if (!w.window) {
      sent.append(pk("window", t("schedules.window"), t("schedules.allDay"), () => [all(), { sep: true }, ...Array.from({ length: 24 }, (_, n) => choice(t("schedules.fromHour", { at: hour(n) }), false, () => put({ ...w, window: [n, Math.min(n + 9, 24)] })))]));
    } else {
      const [a, z] = w.window;
      sent.append(
        word(t("schedules.from")),
        pk("from", t("schedules.from"), hour(a), () => [all(), { sep: true }, ...Array.from({ length: z }, (_, n) => choice(hour(n), n === a, () => put({ ...w, window: [n, z] })))], { mono: true }),
        word(t("schedules.to")),
        pk("to", t("schedules.to"), hour(z), () => Array.from({ length: 24 - a }, (_, i) => a + 1 + i).map((n) => choice(hour(n), n === z, () => put({ ...w, window: [a, n] }))), { mono: true }),
      );
    }
    const days = pk("days", t("schedules.days"), weekWords(w.days), () => daysEntries(o.root, w.days, (d) => put({ ...w, days: d })));
    sent.append(word(t("schedules.on")), days);
  }
  return sent;
}

/** A time to pick: the hour, then the minute in steps of five. */
function timePick(at: At, set: (at: At) => void): HTMLElement {
  const label = t("schedules.time");
  const minutes = (hour: number) => {
    const list = Array.from({ length: 12 }, (_, i) => i * 5);
    // A time from `skiff schedule` can be between two steps.
    if (hour === at[0] && at[1] % 5) list.push(at[1]);
    return list.sort((a, b) => a - b).map((m) => choice(hhmm([hour, m]), hour === at[0] && m === at[1], () => set([hour, m])));
  };
  const b: HTMLButtonElement = pk("time", label, hhmm(at), () => Array.from({ length: 24 }, (_, n) => choice(hhmm([n, 0]), n === at[0], () => openPick(b, label, minutes(n)))));
  return b;
}

/** `Mon, Thu`, `Mon–Fri`, `Mon–Sun`. */
function weekWords(days: number): string {
  if (days === ALL_DAYS) return t("schedules.monSun");
  if (days === MON_FRI) return t("schedules.monFri");
  return WEEK.filter(([n]) => days & (1 << n)).map(([, s]) => s).join(", ");
}

/** Who gets a schedule's task: a Skipper by its owner key, or a new session of a task type in a project. "" in either: not picked yet. */
export type Target = { to: "skipper"; owner: string } | { to: "type"; project: string; type: string };

interface ForOptions {
  mainName: string;
  /** The current Skipper's face. */
  face?: HTMLElement;
  /** A command runs in the schedule's project, so that project stays. */
  fixedProject: boolean;
  /** The schedule can go to a fresh pane. */
  fresh: boolean;
  /** The other kind of target. */
  kind: (to: Target["to"]) => void;
  pick: (next: Target) => void;
}

/** The For sentence: Skipper or Fresh pane, then the pickers of that kind. */
export function forSentence(now: Target, o: ForOptions): HTMLElement {
  const sent = h("div", "sent");
  const kinds = (): MenuEntry[] => [
    choice(t("schedules.skipperScope"), now.to === "skipper", () => o.kind("skipper")),
    { ...choice(t("schedules.freshPane"), now.to === "type", () => o.kind("type")), disabled: !o.fresh && now.to !== "type" },
  ];
  sent.append(pk("to", t("schedules.for"), t(now.to === "skipper" ? "schedules.skipperScope" : "schedules.freshPane"), kinds));
  if (now.to === "skipper") {
    sent.append(skipperPick(now.owner, o.mainName, (x) => o.pick({ to: "skipper", owner: x.scope }), o.face));
    return sent;
  }
  const list = (items: MenuEntry[], none: string): MenuEntry[] => (items.length ? items : [{ label: none, disabled: true }]);
  const projects = () => list(S.projects.map((p) => choice(p.name, p.name === now.project, () => o.pick({ ...now, project: p.name }))), t("schedules.noProjects"));
  // A type with an error starts nothing.
  const types = () => list((S.skiffAgent?.tasks ?? []).filter((x) => !x.error).map((x) => choice(x.type, x.type === now.type, () => o.pick({ ...now, type: x.type }))), t("schedules.noTypes"));
  // A narrow panel breaks the line between the parts, not between a word and its picker.
  const pair = (label: string, value: HTMLElement) => {
    const el = h("span", "sent-pair");
    el.append(word(label), value);
    return el;
  };
  sent.append(
    pair(t("schedules.project"), o.fixedProject ? word(now.project, "sent-v") : pk("project", t("schedules.project"), now.project || t("schedules.chooseProject"), projects)),
    pair(t("schedules.taskType"), pk("type", t("schedules.taskType"), now.type || t("schedules.chooseType"), types)),
  );
  return sent;
}

/** What keeps a target from its run. `missing`: the person did not pick it yet. A list that was not read says nothing. */
export function targetFaults(x: Target): { text: string; missing: boolean }[] {
  if (x.to === "skipper") return [];
  const out: { text: string; missing: boolean }[] = [];
  if (!x.project) out.push({ text: t("schedules.chooseProject"), missing: true });
  else if (S.dataState === "ready" && ![...S.projects, ...S.closedProjects].some((p) => p.name === x.project)) out.push({ text: t("schedules.projectGone", { name: x.project }), missing: false });
  if (!x.type) out.push({ text: t("schedules.chooseType"), missing: true });
  else if (S.skiffAgent) {
    const type = S.skiffAgent.tasks.find((y) => y.type === x.type);
    if (!type) out.push({ text: t("schedules.typeGone", { name: x.type }), missing: false });
    else if (type.error) out.push({ text: type.error, missing: false });
  }
  return out;
}

/** The Skipper picker: one list of every Skipper, running or not. Fire starts it. */
function skipperPick(o: string, mainName: string, pick: (x: SkipperChoice) => void, face?: HTMLElement): HTMLElement {
  const skippers = skipperChoices(mainName);
  const shows = skippers.find((x) => x.scope === o)?.name ?? skipperName(mainName, o);
  // The face takes the check's place: the current Skipper gets the bar.
  const item = (x: SkipperChoice): MenuEntry => ({ label: x.name, current: x.scope === o, glyph: skipperFace(x.scope === "grand" ? null : x.scope, 16), run: () => pick(x) });
  const groups = [skippers.filter((x) => x.scope === "grand"), skippers.filter((x) => x.scope.startsWith("fleet:")), skippers.filter((x) => x.scope !== "grand" && !x.scope.startsWith("fleet:"))].filter((g) => g.length);
  return pk("owner", t("schedules.skipperScope"), shows, () => groups.flatMap((g, i): MenuEntry[] => [...(i ? [{ sep: true as const }] : []), ...g.map(item)]), { glyph: face });
}

/** A Skipper the agent step can go to. `scope`: the owner key the ledger keeps. `arg`: what `--skipper` takes. */
export interface SkipperChoice {
  scope: string;
  arg: string;
  name: string;
}

/**
 * The Skippers in tree order: Admiral, each fleet's Skipper, then the
 * Skipper of each project in no fleet. A project in a fleet is not listed:
 * its fleet's Skipper takes its work.
 */
export function skipperChoices(mainName: string): SkipperChoice[] {
  const sections = treeSections();
  const fleets = new Set(sections.flatMap((x) => (x.fleet ? [x.fleet] : [])));
  return [
    { scope: "grand", arg: "grand", name: mainName },
    ...sections.flatMap((x) => (x.fleet ? [{ scope: `fleet:${x.fleet}`, arg: `fleet:${x.fleet}`, name: fleetSkipperName(x.fleet) }] : [])),
    // A project that shares a fleet's name needs the prefix.
    ...(sections.find((x) => !x.fleet)?.projects ?? []).map((p) => ({ scope: p.name, arg: fleets.has(p.name) ? `project:${p.name}` : p.name, name: `${p.name} ${skipperWord()}` })),
  ];
}

/** An owner key as the Agent sentence names it. */
function skipperName(mainName: string, scope: string): string {
  if (scope === "grand") return mainName;
  return scope.startsWith("fleet:") ? fleetSkipperName(scope.slice(6)) : `${scope} ${skipperWord()}`;
}

