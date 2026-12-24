/**
 * The faces of Admiral and the Skippers on the Crew view. They live in a
 * layer of their own over the connectors, so a line ends under a face. A face
 * shows its state with its own motion only: it blinks and turns as it does
 * everywhere; waiting, it holds a turn toward the task it waits on; done, its
 * eyes shut and it stays still. Reduced motion stops the loops.
 */
import type { SessionInfo } from "../../platform/types";
import { h } from "../../ui/dom";
import { faceSig, skipperFace } from "../skipperFace";
import type * as G from "../missionLayout";

const scopeOf = (s: SessionInfo) => (s.coordinator ? null : (s.skipper ?? ""));

export function createFaces(key: (id: string) => string) {
  const faceLayer = h("div", "mission-faces");
  const faces = new Map<string, { el: HTMLElement; sig: string }>();

  /** Puts each face at its place, in its state. `look`: the side a waiting face turns to. `cls`: `dim` and `lit`, as its card has them. */
  function placeFaces(placed: G.Placed, sess: Map<string, SessionInfo>, look: (id: string) => 1 | -1, cls: (id: string) => string) {
    for (const [id, at] of placed.faces) {
      const s = sess.get(id);
      if (!s) continue;
      const sig = JSON.stringify([faceSig(scopeOf(s)), at.w]);
      let f = faces.get(id);
      if (!f || f.sig !== sig) {
        f?.el.remove();
        const el = h("div", "mission-face");
        el.dataset.id = key(id);
        el.appendChild(skipperFace(scopeOf(s), at.w));
        f = { el, sig };
        faces.set(id, f);
        faceLayer.appendChild(el);
      }
      f.el.className = `mission-face st-${s.state} ${cls(id)}`;
      f.el.style.left = `${at.x}px`;
      f.el.style.top = `${at.y}px`;
      f.el.style.setProperty("--look", String(look(id)));
    }
    for (const [id, f] of faces) {
      if (placed.faces.has(id) && sess.has(id)) continue;
      f.el.remove();
      faces.delete(id);
    }
  }
  return { faceLayer, placeFaces };
}
