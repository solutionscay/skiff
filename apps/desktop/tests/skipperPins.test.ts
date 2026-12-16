/** Pins of the Skippers list: a drop moves one pin, a fleet rename keeps the pin and its place, and a removed Host takes its pins. */
import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

test("a drop puts the pin next to the one under it, and an unknown one changes nothing", () => {
  const P = moduleFromSource("../src/workspace/skipperPins.ts", {
    "../app/renderRequest": { render() {} },
    "../app/stored": { storedSet: () => new Set<string>() },
  });
  const [admiral, box, web] = [{ host: null, scope: null }, { host: "box", scope: "web" }, { host: null, scope: "web" }];
  for (const p of [admiral, box, web]) P.togglePin(p);
  const order = () => JSON.stringify(P.pins());
  P.movePin(P.pinKey(web), P.pinKey(admiral), "before");
  assert.equal(order(), JSON.stringify([web, admiral, box]));
  P.movePin(P.pinKey(web), P.pinKey(box), "after");
  assert.equal(order(), JSON.stringify([admiral, box, web]));
  P.movePin(P.pinKey(web), "gone", "before");
  assert.equal(order(), JSON.stringify([admiral, box, web]));
});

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
