/**
 * The one close of a session: each close action in the app ends here, from
 * the tree, the Skippers list, a pane, a key, the palette, a group, a project
 * or Settings. A Skipper that the person closes also loses its pin, a done one
 * too (Remove from list). A session that ends in any other way keeps its pin:
 * the agent exits, skiffd or the app restarts, a Host disconnects, a Skipper
 * restarts or is taken over.
 */
import { liveSkipperBesides, markedScope } from "../app/skiffAgent";
import { hostInvoke } from "../app/hostCaps";
import { sessions } from "../app/state";
import { pageRoute } from "../platform/invoke";
import { unpin, type Pin } from "./skipperPins";

/**
 * The pin of a Skipper session on the bound Host, else null. Admiral's scope
 * is null. An old or retiring session whose scope has a live successor has
 * no pin to take: the pin is the successor's.
 */
function pinOf(id: string): Pin | null {
  const s = sessions.get(id);
  const scope = s ? markedScope(s) : null;
  if (!scope || liveSkipperBesides(scope, id)) return null;
  return { host: pageRoute()?.endpoint ?? null, scope: scope === "grand" ? null : scope };
}

/** Ends the session on the bound Host. Its pin goes only when the end succeeds. */
export async function closeSession(id: string): Promise<void> {
  // Read now: after the end, the session is no longer in the list.
  const pin = pinOf(id);
  await hostInvoke("session_lifecycle", "kill_session", { session: id });
  if (pin) unpin(pin);
}
