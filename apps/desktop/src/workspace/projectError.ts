/** The project error mark (#327): one alert glyph at the end of the project
 *  row. Its tooltip is the only detail: the plain message for the error's
 *  kind, and the folder, the command or git's own text. */
import type { Project, ProjectErrorKind } from "../platform/types";
import { h } from "../ui/dom";
import { rune } from "../ui/runes";
import { t } from "../i18n";
import { isMac } from "../app/keys";
import { hostName, isRemote } from "../app/hosts";

const KINDS: readonly ProjectErrorKind[] = ["missing", "not_folder", "denied", "untrusted", "no_git", "git"];

/** The error's kind. An older Host sends none, and an unknown one is new: both read as `git`. */
export function errorKind(p: Project): ProjectErrorKind {
  return p.error_kind && KINDS.includes(p.error_kind) ? p.error_kind : "git";
}

/** `path` as one shell word. */
function shellWord(path: string): string {
  return /^[\w@%+=:,./-]+$/.test(path) ? path : `'${path.replaceAll("'", `'\\''`)}'`;
}

/** The command that makes git trust the project's folder. Skiff shows it and never runs it. */
export function trustCommand(p: Project): string {
  return `git config --global --add safe.directory ${shellWord(p.path)}`;
}

/** The plain message for the project's error: what is wrong and its fix. */
export function errorLine(p: Project): string {
  const host = hostName();
  switch (errorKind(p)) {
    case "missing": return t("projectError.missing");
    case "not_folder": return t("projectError.notFolder");
    case "denied": return !isRemote() && isMac ? t("projectError.deniedMac") : t("projectError.denied", { host });
    case "untrusted": return t("projectError.untrusted");
    case "no_git": return t("projectError.noGit", { host });
    case "git": return t("projectError.git");
  }
}

/** The tooltip: the message, then the folder, the command to run, or git's own text. */
export function errorHint(p: Project): string {
  const kind = errorKind(p);
  const detail = kind === "missing" || kind === "not_folder" ? p.path : kind === "untrusted" ? trustCommand(p) : (p.error ?? "");
  return detail ? `${errorLine(p)}\n\n${detail}` : errorLine(p);
}

/** The mark on the project row. It is not a button: a click on the row folds it as before. */
export function errorMark(p: Project): HTMLElement {
  const mark = h("span", "project-alert");
  mark.dataset.errorKind = errorKind(p);
  mark.title = errorHint(p);
  mark.setAttribute("role", "img");
  mark.setAttribute("aria-label", errorLine(p));
  mark.appendChild(rune("indicators-triangle-alert", 14));
  return mark;
}
