import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

test("remote wheel batches wait for output while keys send immediately in order", () => {
  let frame: (() => void) | undefined;
  let parsed: () => void;
  let handleWheel: (event: { eventPhase: number }) => void;
  let now = 0;
  let stream = 1;
  const sent: string[] = [];
  const { remoteWheelInput } = moduleFromSource("../src/terminal/remoteWheel.ts", {}, {
    requestAnimationFrame(run: () => void) { frame = run; return 1; },
    cancelAnimationFrame() { frame = undefined; },
    performance: { now: () => now },
  }, "");
  const input = remoteWheelInput({
    modes: { mouseTrackingMode: "vt200" },
    attachCustomWheelEventHandler(handler: typeof handleWheel) { handleWheel = handler; },
    onWriteParsed(handler: typeof parsed) { parsed = handler; },
  }, (data: string) => sent.push(data), () => {
    const owner = stream;
    return () => owner === stream;
  });
  const event = { eventPhase: 0 };
  const wheel = () => {
    event.eventPhase = 2;
    handleWheel(event);
    input("w");
    event.eventPhase = 0;
  };
  wheel(); wheel(); frame!();
  wheel(); frame!();
  assert.deepEqual(sent, ["ww"]);
  parsed!(); frame!();
  wheel(); input("k");
  assert.deepEqual(sent, ["ww", "w", "wk"]);
  assert.equal(frame, undefined);
  wheel(); now = 150; frame!();
  wheel(); stream++; input("x");
  assert.deepEqual(sent, ["ww", "w", "wk", "w", "x"]);
});
