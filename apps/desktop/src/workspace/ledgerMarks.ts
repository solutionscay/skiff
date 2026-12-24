/** The mark at the start of a Ledger row: the app's state icons, or a Skipper's face. All stand in one 20px column. */
import { BELL, FAILED, FLAG, OK, workingIcon } from "../appearance/stateIcon";
import { S } from "../app/state";
import { h } from "../ui/dom";
import { icon } from "../ui/icons";
import { scopeFleet } from "./model";
import { skipperFace } from "./skipperFace";

/** `done`: the result waits to be read. `closed`: settled work. `none`: not started, a hollow dot. */
export type Mark = "working" | "needs" | "done" | "closed" | "failed" | "none";

const PATHS: Partial<Record<Mark, string>> = { needs: BELL, done: FLAG, closed: OK, failed: FAILED };

/** The mark column with `el` in it. */
export function markSlot(el: HTMLElement | SVGElement, cls = ""): HTMLElement {
  const slot = h("span", "lg-mark" + cls);
  slot.append(el);
  return slot;
}

export function stateMark(m: Mark): HTMLElement {
  const paths = PATHS[m];
  return markSlot(m === "working" ? workingIcon() : paths ? icon(paths) : h("span", "lg-dot"), ` m-${m}`);
}

/** The scope has a Skipper of its own: a fleet, or a project the app knows. */
export const hasFace = (scope: string) => scopeFleet(scope) !== null || S.projects.some((p) => p.name === scope);

/** The face of the Skipper a hand-off went to. */
export const faceMark = (scope: string): HTMLElement => markSlot(skipperFace(scope, 20));
