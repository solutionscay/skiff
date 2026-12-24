# Motion inventory

Every animation in `apps/desktop/src`. Add a line when you add an animation. `tests/motionRules.test.ts` guards the rules.

The rules:

1. Never animate terminals: no opacity, transform or size animation on a pane or its container.
2. Animate only light layers, with opacity and transform only.
3. At most 120ms, from the tokens in `styles/tokens.css`. `ui/motion.ts` reads them for animations, and holds the reduced-motion check.
4. No terminal work during a transition. Panes paint and fit before the board goes; a parked pane can already have its renderer. Otherwise the pane can show before its renderer attaches.
5. When in doubt, cut the animation. Reduced motion stops all of it.

## One-off

| Animation | Duration | Where |
|---|---|---|
| Mission control content fades in on open | `--motion-fade` | `workspace/missionMotion.ts` |
| Ledger row moves to its new place | `--motion-move` | `workspace/ledgerMotion.ts` |
| Ledger row comes or goes | `--motion-fade` | `workspace/ledgerMotion.ts` |
| Ledger row flash, when the count is pressed | `--motion-move` | `styles/ledger.css` |
| Mission control result dot: one dot runs once from the child up its dotted line to the parent | 5 × `--motion-move` | `workspace/missionControl/connectors.ts` |
| Recorder lanes under a lane that enters or leaves move to their new place, by transform | `--motion-move` | `workspace/missionControl/recorder.ts` |
| Recorder navigator strip zooms to a new span: the box and the now mark move, the columns by one transform | `--motion-move` | `workspace/missionControl/recorder.ts` |

The Recorder's following window is no animation: on each frame it sets the positions of the drawn spans, labels, ticks, the now line and the navigator box from the time, and with reduced motion once a second. Its scale stays fixed while it follows. A window change by the person shows at once.

## Loops

Each loop uses `steps()`. Reduced motion stops each loop.

| Animation | Timing | Where |
|---|---|---|
| Working skiff | water 0.6s, rock 1.2s | `styles/tree.css`, `styles/mission.css` |
| Idle watcher icon | 8s | `styles/tree-project.css` |
| Skipper face | blink 5s, head turn 42s | `styles/skippers.css` |
| Diagnostics progress sweep | 1.2s | `styles/diagnostics-alerts.css` |
| Start screen mascot: animated WebP on Linux, MP4 on macOS and Windows, still image with reduced motion | 5.2s | `index.html` |
