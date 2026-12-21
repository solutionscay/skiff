/** A Skipper that the person closes loses its pin: on this computer and on a remote Host, Admiral too. A close that fails keeps the pin. */
import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

test("a close unpins the Skipper it ends, and a close that fails keeps the pin", async () => {
  const P = moduleFromSource("../src/workspace/skipperPins.ts", {
    "../app/renderRequest": { render() {} },
    "../app/stored": { storedSet: () => new Set<string>() },
  });
  const scopes: Record<string, string> = { admiral: "grand", web: "web", sage: "fleet:Sage" };
  let endpoint: string | null = null;
  let fail = false;
  const C = moduleFromSource("../src/workspace/sessionClose.ts", {
    "../app/skiffAgent": { coordinatorOf: (id: string) => scopes[id] ?? null },
    "../app/hostCaps": { hostInvoke: async () => { if (fail) throw new Error("refused"); } },
    "../platform/invoke": { pageRoute: () => ({ endpoint }) },
    "./skipperPins": P,
  });
  const pin = (host: string | null, scope: string | null) => ({ host, scope });
  for (const p of [pin(null, null), pin(null, "web"), pin("box", "web"), pin("box", "fleet:Sage")]) P.togglePin(p);
  const left = () => JSON.stringify(P.pins());

  fail = true;
  await assert.rejects(C.closeSession("web"));
  assert.equal(left(), JSON.stringify([pin(null, null), pin(null, "web"), pin("box", "web"), pin("box", "fleet:Sage")]));

  fail = false;
  await C.closeSession("shell");
  await C.closeSession("web");
  await C.closeSession("admiral");
  assert.equal(left(), JSON.stringify([pin("box", "web"), pin("box", "fleet:Sage")]));

  endpoint = "box";
  await C.closeSession("sage");
  assert.equal(left(), JSON.stringify([pin("box", "web")]));
});
