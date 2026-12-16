/** Pins of the Skippers list: a fleet rename keeps the pin and its place, and a removed Host takes its pins. */
import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

test("pins keep their order through a fleet rename and go with their Host", () => {
  const set = new Set<string>();
  const P = moduleFromSource("../src/workspace/skipperPins.ts", {
    "../app/renderRequest": { render() {} },
    "../app/stored": { storedSet: () => set },
  });
  P.togglePin({ host: null, scope: null });
  P.togglePin({ host: "box", scope: "fleet:Sage" });
  P.togglePin({ host: null, scope: "fleet:Sage" });
  P.renamePin("box", "fleet:Sage", "fleet:Mint");
  assert.equal(JSON.stringify(P.pins()), JSON.stringify([{ host: null, scope: null }, { host: "box", scope: "fleet:Mint" }, { host: null, scope: "fleet:Sage" }]));
  P.prunePins([]);
  assert.equal(JSON.stringify(P.pins()), JSON.stringify([{ host: null, scope: null }, { host: null, scope: "fleet:Sage" }]));
});
