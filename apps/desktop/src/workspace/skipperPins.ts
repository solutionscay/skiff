/**
 * The pins of the Skippers list: localStorage on this computer, in their own
 * order. A new pin goes last, and a drag moves it. A pin is a Host entry and a scope. The entry is `null` for
 * this computer, else the hosts.toml id, which a Host rename keeps. The scope
 * is `null` for Admiral, else a project's name or `fleet:<name>`. A pin
 * outlives a session that ends by itself: an agent exit, a restart of skiffd
 * or the app, a Host that disconnects, a Skipper restart or takeover. When the
 * person closes the Skipper's session in the app, its pin goes too
 * (sessionClose.ts). Only the Skippers list reads them: the tree does not.
 */
import { render } from "../app/renderRequest";
import { storedSet } from "../app/stored";

export type Pin = { host: string | null; scope: string | null };

const stored = storedSet("skiff.skippers.pins");

/** The pin as stored, and the row key of a pinned Skipper with no session. */
export const pinKey = (pin: Pin) => JSON.stringify([pin.host, pin.scope]);

const text = (v: unknown): v is string | null => v === null || typeof v === "string";

function parse(key: string): Pin | null {
  try {
    const v: unknown = JSON.parse(key);
    return Array.isArray(v) && v.length === 2 && text(v[0]) && text(v[1]) ? { host: v[0], scope: v[1] } : null;
  } catch {
    return null;
  }
}

/** Every pin, in order. */
export const pins = (): Pin[] => [...stored].flatMap((key) => parse(key) ?? []);

export const isPinned = (pin: Pin) => stored.has(pinKey(pin));

/** Pin goes last. Unpin puts the Skipper back in its Host's list, in its old place. */
export function togglePin(pin: Pin) {
  if (!stored.delete(pinKey(pin))) stored.add(pinKey(pin));
  render("skipper-pins");
}

/** The person closed the Skipper's session: its pin goes. */
export function unpin(pin: Pin) {
  if (stored.delete(pinKey(pin))) render("skipper-pins");
}

/** Stores the pins in this order. */
function store(keys: string[]) {
  for (const key of [...stored]) stored.delete(key);
  for (const key of keys) stored.add(key);
  render("skipper-pins");
}

/** A drop in the Pinned section: the pin `moving` goes next to `anchor`. Both are `pinKey`s. */
export function movePin(moving: string, anchor: string, side: "before" | "after") {
  const keys = [...stored].filter((key) => key !== moving);
  const at = keys.indexOf(anchor);
  if (at < 0 || !stored.has(moving)) return;
  keys.splice(at + (side === "after" ? 1 : 0), 0, moving);
  store(keys);
}

/** A fleet took a new name on its Host: its pin follows, in the same place. */
export function renamePin(host: string | null, from: string, to: string) {
  const old = pinKey({ host, scope: from });
  if (!stored.has(old) || from === to) return;
  const next = pinKey({ host, scope: to });
  store([...stored].filter((key) => key !== next).map((key) => (key === old ? next : key)));
}

/** The Hosts in Settings, after a read of the list: a pin of a removed Host goes. */
export function prunePins(hosts: readonly string[]) {
  const gone = pins().filter((p) => p.host !== null && !hosts.includes(p.host));
  for (const p of gone) stored.delete(pinKey(p));
  if (gone.length) render("skipper-pins");
}
