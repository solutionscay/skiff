# Glossary terms in code

Use the [Glossary](https://github.com/solutionscay/skiff/wiki/Glossary) for the meaning of each term. Paths under the desktop app start at `apps/desktop/src`.

| Term | Code |
|---|---|
| Side panel / sidebar / tree | `#sidebar-scroll`, `workspace/sidebar.ts`, `workspace/tree.ts` |
| Skippers list | `#sidebar-view`, `workspace/skippersView.ts` |
| Pinned section | `.sk-pinned`, `renderPinned()` in `workspace/skippersView.ts`, `workspace/skipperPins.ts` |
| Skipper face | `.skipper-face`, `workspace/skipperFace.ts`, `appearance/skipperAvatar.ts` |
| Settings | `#settings`, `appearance/settings.ts` |
| Picker | `picker()`, `ui/controls.ts` |
| Combo box | `comboBox()`, `ui/controls.ts` |
| Terminal area / canvas | `host`, the layout tree in `workspace/layout.ts` |
| Skiff agent row | `.skiff-agent-row`, `workspace/skipperRows.ts` |
| Project Skipper | `projectSkipperOf()` in `app/skiffAgent.ts` |
| Fleet Skipper | `fleetSkipperOf()` in `app/skiffAgent.ts` |
| Takeover | `crates/skiff-client/src/fleet.rs`, `crates/skiff-client/src/takeover.rs` |
| Section head | `.tree-head`, `treeSections()` |
| Fleet | `fleet` in `projects.toml`, `.fleet-head` |
| Fleet picker | `promptAction` with `options`, `ui/confirm.ts` |
| Project row | `.project-pick`, `data-key="project:<name>"` |
| Fold / rollup | `folded`, `rollup()` in `workspace/tree.ts` |
| Bare worktree | `bareWorktree()` in `workspace/tree.ts` |
| Plain folder project | `kind = "folder"`, `isFolder()` in `workspace/model.ts` |
| Worktree | `.wt-pick`, `data-wt` |
| Group | `.group-pick`, `data-group` |
| Session | `.session-row`, `data-session` |
| Changes / Files | `.files-head`, `.file-row` |
| Other | the last `.tree-head` |
| Closed project | `S.closedProjects` |
| Workspace | `.skiffw`, `workspace/profile.ts` |
| Pane | `.cell` in `workspace/layout.ts` |
| Focused pane | `S.focused` |
| Peek / preview | `.peek`, `terminal/peek.ts` |
| Files library | `#images-dialog`, `appearance/imagesDialog.ts`, `terminal/images.ts` |
| Empty slot | `slot:`, `workspace/layoutSlots.ts` |
| Focus mode | `S.focusMode`, `app/modes.ts`, Ctrl+Shift+E |
| Maximize | `S.maximized`, `app/modes.ts`, Ctrl+Shift+Enter |
| Mission control | `#mission-control`, `workspace/missionControl.ts` |
| Recorder | `workspace/missionControl/recorder.ts` |
| Host | `HostId` in `crates/skiff-host-api` |
| Endpoint | `Endpoint` in `crates/skiff-host-api` |
| Focused Host / shown Host | `focusConnection()` in `app/connections.ts`, `shownHost()` in `app/hosts.ts`, `.focused-host` |
| Host section | `.host-section`, `.host-head`, `workspace/sidebar.ts` |
| Capability | `Capability` in `crates/skiff-host-api` |
| Current row / roving item | `S.roveKey`, `.current`, `currentRow()` |
| Menu hint keys | `hintKey()` in `ui/menu.ts` |
| Palette / switcher | `switcher`, `app/commands.ts` |
