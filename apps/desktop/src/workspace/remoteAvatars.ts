/**
 * The faces and colors picked in Avatar… for the Skippers of remote Hosts:
 * localStorage on this computer, as the pins are (skipperPins.ts). Nothing is
 * written on the remote Host. A choice is kept by the Host's hosts.toml id,
 * which a Host rename keeps, and the scope: a project's name or `fleet:<name>`.
 * This computer's own Skippers keep theirs in their folders (skipperFace.ts).
 */
import { parseAvatarColor } from "../appearance/skipperAvatar";
import { render } from "../app/renderRequest";

/** `color`: the picked color, or null for the theme's. */
export type Choice = { seed: number; color: string | null };

const KEY = "skiff.skippers.avatars";
const keyOf = (host: string, scope: string) => JSON.stringify([host, scope]);
const hostOf = (key: string): unknown => {
  try {
    return JSON.parse(key)?.[0];
  } catch {
    return undefined;
  }
};

const stored = load();

function load(): Map<string, Choice> {
  const out = new Map<string, Choice>();
  try {
    const all: unknown = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    for (const [key, v] of Object.entries(all ?? {})) {
      if (Number.isInteger(v?.seed) && v.seed > 0) out.set(key, { seed: v.seed, color: parseAvatarColor(v.color) });
    }
  } catch {
    /* start empty */
  }
  return out;
}

function changed() {
  try {
    localStorage.setItem(KEY, JSON.stringify(Object.fromEntries(stored)));
  } catch {
    /* the choices last for this run */
  }
  render("skipper-avatars");
}

export const remoteAvatar = (host: string, scope: string) => stored.get(keyOf(host, scope));

export function setRemoteAvatar(host: string, scope: string, choice: Choice) {
  stored.set(keyOf(host, scope), choice);
  changed();
}

/** A fleet took a new name on its Host: its Skipper's choice follows. */
export function renameRemoteAvatar(host: string | null, from: string, to: string) {
  const choice = host === null || from === to ? undefined : remoteAvatar(host, from);
  if (!choice) return;
  stored.delete(keyOf(host!, from));
  setRemoteAvatar(host!, to, choice);
}

/** The Hosts in Settings, after a read of the list: the choices of a removed Host go. */
export function pruneRemoteAvatars(hosts: readonly string[]) {
  const gone = [...stored.keys()].filter((key) => !hosts.some((h) => h === hostOf(key)));
  for (const key of gone) stored.delete(key);
  if (gone.length) changed();
}
