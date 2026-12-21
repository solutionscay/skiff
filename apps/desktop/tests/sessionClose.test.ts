/**
 * A Skipper that the person closes loses its pin: on this computer and on a
 * remote Host, Admiral too, and a done one (Remove from list). A close that
 * fails keeps the pin, and so does the removal of an old Skipper whose scope
 * has a live successor. The scope comes from the real skiffAgent.ts.
 */
import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

test("a close unpins the Skipper it ends, live or done, and leaves a successor's pin", async () => {
  const P = moduleFromSource("../src/workspace/skipperPins.ts", {
    "../app/renderRequest": { render() {} },
    "../app/stored": { storedSet: () => new Set<string>() },
  });
  const S: any = { projects: [], skiffAgent: { folder: "/skipper" } };
  const sessions = new Map<string, any>();
  const agent = moduleFromSource("../src/app/skiffAgent.ts", { "./state": { S, sessions, upsert() {} } }, {}, "");
  let endpoint: string | null = null;
  let fail = false;
  const C = moduleFromSource("../src/workspace/sessionClose.ts", {
    "../app/skiffAgent": agent,
    "../app/state": { sessions },
    "../app/hostCaps": { hostInvoke: async (_cap: string, _cmd: string, a: { session: string }) => { if (fail) throw new Error("refused"); sessions.delete(a.session); } },
    "../platform/invoke": { pageRoute: () => ({ endpoint }) },
    "./skipperPins": P,
  }, {}, "");
  const add = (id: string, o: object) => sessions.set(id, { id, state: "idle", ...o });
  const pin = (host: string | null, scope: string | null) => ({ host, scope });
  const left = () => JSON.stringify(P.pins());
  for (const p of [pin(null, null), pin(null, "web"), pin(null, "api"), pin("box", "fleet:Sage")]) P.togglePin(p);

  add("web", { skipper: "web" });
  fail = true;
  await assert.rejects(C.closeSession("web"));
  assert.equal(left(), JSON.stringify([pin(null, null), pin(null, "web"), pin(null, "api"), pin("box", "fleet:Sage")]));
  fail = false;
  add("shell", {});
  await C.closeSession("shell");
  await C.closeSession("web");
  assert.equal(left(), JSON.stringify([pin(null, null), pin(null, "api"), pin("box", "fleet:Sage")]));

  // An old api Skipper, done, beside its live successor: its removal keeps the pin.
  add("api-old", { skipper: "api", state: "done" });
  add("api", { skipper: "api" });
  await C.closeSession("api-old");
  assert.equal(left(), JSON.stringify([pin(null, null), pin(null, "api"), pin("box", "fleet:Sage")]));
  // A done Admiral and a done api Skipper with no successor: Remove from list unpins.
  sessions.delete("api");
  add("api-done", { skipper: "api", state: "done" });
  add("admiral", { coordinator: true, state: "done" });
  await C.closeSession("api-done");
  await C.closeSession("admiral");
  assert.equal(left(), JSON.stringify([pin("box", "fleet:Sage")]));

  endpoint = "box";
  add("sage", { skipper: "fleet:Sage", retiring: true });
  await C.closeSession("sage");
  assert.equal(left(), "[]");
});
