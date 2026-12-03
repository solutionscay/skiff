import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

// #327: a project Skiff cannot read shows one alert mark at the end of its
// row. The tooltip is the only detail; nothing is added under the project.

class El {
  className: string; textContent: string; title = ""; type = "";
  tabIndex = 0;
  children: any[] = [];
  dataset: Record<string, string> = {};
  attrs: Record<string, string> = {};
  style = { setProperty() {} };
  tag: string;
  constructor(tag: string, cls = "", text = "") { this.tag = tag; this.className = cls; this.textContent = text; }
  append(...kids: any[]) { this.children.push(...kids); }
  appendChild(kid: any) { this.children.push(kid); return kid; }
  setAttribute(k: string, v: string) { this.attrs[k] = v; }
  addEventListener() {}
  getBoundingClientRect() { return { right: 0, top: 0 }; }
}
const h = (tag: string, cls = "", text = "") => new El(tag, cls, text);
const all = (el: any): El[] => (el instanceof El ? [el, ...el.children.flatMap(all)] : []);
const t = (key: string, args?: Record<string, string>) => (args ? `${key} ${JSON.stringify(args)}` : key);

const stub = new Proxy({}, { get: (_, k) => (k === "__esModule" ? false : () => []) });
const withStubs = (imports: Record<string, unknown>) => new Proxy(imports, { get: (o, k: string) => o[k] ?? stub });

function errors(o: { remote?: boolean; mac?: boolean } = {}) {
  return moduleFromSource(
    "../src/workspace/projectError.ts",
    {
      "../ui/dom": { h },
      "../ui/runes": { rune: (name: string) => h("svg", name) },
      "../i18n": { t },
      "../app/keys": { isMac: o.mac ?? true },
      "../app/hosts": { hostName: () => "devbox", isRemote: () => !!o.remote },
    },
    {},
    "",
  );
}

const failing = (kind: string | undefined, error: string, path = "/home/me/FMADK Projects") =>
  ({ name: "fm", path, closed: false, worktrees: [], error, error_kind: kind });

test("each error kind has its message, and the tooltip adds the folder, the command or git's text", () => {
  const e = errors();
  const git = "fatal: Unable to read current working directory: Operation not permitted";
  assert.equal(e.errorHint(failing("denied", git)), `projectError.deniedMac\n\n${git}`);
  assert.equal(errors({ remote: true }).errorLine(failing("denied", git)), 'projectError.denied {"host":"devbox"}');
  assert.equal(errors({ mac: false }).errorLine(failing("denied", git)), 'projectError.denied {"host":"devbox"}');
  assert.equal(e.errorHint(failing("missing", "/x does not exist", "/x")), "projectError.missing\n\n/x");
  assert.equal(e.errorHint(failing("not_folder", "/x is not a folder", "/x")), "projectError.notFolder\n\n/x");
  assert.equal(e.errorLine(failing("no_git", "run git: No such file or directory (os error 2)")), 'projectError.noGit {"host":"devbox"}');
  // Not trusted: the command to run, with the path as one shell word. Skiff never runs it.
  assert.equal(e.errorHint(failing("untrusted", "fatal: detected dubious ownership")), "projectError.untrusted\n\ngit config --global --add safe.directory '/home/me/FMADK Projects'");
  assert.equal(e.trustCommand(failing("untrusted", "", "/srv/it's")), `git config --global --add safe.directory '/srv/it'\\''s'`);
  assert.equal(e.trustCommand(failing("untrusted", "", "/srv/web")), "git config --global --add safe.directory /srv/web");
  // An older Host sends no kind, a newer one may send a new kind: both read as a git error.
  assert.equal(e.errorKind(failing(undefined, "boom")), "git");
  assert.equal(e.errorKind(failing("future_kind", "boom")), "git");
  assert.equal(e.errorHint(failing(undefined, "boom")), "projectError.git\n\nboom");
});

function rows(skipper: unknown) {
  return moduleFromSource(
    "../src/workspace/projectRows.ts",
    withStubs({
      "../ui/dom": { h, button: (cls: string, text: string) => h("button", cls, text) },
      "../ui/icons": { chevron: () => h("svg", "chev"), icon: () => h("svg"), plusIcon: () => h("svg"), branchIcon: () => h("svg") },
      "../app/state": { S: { selectedProject: null }, collapsed: new Set(), removeErrors: new Map(), removing: new Set() },
      "../app/stateQueries": { accent: () => "#123456" },
      "./tree": { bareWorktree: () => null, isOpen: () => true, projectBadge: () => h("span", "tree-icon"), projectKey: (n: string) => `project:${n}`, rollup: () => null, toggleRow() {} },
      "../app/skiffAgent": { projectSkipperOf: () => skipper },
      "./skipperRows": { projectSkipperRow: () => h("div", "skipper-row"), skipperSig: () => [] },
      "../i18n": { t },
      "./projectError": errors(),
    }),
    {},
    "",
  );
}

test("a project with an error shows one mark on its row and nothing under it moves", () => {
  const p = failing("denied", "fatal: Unable to read current working directory: Operation not permitted");
  const block = rows(null).projectBlock(p, new Map());
  const els = all(block);
  const marks = els.filter((x) => x.className === "project-alert");
  assert.equal(marks.length, 1);
  assert.equal(marks[0].dataset.errorKind, "denied");
  assert.equal(marks[0].attrs["aria-label"], "projectError.deniedMac");
  assert.match(marks[0].title, /Operation not permitted/);
  assert.ok(!els.some((x) => /error-row|project-meta|note-row/.test(x.className)), "no line under the project and no error word");
  // Nothing under it: no chevron and no fold.
  assert.ok(els.find((x) => x.className.startsWith("project-row"))!.className.includes("empty"));
  assert.ok(!els.some((x) => x.className === "chev"));

  // With its Skipper: the Skipper row is the only row under it.
  const withSkipper = all(rows({ id: "s" }).projectBlock(p, new Map()));
  const kids = withSkipper.find((x) => x.className === "tree-kids")!;
  assert.deepEqual(kids.children.map((x: El) => x.className), ["skipper-row"]);
  assert.equal(withSkipper.filter((x) => x.className === "project-alert").length, 1);
});
