---
name: skiff-design
description: Use GPUI Kit for every screen and control in apps/gpui. Load this skill before you design, mock up, change or review UI, interaction or copy in apps/gpui or apps/desktop/src.
---

# Skiff design

The user guide is the wiki [Design](https://github.com/solutionscay/skiff/wiki/Design) page. Keep its design rules in step with this skill. See [Glossary terms in code](glossary-code.md) for the implementation names.

How Skiff looks and behaves. Read this before you change the UI. Terms follow the [Glossary](https://github.com/solutionscay/skiff/wiki/Glossary).

## GPUI Kit in `apps/gpui`

Use GPUI Kit for every new or changed screen and control. Apply these rules to mockups, code and reviews.

1. Before design or coding, check Skiff's Kit wrappers in `apps/gpui/src/controls.rs` and `apps/gpui/src/settings/kit.rs`.
2. Check the versions in `apps/gpui/Cargo.lock`. Inspect the local `gpui-kit` and `gpui-base` exports for a suitable component.
3. Reuse a suitable Skiff wrapper first. Otherwise, use the Kit component directly. For time entry, use `gpui::base::TimeField` instead of chained menus.
4. Keep the component's exact built-in behavior. Preserve keyboard navigation, focus handling and accessibility. Apply Skiff tokens from `apps/gpui/src/theme.rs` through the Kit theme.
5. Never imitate a control. If no component fits, state the missing capability and compose Kit primitives.

Show the chosen Kit components and their states in mockups. During review, compare the mockup and implementation with the pinned components.

## Desktop in `apps/desktop/src`

Use `styles/tokens.css` for tokens, `app/keys.ts` for keys (`keyLabel`, `DESCRIBE`), `app/actions.ts` for actions, `ui/menu.ts` and `workspace/menus.ts` for menus, and `appearance/themes.ts` for theme pickers.

## The essence

Skiff is a control surface for many long-running agent sessions. It shows where each session is and what it needs. The apps the user already has do everything else.

Test every change with three questions:

1. Does it make many sessions easier to manage?
2. Does the user always know where the keys are and what an action changes?
3. Does Skiff stay small?

## Product rules

- **Panes are for sessions.** Files and diffs open as Settings › Open with says. A terminal tool runs in the peek over the terminals. An app opens its own window. A file with no command goes to the system's default app. The peek never adds a session pane, and its tool is not a session to the user.
- **The current row owns the main area.** A change, file or folder row shows its preview. A session or group row shows its panes. Only `select()` changes the current row; a render only ends a preview. Enter goes into what shows. Space opens or closes.
- **Sessions outlive the window.** `skiffd` owns every PTY. Closing a pane, a group or the window does not end a session. End and Kill ask first. Closing or removing a project also ends its sessions. Close asks when sessions run; Remove always asks.
- **Hands off the agent setup.** Skiff installs no hooks or plugins and writes nothing into an agent's config or data folder. On request, Resume runs the agent's CLI resume command. An integration, if one exists, is a separate package that the user installs.
- **Restore as shells.** After a daemon restart, each saved session comes back as a shell in its folder. Resume offers the agent's picker, a conversation list, or Continue latest. The user chooses how to resume. Reopening the window reconnects to live sessions.
- **Settings and schedules.** `client.toml` holds this computer's settings (keys, appearance, Open with). `projects.toml` holds each Host's projects. Customization is declarative: TOML and themes. Each Host runs its own schedules. A schedule can run a command or send a task.

## Visual rules

- **Shapes.** Panes, terminal surfaces, tables, rows and row highlights are square. Panes touch. Controls and tabs have a 6px radius, small controls 4px, and menus and dialogs 8px. Dots and slider thumbs are round.
- **Region edges.** A line separates the side panel from the panes. The tree fills its panel edge to edge. Projects, each fleet and Other start with a section head on the panel background. Space separates projects. The wheel, trackpad and keys scroll the tree.
- **Show only what needs a look.** An idle session has no mark unless it has unread output. A shell at its prompt has no mark. The bell means an agent asks for approval. The flag means a turn or a command ended out of sight. Pane buttons show on the focused pane and on a hovered header. A changed file's folder shows on the current row and on hover. A project that Skiff cannot read shows one red alert glyph at the end of its row. Its tooltip has the message and git's text. Nothing is added under the project.
- **Mission control.** Crew shows each Skipper above its agents. Lines run between columns and above rows, clear of names. The Recorder shows a named block for each task. The time controls sit above the axis.
- **One rule weight.** Lines are 1px `--rule`. Pane dividers and edges of floating surfaces use `--rule-strong`. Do not stack accent lines.
- **Row sizes.** At normal zoom, tree section heads are 28px high with 12px above them. Worktree, group, session and file rows are 26px high. In the tree, Admiral has a 60px row with a 40px face. A project Skipper row is 34px high. In the Skippers list, rows are 80px high with a 48px face. The name and agent share the first line. Work and state each have a line when present. The top bar is 48px high. Indentation shows the tree level.
- **Settings grid.** A Settings pane uses only 40px multiples: no 20px lines, no gaps. The page head is one 40px row, in line with the page list's title. Section heads are 40px `--head` bands with the head label. Column heads and bands read as words, in sentence case.
- **Central controls.** Quiet buttons show a word or an icon and gain a faint fill under the pointer. Standard buttons have a faint fill. Each page or dialog has at most one main button. A destructive action uses red text. Its final confirmation can use a solid red button.
- **Everything zooms.** Write lengths as `calc(N * var(--u))` and font sizes as `calc(Npx * var(--zoom, 1))`. Rules and small accent bars use fixed pixel widths. Measured positions use pixels.
- **One value scale.** Each step has one role, and `styles/tokens.css` and `appearance/appTheme.ts` map the roles once. Do not color a role in a single file.
  - `--frame`: the top bar and status bar.
  - `--head`: section bands in Settings and content sections. Tree section heads use the panel background.
  - `--item`: a row, a page or a tab that you can press. Tree rows, Skippers rows, Settings pages, Tasks rows, the Tree | Skippers and Tasks | Schedules tabs. It is the lightest of the theme's surfaces.
  - Hover: `--hover` over the item, one faint step.
  - Row selection uses a square fill with a 2px bar on the left. The active tab uses a rounded fill and semibold text.
  - Dark, Soft and Light themes use the same surface roles. With Glass, terminals show more background than panels. Menus and dialogs stay solid.
- **Tokens only.** Colors come from `styles/tokens.css`. A theme changes the tokens. A theme file's `[ui]` table can set the accent, and its `working` key keeps the working state off the accent. The color picker uses fixed white and black for its cursor contrast.
- **Typefaces.** Inter for the UI: 13px body, 11 to 12px for meta text and hints, weights 500 to 700 for emphasis. JetBrains Mono for terminals and code. The wordmark uses Skiff Wordmark, a subset of Lilita One with the letters of SKIFF only.
- **Each color has one job.**
  - Project color (`--pc`) shows location: the project badge in the tree, the lit menu item and the focused pane's top line. The selected row does not take it. The tree has no project bars.
  - State colors show session state: amber for waiting, blue for working, grey for done, idle and unread. Shape and motion tell the grey marks apart. A theme can change the working color. Project colors stay away from state colors.
  - Red shows errors, destructive items and deleted lines in diffs. Green marks added lines. A destructive item stays red when lit.
- **Waiting is the one lit band.** A waiting session row or Mission control card, a Ledger row that needs you, and the top bar's Waiting cell fill with `--state-waiting-bg`. No other state fills a band.
- **Highlight, do not outline.** The current row gets the selection mark (`--sel` and the 2px `--sel-bar` on the left). The lit menu item gets a 22% project-color tint and a 2px inset bar on the left. A current project row lights whole, its ⋯ included. A focus ring shows only after keyboard use (`body.kbd`), as a quiet 1px line. A selected pane gets a 2px frame in the working blue. A focused pane has a 2px line in its project color across the top. Its header and terminal share one background. An unfocused, unselected waiting pane has an amber line. While the keys are on another row, the row of the pane on screen keeps the 2px bar without the tint.
- **Shadows on floating surfaces only.** Menus and dialogs have shadows. Menus are solid, never translucent.
- **Little motion.** The goal is no clunk. A terminal, a pane and any box that holds one never animate: they show and go at once, and they take their new size in that frame. Focus mode, maximize, session and group switches, tree folds, the Ledger fold, menus, dialogs and the palette are instant. Only light layers move, with opacity and transform only: the mission control content fades in on open, Ledger rows move, come and go, one row flash, the mission control result dot, the Recorder lanes under a lane that enters or leaves, and the Recorder navigator strip when it takes a new span. A move takes at most 120ms; the result dot takes 5 moves, so it reads on a long line. Timings come from the tokens `--motion-fade`, `--motion-move` and `--motion-ease`. No CSS transition. Hover and other small changes do not animate. Mission control's root is opaque, so two screens never blend. The panes under it do not paint or fit; on close they draw under it, and then it goes at once. A parked pane can already have a renderer. Otherwise Skiff queues the renderer when the pane opens. When in doubt, cut the animation. [motion.md](motion.md) lists every animation. Status loops use `steps()`: the working skiff rocks, the model icon of an idle tree Skipper row with a watcher turns once in 8 s, and a Skipper's face blinks and sometimes turns its head. A done face does not move. Bells and flags stay still. Reduced motion stops every loop and every one-off motion. Smooth loops cost frames on WebKit and in power-saver mode.
- **Icons and tabs.** Menu icons are 14px outlines. View tabs have a 16px outline icon and a label. Tree and Skippers each take half the panel width. Tasks and Schedules, and Crew and Recorder, use the same tab style. The full height of the tab takes a click.

## Theme scope

Themes cascade: app, then project, then session. A lower level replaces the one above it. A group theme sets the theme of each member session.

- Each picker names its scope in the title: "Project theme: NAME", "Session theme: NAME".
- The first card is the level above: "Same as app", "Same as project".

Themes distinguish projects and sessions. Interface body text has at least 7:1 contrast, secondary text 5.5:1 and quieter labels 4.5:1. The dimmest text uses 3.2:1 on solid surfaces and 4.5:1 with Glass. Aim for about 0.06 color distance between distinct palettes. A Glass variant can share its base palette.

## Interaction rules

- **Keyboard and mouse are equal.** An action has one implementation. Its key, its menu item and its palette entry all call it.
- **Ctrl+Shift for the app.** App keys are Ctrl+Shift+letter (⌘+Shift on macOS). Bare Ctrl belongs to the terminal. One exception: in a text field, Ctrl+A (⌘A on macOS) selects the text. One handler in `app/keyboard.ts` does this. Users override keys in `[keys]`, and F1 shows the live keymap. Never hardcode a key label: use `keyLabel(action)`.
- **Keys act on what is highlighted.** The menu and theme keys use the highlighted scope. New session uses the row's worktree, else the focused pane's worktree. End session acts on the highlighted session. On a group row, it acts on every session in the group. Otherwise it acts on the focused session. Close pane follows the row with DOM focus, else the focused pane or picked group. File-manager and copy-path keys use the highlighted file when there is one. See the [Glossary](https://github.com/solutionscay/skiff/wiki/Glossary).
- **Menus show their keys, and the keys work.** An item's hint key picks that item while the menu is open. Enter always picks the lit item.
- **One highlight.** The tree has one current row at most. A group row with the keys hides the pane's focus line.
- **Focus goes back.** A menu or dialog gives the keys back to the row or terminal that opened it. It does not change the selection.
- **Three regions.** The list (the tree or the Skippers list), the main area (the panes, or the peek over them) and the Ledger. Ctrl+Shift+Left and Right move one region and stop at each edge. F6 and Shift+F6 cycle them. A region that is not on screen is skipped. In the list, the stop is the current row. In the Ledger, the stop is its current row, and Tab goes round the rail, the head's controls and the row. Left from the Ledger closes its preview and gives the keys back to the same pane. Skiff Classic has two regions: the tree and the terminal.
- **Two views.** The side panel shows the tree or the Skippers list. Tree | Skippers at its top and Ctrl+Alt+Shift+S switch them. View › Show Skippers also switches them, and the choice lasts across restarts. A Skippers list row shows one state word on its own line: the most urgent of Needs you, Watcher failed, Working, Waiting on N, Done, Idle and Agent exited. Ctrl+Shift+1 to 9 (⌘+Option+1 to 9 on macOS) opens a numbered Skipper. Pinned Skippers take the first numbers. Hold Ctrl+Shift (⌘+Shift on macOS) to show the numbers. The time of the last output is in the tooltip. Pinned Skippers sit in a Pinned section at the top, from every Host, and the Host lists scroll under it. It takes half of the side panel at most, and then its own rows scroll. The tree has no pins.
- **One tree.** The tree shows the Skiff agent, fleets, projects, worktrees, groups and sessions in one tree. Each connected Host has its own tree, in a Host section; with more than one Host, each section has a head. A click on the Projects head, a fleet head or a project row folds or opens it. A project Skipper sits under its project, in the worktree column. Sessions and groups open from their own rows. Mission control opens from Ctrl+Shift+A, View › Mission control or the palette. A fleet head does not open it.
- **Fold only with children.** A row folds only when something is under it. A row with nothing under it has no chevron, no fold and no hover. A folded row shows a rollup of its waiting, working and unread sessions. Folds persist.
- **Ask before you destroy.** Actions that end live sessions or remove a project ask. They say which sessions end and what stays. Removing a selection of already exited sessions needs no confirmation. Other actions do not ask.

## Words

- Use the Glossary terms. Do not invent synonyms.
- Write in Simplified Technical English: short sentences, active voice, one idea per sentence.
- No help text. A screen shows labels, counts and one error line for each fault. It has no notes and no advice lines.
- UI text states what something is or does. No commentary, caveats or predictions. Keep a line only if the user needs it to act: a label, what an action does, what it removes or changes, an error and its fix.
- Use sentence case. An item that opens a dialog or more choices ends in "…".
- Name the scope: "Session theme", "Project theme", "Close the pane. The session keeps running."
- Keep the tone plain and dry. Leave out hype.
- Words come from the catalog: `t("key")` from `i18n`. Add each new line to `i18n/en.ts` and to the other catalogs (`es.ts`, `zh.ts`); a catalog without the line shows English. Fill names with `{name}` placeholders and counts with `tn()` plural lines, not string joins. Match code on ids, never on the words.

## Desktop controls and rendering

Use `ui/controls.ts` for fields, pickers, combo boxes, buttons and switches. Use `ui/menu.ts` for menus. Use the app picker for choices. Do not add native dropdowns or datalists. Keep the native file picker where needed. Use the outline menu icons and the shared view-tab icons. The tree, Tasks, Schedules, Crew and Recorder tabs use Lucide outlines. The Skippers tab uses the face with a cap. Keep a control's full click area when you round its fill.

A window change in the Recorder sets the marks from the time. With reduced motion it updates once per second. Light-theme diff colors follow the theme. The pinned section reads its Host entry and scope from local storage. Each pinned row identifies the Host it belongs to.

## Word catalog

The UI words are in `apps/desktop/src/i18n`. Each language is one file:

| File | Language |
|---|---|
| `en.ts` | English. The source catalog: it has every key. |
| `es.ts` | Español |
| `zh.ts` | 简体中文 (Simplified Chinese) |

- A key names one line, grouped by owner: `section.*` for the menu bar menus and F1 sections, `cmd.*` for menu and palette items, `key.*` for the F1 line of each keymap action, `fixed.*` for the F1 lines of fixed keys.
- `t("key")` gives the line in the current language. A key that a catalog does not have shows the English line.
- `{name}` in a line is a value that the code fills in: `t("palette.openProject", { name })`.
- `tn("key", count)` picks a plural form by the language's rules: `key#one`, `key#other`, and forms such as `key#few` where the language has them.
- `sentences()` joins whole sentences with the language's join. Chinese uses no space.
- The typecheck fails when code asks for a key that `en.ts` does not have.
- Each other catalog is a `Partial<Messages>`: a key can be missing. To add a language, add a catalog file and add it to `catalogs` in `i18n/index.ts`. Its `language.name` line is the name in the Language picker.
- Skipper, Ledger and worktree stay in English in every catalog. The first two are names. Worktree is Git's word.

## Before you ship a UI change

- In `apps/gpui`, verify Kit behavior, keyboard navigation, focus, accessibility and Skiff theme tokens.
- Lines align with the row grid and the 1px rules.
- Colors and sizes come from tokens and zoom units.
- The action has a key, a menu item and a palette entry where it fits, and all three call the same code.
- The key acts on the highlighted target, and the title or label names that target.
- Focus and selection are the same after the menu or dialog closes.
- Nothing new opens in a pane, and nothing writes into an agent's setup.
