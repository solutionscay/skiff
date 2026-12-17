import { test } from "node:test";
import assert from "node:assert/strict";
import * as avatar from "../src/appearance/skipperAvatar.ts";
import * as hostRoute from "../src/platform/hostRoute.ts";
import { moduleFromSource } from "./workspaceHarness.ts";

// A face is its own Host's: switching the selected Host changes no seed and no color.
test("switching the selected Host leaves every face's seed and color the same", async () => {
  type Route = { entry: number; endpoint: string | null; host: string | null; generation: number };
  const local: Route = { entry: 1, endpoint: null, host: "h-local", generation: 1 };
  const remote: Route = { entry: 2, endpoint: "srv", host: "h-srv", generation: 1 };
  // Each Host's own state: same project and fleet names, its own theme and Admiral session.
  const theme = (id: string, color: string) => ({ id, color });
  const states = new Map([
    [1, { projects: [{ name: "web" }], themes: [theme("sea", "#3366ff")], appTheme: "sea", skiffAgent: { folder: "/a" } }],
    [2, { projects: [{ name: "web" }], themes: [theme("ember", "#ff5522")], appTheme: "ember", skiffAgent: { folder: "/b" } }],
  ]);
  const admirals = new Map([[1, { id: "a1", coordinator: true, theme: "sea" }], [2, { id: "a2", coordinator: true, theme: "ember" }]]);
  let current: Route = local;
  const state = { S: states.get(1)! };
  const bind = (r: Route) => { current = r; state.S = states.get(r.entry)!; };
  // This computer's avatar.toml choices. Rust refuses the read on a remote route.
  const toml = [{ scope: "", seed: 7, color: "#123456" }, { scope: "web", seed: 42, color: null }, { scope: "fleet:x", seed: 9, color: "#abcdef" }];
  const read = async (r: Route, cmd: string) => {
    assert.equal(cmd, "skipper_avatars");
    if (r.endpoint !== null) throw new Error("Not available on a remote Host yet.");
    return toml;
  };
  const face = moduleFromSource("../src/workspace/skipperFace.ts", {
    "../appearance/skipperAvatar": avatar,
    "../app/renderRequest": { render() {} },
    "./remoteAvatars": { remoteAvatar: () => undefined },
    "../platform/invoke": {
      pageRoute: () => current, allRoutes: () => [local, remote],
      invokeAt: read, invoke: (cmd: string) => read(current, cmd),
    },
    "../app/state": { get S() { return state.S; } },
    "../app/stateQueries": { place: () => null },
    "../app/skiffAgent": { skiffAgentSession: () => admirals.get(current.entry), projectSkipperOf: () => null },
    "../appearance/themes": {
      themeIdFor: (s: { theme: string }) => s.theme,
      appThemeOf: () => state.S.themes.find((t) => t.id === state.S.appTheme),
      signatureColor: (t: { color: string }) => t.color,
    },
  }, {}, "");
  const scopes = [null, "web", "fleet:x", "fleet:y"];
  // Every face of both Hosts' blocks, each drawn within its own Host, as the sidebar draws.
  const faces = () => [local, remote].map((r) => {
    const back = current;
    bind(r);
    try { return JSON.parse(JSON.stringify(scopes.map((s) => face.faceSig(s)))); } finally { bind(back); }
  });

  bind(local);
  await face.loadSkipperAvatars();
  const before = faces();
  bind(remote);
  await face.loadSkipperAvatars(); // loadProjects runs on a Host switch.
  assert.deepEqual(faces(), before);
  bind(local);
  await face.loadSkipperAvatars();
  assert.deepEqual(faces(), before);

  const [mine, theirs] = before;
  // This computer's Skippers wear their avatar.toml choices.
  assert.deepEqual(mine.slice(0, 3).map((f: unknown[]) => f.slice(0, 2)), [[7, "#123456"], [42, mine[1][1]], [9, "#abcdef"]]);
  // The remote Host's same-named Skippers take none of them: a seed from Host and scope, a color from its own theme.
  assert.notEqual(theirs[1][0], 42);
  assert.ok(theirs[1][0] >= 1 && theirs[3][0] >= 1);
  assert.notEqual(theirs[0][1], "#123456");
  assert.notEqual(theirs[2][1], "#abcdef");
});

// Each Host keeps its own project themes, so a project of one name on two Hosts has two themes.
test("a project's theme is its own Host's, on screen or not", () => {
  const local = { entry: 1, endpoint: null, host: "h-local", generation: 1 };
  const remote = { entry: 2, endpoint: "srv", host: "h-srv", generation: 1 };
  const platform = moduleFromSource("../src/platform/invoke.ts", { "./hostRoute": hostRoute }, {}, "");
  const themes = moduleFromSource("../src/appearance/themes.ts", {
    "../platform/invoke": platform,
    "./colors": { DEFAULT_THEME: "app" },
    "../app/state": { S: { appTheme: "app", themes: ["app", "sea", "ember"].map((id) => ({ id })) }, sessions: new Map() },
  }, {}, "");
  const web = () => [local, remote].map((r) => platform.withinHost(r, () => themes.appThemeOf({ name: "web" }).id)).join();

  platform.showRoute(local);
  themes.projectThemesFrom([{ name: "web", theme: "sea" }]);
  platform.withinHost(remote, () => themes.projectThemesFrom([{ name: "web", theme: "ember" }]));
  assert.equal(web(), "sea,ember");
  platform.showRoute(remote);
  themes.projectThemesFrom([{ name: "web", theme: "ember" }]); // loadProjects runs on a Host switch.
  assert.equal(web(), "sea,ember");
});

// A remote Skipper's pick is this computer's, by Host and scope: it lasts across a restart, follows a fleet rename and goes with its Host.
test("a remote Skipper's picked face stays with its Host and scope", () => {
  const disk = new Map<string, string>();
  const localStorage = { getItem: (k: string) => disk.get(k) ?? null, setItem: (k: string, v: string) => void disk.set(k, v) };
  const start = () => moduleFromSource("../src/workspace/remoteAvatars.ts", {
    "../appearance/skipperAvatar": avatar, "../app/renderRequest": { render() {} },
  }, { localStorage }, "");
  const A = start();
  A.setRemoteAvatar("box", "web", { seed: 7, color: "#123456" });
  A.setRemoteAvatar("srv", "web", { seed: 8, color: null });
  A.setRemoteAvatar("box", "fleet:Sage", { seed: 9, color: null });
  A.renameRemoteAvatar(null, "fleet:Sage", "fleet:Mint"); // This computer's own fleet of that name.
  A.renameRemoteAvatar("box", "fleet:Sage", "fleet:Mint");
  A.pruneRemoteAvatars(["box"]);
  const B = start();
  const all = [["box", "web"], ["srv", "web"], ["box", "fleet:Sage"], ["box", "fleet:Mint"]].map(([host, scope]) => B.remoteAvatar(host, scope)?.seed ?? null);
  assert.deepEqual(all, [7, null, null, 9]);
  assert.equal(B.remoteAvatar("box", "web").color, "#123456");
});
