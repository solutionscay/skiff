import type { AgentInfo, SessionInfo } from "../platform/types";
import { ink } from "./appTheme";
import { ownTheme, signatureColor } from "./themes";
import { basename } from "../workspace/model";
import { svg } from "../ui/icons";

type AgentKind = "claude" | "codex" | "gemini" | "grok" | "opencode" | "hermes" | "pi" | "shell" | "other";

const BY_PROGRAM: Record<string, AgentKind> = {
  claude: "claude",
  codex: "codex",
  gemini: "gemini",
  agy: "gemini",
  grok: "grok",
  opencode: "opencode",
  hermes: "hermes",
  pi: "pi",
};
const SHELLS = new Set(["bash", "zsh", "fish", "sh", "dash", "nu", "elvish", "xonsh", "ksh", "tcsh"]);

function knownProgram(value: string | null | undefined): AgentKind | undefined {
  if (!value) return undefined;
  // Agent titles can start with a status glyph, for example "✳ Claude Code".
  // Find a known program word instead of assuming the first title word is it.
  for (const word of value.toLowerCase().split(/[^a-z0-9]+/)) {
    const kind = BY_PROGRAM[word];
    if (kind) return kind;
  }
}

/**
 * Use the foreground program when the daemon can read it. Older daemons
 * fall back to the terminal title, launch label and original command.
 */
export function agentKind(s: SessionInfo): AgentKind {
  if (s.foreground_program) {
    const prog = basename(s.foreground_program).toLowerCase();
    return BY_PROGRAM[prog] ?? (SHELLS.has(prog) ? "shell" : "other");
  }
  const titled = knownProgram(s.title);
  if (titled) return titled;
  const labeled = knownProgram(s.label);
  if (labeled) return labeled;
  const prog = basename(s.command).toLowerCase();
  if (BY_PROGRAM[prog]) return BY_PROGRAM[prog];
  if (s.role === "shell" || SHELLS.has(prog)) return "shell";
  return "other";
}

// Plain glyphs in a 16px box. Not vendor logos: a shape and a color per agent.
const GLYPHS: Record<AgentKind, string> = {
  claude:
    '<g stroke="#d97757" stroke-width="2" stroke-linecap="round"><path d="M8 1.5v13M1.5 8h13M3.4 3.4l9.2 9.2M12.6 3.4l-9.2 9.2"/></g>',
  codex:
    '<path d="M8 1.5l5.6 3.25v6.5L8 14.5l-5.6-3.25v-6.5z" fill="none" stroke="#10a37f" stroke-width="1.8" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.8" fill="#10a37f"/>',
  gemini:
    '<path d="M8 1c.6 4.4 2.6 6.4 7 7-4.4.6-6.4 2.6-7 7-.6-4.4-2.6-6.4-7-7 4.4-.6 6.4-2.6 7-7z" fill="#8ab4f8"/>',
  grok:
    '<circle cx="8" cy="8" r="5.8" fill="none" stroke="#e6e8eb" stroke-width="1.8"/><path d="M3.2 12.8L12.8 3.2" stroke="#e6e8eb" stroke-width="1.8" stroke-linecap="round"/>',
  opencode:
    '<path d="M5.5 2.5H2.5v11h3M10.5 2.5h3v11h-3" fill="none" stroke="#e0c07e" stroke-width="1.8" stroke-linecap="square"/>',
  hermes:
    '<path d="M8 1.5v13M3 3.5c1.5 1.5 3.5 1.5 5 0 1.5 1.5 3.5 1.5 5 0" fill="none" stroke="#c3a6ff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>',
  pi:
    '<path d="M2 4h12M5.5 4v9.5M10.5 4v7.5c0 1.2.6 2 2 2" fill="none" stroke="#7cc7b8" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>',
  shell:
    '<path d="M2.5 4l4 4-4 4M8 12.5h5.5" fill="none" stroke="#9aa3ae" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>',
  other:
    '<rect x="2" y="3" width="12" height="10" fill="none" stroke="#9aa3ae" stroke-width="1.6"/><path d="M4.5 6.5l2 1.5-2 1.5" fill="none" stroke="#9aa3ae" stroke-width="1.4"/>',
};

/**
 * A session with a terminal theme of its own draws its glyph in the theme's
 * signature color. It follows the session, so it holds inside any group.
 */
export function agentIcon(s: SessionInfo, size = 14): HTMLSpanElement {
  const t = ownTheme(s);
  return iconOf(agentKind(s), size, t ? ink(signatureColor(t)) : undefined);
}

/** The known agent a program names, as the log keeps it ("claude", "/usr/bin/codex --x"). `null`: none. */
export function agentProgram(program: string | null | undefined): AgentKind | null {
  const prog = basename((program ?? "").trim().split(/\s+/)[0] ?? "").toLowerCase();
  return BY_PROGRAM[prog] ?? null;
}

/** The icon of a program the log names, for a session that is gone. */
export function programIcon(program: string | null | undefined, size = 14): HTMLSpanElement {
  const prog = basename((program ?? "").trim().split(/\s+/)[0] ?? "").toLowerCase();
  return iconOf(BY_PROGRAM[prog] ?? (SHELLS.has(prog) ? "shell" : "other"), size);
}

/** The icon a new session of this agent gets. `null` is a plain shell. */
export function launchIcon(a: AgentInfo | null, size = 14): HTMLSpanElement {
  if (!a) return iconOf("shell", size);
  const prog = basename(a.command.trim().split(/\s+/)[0] ?? "");
  return iconOf(BY_PROGRAM[a.id] ?? BY_PROGRAM[prog] ?? "other", size);
}

/** The glyph in a span, its colors inked for the app theme, or all of them `color`. */
function iconOf(kind: AgentKind, size: number, color?: string): HTMLSpanElement {
  const span = document.createElement("span");
  span.className = `agent-icon ${kind}`;
  span.setAttribute("aria-hidden", "true");
  span.appendChild(svg(`<svg width="${size}" height="${size}" viewBox="0 0 16 16">${GLYPHS[kind].replace(/#[0-9a-f]{6}/gi, color ? () => color : ink)}</svg>`));
  return span;
}
