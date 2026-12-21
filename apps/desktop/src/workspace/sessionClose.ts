/**
 * The one close of a session: each close action in the app ends here, from
 * the tree, the Skippers list, a pane, a key, the palette, a group, a project
 * or Settings. A Skipper that the person closes also loses its pin. A session
 * that ends in any other way keeps its pin: the agent exits, skiffd or the
 * app restarts, a Host disconnects, a Skipper restarts or is taken over.
 */
import { coordinatorOf } from "../app/skiffAgent";
import { hostInvoke } from "../app/hostCaps";
import { pageRoute } from "../platform/invoke";
import { unpin, type Pin } from "./skipperPins";

/** The pin of a Skipper session on the bound Host, else null. Admiral's scope is null. */
function pinOf(id: string): Pin | null {
  const scope = coordinatorOf(id);
  if (!scope) return null;
  return { host: pageRoute()?.endpoint ?? null, scope: scope === "grand" ? null : scope };
}

/** Ends the session on the bound Host. Its pin goes only when the end succeeds. */
export async function closeSession(id: string): Promise<void> {
  // Read now: after the end, the session is no longer in the list.
  const pin = pinOf(id);
  await hostInvoke("session_lifecycle", "kill_session", { session: id });
  if (pin) unpin(pin);
}
