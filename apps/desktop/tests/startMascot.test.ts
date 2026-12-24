import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

/** The start screen moves from index.html, without the app's code. The page itself holds an
 *  animated picture and no video: a video on WebKitGTK runs in GStreamer, which hung the page.
 *  macOS and Windows put the H.264 clip in its place. Reduced motion keeps the still. */

const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
const start = html.slice(html.indexOf('<div id="start"'), html.indexOf('<div id="app"'));

const clip = start.match(/<template id="start-clip">.*<\/template>/s)?.[0] ?? "";
const page = start.replace(clip, "").replace(/<script>.*<\/script>/s, "");

test("the page starts with an animated picture and no video", () => {
  assert.doesNotMatch(page, /<(video|audio)/);
  const src = page.match(/<img src="\.\/(src\/assets\/[^"]+\.webp)"/)?.[1];
  const file = readFileSync(new URL(`../${src}`, import.meta.url));
  assert.ok(file.includes("ANIM") && file.includes("ANMF"), "the picture moves");
});

test("reduced motion keeps the still", () => {
  assert.match(page, /<source srcset="\.\/src\/assets\/start-mascot\.webp" media="\(prefers-reduced-motion: reduce\)"/);
  assert.match(start, /&& !matchMedia\("\(prefers-reduced-motion: reduce\)"\)\.matches\)/);
});

test("only macOS and Windows take the H.264 clip", () => {
  assert.match(start, /if \(\/\^\(Mac\|Win\)\/\.test\(navigator\.platform\)/);
  assert.deepEqual([...clip.matchAll(/<source src="([^"]+)" type="([^"]+)"/g)].map((m) => [m[1], m[2]]), [["./src/assets/start-mascot.mp4", "video/mp4"]]);
  const video = clip.match(/<video [^>]*>/)?.[0] ?? "";
  for (const attr of ["muted", "loop", "autoplay", "playsinline", 'poster="./src/assets/start-mascot.webp"']) assert.ok(video.includes(` ${attr}`), attr);
  assert.doesNotMatch(video, / controls/);
});

test("the app's code does not swap the mascot", () => {
  assert.doesNotMatch(readFileSync(new URL("../src/main.ts", import.meta.url), "utf8"), /startMascot/);
});
