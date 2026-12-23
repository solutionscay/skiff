/** The mark for a session's state: skiff under way, anchor, bell, unread flag, or a finished flag. */
import { h } from "../ui/dom";
import { icon } from "../ui/icons";
import type { SessionInfo } from "../platform/types";
import { agentFailed } from "../workspace/model";
import { reportedFailed, statusNote } from "../workspace/programStatus";

// One still mark for each state. The shape tells the state, so a theme with one text color still reads.
/** Working: three quarters of a ring. */
export const SKIFF = '<path d="M12 3.5a8.5 8.5 0 1 0 8.5 8.5"></path>';
/** Waits for the person: the flag. Its pennant takes the theme's flag color. */
export const BELL = '<path d="M5 21.5V2.5"></path><path class="pennant" d="M5 3.5h15l-4 5 4 5H5z"></path>';
const OK = '<path d="M4.5 12.5l5 5L20 6.5"></path>';
/** A turn or a result nobody read yet: a solid dot. */
export const FLAG = '<circle class="solid" cx="12" cy="12" r="6.5"></circle>';
/** Failed: the one solid triangle. */
export const FAILED = '<path class="solid" d="M12 2.5l10.5 18.5h-21z"></path><path class="cut" d="M12 9.5v5"></path><path class="cut" d="M12 17.6v.1"></path>';

/** The working mark. It is still: a loop here costs a full window copy for each frame on WebKitGTK. */
export function workingIcon(): HTMLElement {
  const el = h("span", "busy");
  el.appendChild(icon(SKIFF));
  return el;
}

export function stateIcon(s: SessionInfo): HTMLElement {
  const el = markOf(s);
  // What the program reports: what it waits for, how its turn ended. Plain text.
  const note = statusNote(s);
  if (note) el.title = note;
  return el;
}

function markOf(s: SessionInfo): HTMLElement {
  const mark = (cls: string, paths: string) => {
    const el = h("span", cls);
    el.appendChild(icon(paths));
    return el;
  };
  // The agent ended with an error, and the pane is a shell now. Or the
  // program said its turn failed, and the pane is not read yet.
  if (agentFailed(s) || reportedFailed(s)) return mark("finished failed", FAILED);
  switch (s.state) {
    case "working":
      // A skiff under way: it rocks while the water runs past.
      return workingIcon();
    case "idle":
      // A turn or a command ended while you were away: the result is waiting to be read.
      if (s.unread) return mark("unread", FLAG);
      // Idle is the normal state: no mark.
      return h("span", "anchored");
    case "waiting":
      // The agent asks for approval, or a program rang the bell.
      return mark("belled", BELL);
    case "done":
      return s.exit_code && s.exit_code !== 0
        ? mark("finished failed", FAILED)
        : mark("finished", OK);
  }
}
