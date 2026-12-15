# Control protocol

`app.place {path, followPreferences?}` places an image from the configured automation **read root** into the current document. It uses the saved pixel/Smart placement preference and returns `{placed, transform}`.

- Omit `followPreferences` or pass `false` to begin Free Transform, as in earlier protocol versions. Enter confirms the placement and any transform in a single undo step. Escape removes the placed layer.
- Pass `followPreferences: true` to follow the same `general.transformAfterPlacing` setting as the canvas and file picker. By default the placement completes immediately in one undo step and `transform` is `null`. Enabling the preference opens Free Transform instead.

The optional flag must be a boolean. Unknown arguments, missing read authority, invalid or escaping paths, no active document, and an existing transform, text edit or modal operation are errors. The platform read capability enforces path and size checks. This call exercises placement logic independently of physical OS drag and drop.

The desktop app listens on `127.0.0.1:<port>` (loopback only). Start it with a token file so the credential is not exposed in the process command line:

```sh
photocraft --control 7878 --control-token-file /private/path/photocraft-control.token \
  --automation-read-root /work/project --automation-write-root /work/project
```

If the file does not exist, PhotoCraft creates it with a fresh 256-bit token. On Unix the new file is mode `0600`; on Windows, protect it with an appropriate user-only ACL. An existing file is reused. If neither a token nor token file is configured, PhotoCraft generates a token for that launch and writes it to standard error. `PHOTOCRAFT_CONTROL_TOKEN` and `PHOTOCRAFT_CONTROL_TOKEN_FILE` are the environment-variable equivalents.

The first request on every TCP connection must authenticate. No other method is dispatched before this succeeds:

```json
{"id": "auth", "method": "auth", "params": {"token": "<64 hexadecimal characters>"}}
```

After the successful authentication reply, each request is one JSON line:

```json
{"id": 1, "method": "ui.inspect", "params": {}}
```

Each reply is one JSON line with the same `id`:

```json
{"id": 1, "ok": true, "result": { ... }}
{"id": 2, "ok": false, "error": "unknown tool `foo`"}
```

The transport is `apps/photocraft/src/control_server.rs`, and the handlers are in `crates/ui-egui/src/control.rs`. The MCP server (`photocraft-cli mcp --bridge 127.0.0.1:<port>`, crate `photocraft-automation`) wraps this same protocol. See [MCP bridge](#mcp-bridge) below.

## Methods

`ui.inspect` also exposes `windowDragTrace`, the latest 512 floating-document title drag samples
(event types, time, local/screen position, native outer position, proposed target and scale).
This is local, in-memory diagnostic data; it contains no image pixels, document names or paths.
`packaging/windows/capture-window-drag.ps1` can launch a build and collect only this trace into a
local JSONL file during a hardware reproduction. Mouse simulation does not prove pen behavior.

- `engine.execute {command, params}`: run any engine or UI command by id. Engine commands run directly with their default params and never open a dialog. Use `ui.menu.invoke` for menu-click behaviour, which opens a command's dialog when no params are given. `params` must be a JSON object (omit it or pass `null` for none); an array, string, number or boolean is an error naming the command, in every transport (control channel, `serve`, MCP and the CLI)
- `engine.commands`: list commands with enablement
- `ui.inspect`: full UI state (tool, panels, views, dialogs, windows, window size). The menu tree is not included; use `ui.menu.list`. `view` holds the View/Window/Type preferences: `screen_mode`, `extras`, `show` and `snap_to` flags, `flip_horizontal`, `arrange` (Window › Arrange layout), pixel aspect, font preview size, language options. `perf.timings.gpuInfo` holds the graphics adapter, backend, driver, the backend chosen at launch and why, the canvas renderer (`gpu`/`cpu`) and, after a device loss, `lost` (`help.systemInfo` returns the same as `info`)
- `ui.set {tool?, panels?, dockTabs?, dock?, dockWidth?, colorPanel?, maskTarget?, vectorMaskTarget?, selectionMode?, zoom?, center?, fit?, theme?, brushSize?, brushSection?, brushTab?, brushesView?}`: change UI state; any other field is an error, checked before anything changes (`theme` is `pro`, `proMedium`, `studio`, `studioLight` or `classic`; `selectionMode` is the selection tools' options-bar mode, 0 New, 1 Add, 2 Subtract, 3 Intersect; `brushSection` indexes the Brush Settings sections, `brushTab` 0 = Brush Settings, 1 = Brushes; `dock` is `{order: ["layers", …], heights: {"properties": 180}, collapsed: ["color"]}`, the right-dock groups top to bottom, their heights in points and the groups collapsed to their tab strip; `dockWidth` sets the right dock width in points, clamped to 250..520; `colorPanel` is `{background}`, whether the Color panel edits the background colour)
- `ui.menu.invoke {id, wait?}` / `ui.menu.list`: activate a menu item by id; list the menu tree. A menu item that starts a background job (a filter without a dialog, such as Blur More) replies with the job's result once it has been applied; with `"wait": false` the reply is `{job, pending: true}` at once
- `ui.set` also accepts `gradientBlendMode` (a layer blend mode name, such as `Difference`) and `gradientClassic` (boolean) for the Gradient tool options bar.
- Move options are available in every theme and through `ui.set`: `moveAutoSelect` (boolean), `moveTarget` (`"layer"` or `"group"`) and `moveShowTransform` (boolean). `ui.inspect.toolOptions` returns their saved snake_case state fields. Disabling Auto-Select keeps the current selection on ordinary canvas drags; held Ctrl/Command temporarily enables Auto-Select and the Move tool without changing the saved tool or checkbox. Releasing restores the saved settings; existing gestures and protected text/modal inputs retain their owner.
- `ui.dialog.open {kind, fields?}` (kinds `newDocument`, `about`, `layerStyle {effect?}`, `colorPicker {target: foreground|background}`, `command {command}`) / `ui.dialog.set {dialog, field, value}` / `ui.dialog.confirm {dialog, wait?}` / `ui.dialog.cancel {dialog}`. Like `ui.menu.invoke`, `ui.dialog.confirm` waits for a background job its command starts (a filter dialog's OK) and replies with the result; `"wait": false` replies `{job, pending: true}` at once
  - Layer Style (`layerStyle {effect?}` opens on that effect kind): the fields hold the dialog's whole state, so agents read and drive it like a user. `effects` lists every effect instance in the layer's order as `{id, kind, on, params, fx}` (`fx` is the effect snapshot the dialog loaded; OK edits that snapshot with `params`, so anything the dialog doesn't model survives). `selected` picks the page (`blendingOptions` or an instance id), `preview` (default on) gates the live canvas preview, `p:blendingOptions` edits blend mode/opacity/fill opacity, and `patternList` names the usable patterns. OK replaces the layer's effects in one step (`layer.layerStyle.replace`); Cancel discards. "New Style…" saves the pending state via `style.presets.new {effects}`, a swatch click applies a style preset, and Make/Reset Default use `layer.layerStyle.makeDefault` / `layer.layerStyle.defaultFor`
  - Preferences (`ui.menu.invoke {id: "edit.preferences.interface"}`) edits the sections in its `values` field. `ui.dialog.apply {dialog}` saves those values through `prefs.set` and keeps the same dialog and section open. `ui.dialog.confirm` saves and closes; `ui.dialog.cancel` discards only edits made since the last successful Apply. Invalid values return an error without closing the Apply dialog or changing the saved preferences. Settings marked for the next launch still require a restart.
  - Edit › Fill… (`ui.menu.invoke {id: "edit.fill"}`, Shift+F5, Shift+Backspace) opens the Fill dialog; its fields are `edit.fill`'s params (`contents`, `color`, `pattern`, `colorAdaptation`, `mode`, `opacity`, `preserveTransparency`), and OK remembers them in the preferences (`dialogs["edit.fill"]`).
  - A pixel tool pressed on a type, shape, Smart Object or fill layer (e.g. through `ui.pointer`) opens the "Rasterize?" prompt instead of painting: a dialog with `__rasterize` (`type|shape|smartObject|fill`), `message`, `layer`, `tool` and `at`. `ui.dialog.confirm` runs the `layer.rasterize.*` command and then paints at `at` (two history states, `{"rasterized", "painted"}`); `ui.dialog.cancel` does nothing.
- `ui.window.open {document?}` / `ui.window.close {window}`: float a document or return the entire floating window to the docked tabs
- `ui.window.merge {source, target}` combines two floating document windows. `ui.window.selectTab {window, document}` selects a document index within the window
- `ui.pointer {events: [{kind: down|move|up, x, y, pressure?, tiltX?, tiltY?, rotation?}], modifiers?, button?}`: drive the active tool in document coordinates (pressure 0..1, tilt in degrees -90..90, barrel rotation 0..360: a simulated pen). Modifier flags (`shift`, `alt`, `command`, `ctrl`, `space`) go either at the top level or grouped under `modifiers`; when `modifiers` is present, top-level flags are ignored. `space: true` holds Space (the Crop frame, marquee, lasso or shape being drawn then moves instead of growing). `button: "right"` (or `"secondary"`) is the right button: with the Move tool (or `command: true` with any tool) it opens the canvas layer menu (`layerMenu` in `ui.inspect` lists the layers there, topmost first; select one with `layer.select`); with Marquee, Lasso, Magic Wand, Object Selection, or Pen it opens a tool context menu (`canvasToolMenu` in `ui.inspect`, with ordered command ids, separators, and enabled states); with a painting tool it opens the Brush Preset picker, or erases with Preferences › Tools › Right-click with painting tools = erase. The menus open at the screen position of the pressed document point. Use `ui.context.choose {id}` for enabled tool-context actions. The Pen menu is documented in `docs/context-menu-parity.md`. With a Color Picker as the top dialog, `down` and `move` sample the image into its new colour instead (its eyedropper, like a click on the canvas) and the tool is not driven.
  - Magnetic Lasso (`tool: "magneticLasso"`): a `down`/`up` pair is a click. The first sets the first fastening point (its modifiers set the selection mode); later clicks fasten a point, or close the border on the first point. `move` events trace the border with or without a button held, fastening points by themselves; with `alt: true` a click draws a straight segment and a drag a freehand one. `ui.inspect` shows the border in progress under `magnetic` (`path`, `anchors`, `live`, `mode`). `ui.key` Enter closes it along the edges, Backspace removes the last fastening point, Escape cancels. To select along edges in one call instead, use the `select.magneticLasso` command with rough points around the shape.
- Move with a pixel selection: `ui.pointer` with `alt: true` at `down` copies only the selected pixels on the current layer; add `shift: true` to constrain the drag horizontally/vertically. Release commits one undo step, preserves source pixels, and moves the selection to the copy. With no pixel selection, Alt-drag retains whole-layer duplication. `select.float` accepts `copy: bool=false` on its first call; later offsets retain that mode, and `select.drop` commits it.
- Painting pointer modifiers (local customization): Shift-click connects to the previous painting endpoint; held Shift-drag constrains the new stroke to horizontal/vertical. Ctrl temporarily invokes Move and Auto-Select from an idle painting tool. The Gradient tool retains its Shift 45° snapping. During an already started freehand lasso, held Ctrl uses polygon segments; releasing Ctrl restores freehand. Idle Ctrl invokes Move. Alt/Shift/Shift+Alt retain subtract/add/intersect intent.
- Layers panel clipping: hold Alt and left-click the narrow boundary between two sibling layers (from their thumbnails through their names) to create/release a clipping mask on the upper layer. Ctrl retains layer selection and thumbnail-transparency selection. The Layer menu and its Ctrl+Alt+G shortcut toggle create/release; explicit engine `layer.createClippingMask` and `layer.releaseClippingMask` calls retain their separate meanings.
- `ui.key {key, command?, shift?, alt?, ctrl?}` (flags may also be grouped under `modifiers`): press and release a key, e.g. `{"key": "ArrowLeft", "shift": true}`
- `ui.type {text}`: type text (goes to the focused widget, or to the canvas while the Type tool is editing)
- `ui.resize {width, height, panel?}`: resize the main window, or an existing visible native floating panel selected by container id (same selector as screenshots). Dimensions are 1..16384 points; panel requests are clamped to the host's 250×180 minimum, matching pointer resizing. A closed/retracted panel is an error and stays closed.
- `ui.gpu.simulateLoss {error?}`: act as if the wgpu device was lost (or reported an error with `error: true`). The app switches to the CPU image compositor for the rest of the session and shows the same recovery warning as on a real loss. `gpuFallbackNotice` in `ui.inspect` contains the reason while the warning is open. Keep Using CPU saves CPU compatibility for the next launch; Retry GPU saves GPU mode and asks the user to save and restart. The window renderer still requires a working graphics or software adapter. Returns `wasActive` and `gpuInfo`. For testing the fallback
- `ui.screenshot {path?, focus?, window?, dialog?, panel?}`: capture the main window (PNG) by default.
  Select an open native document window with its `window` id from `ui.inspect`, or the native
  unsaved-changes confirmation with `dialog: "discard"`; the selectors are mutually exclusive.
  Desktop v45 also accepts `dialog: "active"` for the top settings/auxiliary modal,
  `dialog: "menu"` for the deepest menu-bar level, and `dialog: "chromePopup"` for the
  workspace/tool/shape/alignment popup. These select the independent native surface;
  Desktop v47 accepts `panel: <container id>` from `ui.inspect.dock.containers` for a
  displayed floating panel stack. A retracted/closed stack returns an error without reopening
  it. `panel`, `window` and `dialog` are mutually exclusive.
  use an OS-level window capture separately to verify actual overlap and stacking.
  Missing/closed windows, unknown dialogs and embedded viewport selectors return an error.
  This captures one viewport's rendered surface, not the desktop's native window stacking.
  With no path the reply contains
  base64 PNG data; a path is relative to the automation write root. Raises the window first
  (default) because occluded macOS windows stop rendering
- `ui.focus`: bring the main window to the front
- `app.open {path}` / `app.save {path}`: relative file I/O through the configured automation roots (`app.open` reads under the read root, `app.save` writes under the write root; absolute paths, `..` and paths escaping the root are refused, and both fail closed when no root was granted). Both reply with `warnings` (import/export notes such as "adjustment layer flattened"; `[]` when none), also shown to the user in the status bar and as a notice (`notices` in `ui.inspect`); `app.open` also returns the `path` and document `name`, `app.save` the `path` written. `app.save` without `path` writes back only to the document's own PSD, PSB or `.pcraft` file, like File › Save. Automation opens and saves never fire script events. Use these two rather than `file.open`, `file.save`, `file.saveAs` or `file.saveACopy`, which the control channel refuses (see [Engine commands](#engine-commands))
- `app.quit`

## Engine commands

Change the UI language without restarting with `prefs.set`:
`{"path":"interface.language","value":"fr"}`. Supported codes and preview/apply behaviour
are documented in [UI localisation](localization.md). `prefs.get` and the existing preference
store expose and persist the same setting; scripts keep using canonical command IDs.

`engine.execute` runs any command by id. `engine.commands` (or the engine command `command.list`) lists them all, with labels, menu paths, shortcuts, a parameter description, and whether each is currently enabled. Examples:

| Command | Params |
|---|---|
| `file.new` | `{"width":1920,"height":1080,"mode":"rgb","depth":8,"background":"white"}` |
| `layer.new.layer` | `{"name":"Ink"}` |
| `layer.select` | `{"layer":id,"mode":"replace\|toggle\|range\|add"}`: ⌘-click = toggle, ⇧-click = range; `document.inspect` reports `selectedLayers` and a per-layer `selected` flag |
| `channel.target` / `channel.setVisible` | Channels panel target and eyes (`"composite"`, colour name, alpha index or name, `"quickMask"`). `document.inspect` (and `channel.list`) report `channels`: composite/colour/alpha rows with visibility, channel options, `quickMask`, `target`. Pixel commands without a `target` param follow the targeted channel |
| `layer.setProps` | `{"layer":id?,"name":…,"visible":…,"opacity":0..1,"blend":"Multiply"}` |
| `layer.setExpanded` | `{"layer":id?,"expanded":bool?,"all":bool?}`: open/close a group in the Layers panel (no `expanded`: toggle; `all`: every group). A view change saved with the document (PSD open/closed folder), not an undo step; `document.inspect` reports `expanded` on groups |
| `layer.newAdjustmentLayer.hueSaturation` | `{"hue":30,"saturation":10}` |
| `paint.stroke` | `{"points":[[x,y,pressure],…],"size":20,"color":"#ff0000"}` |
| `select.rect` | `{"x":0,"y":0,"width":100,"height":50,"mode":"add","ellipse":false}` |
| `document.inspect` | `{}`: layer tree, history, selection bounds |
| `document.pixel` | `{"x":10,"y":10}`: composite RGBA |
| `type.hitTest` | `{"layer":id?,"x":px,"y":px}`: character under a document point. No `layer` picks the topmost visible type layer there. Result `{"layer","index","line","inside"}` |
| `type.caret` | `{"layer":id?,"index":char}`: caret segment in document pixels, `{"index","line","segment":[[x,y],[x,y]]}` (rotated and vertical type included) |
| `type.navigate` | `{"layer":id?,"index":char,"move":"wordPrev\|wordNext\|linePrev\|lineNext\|lineStart\|lineEnd\|start\|end","x":px?}`: neighbouring caret. `x` keeps the column across line moves. Result `{"index"}` |
| `actions.list` | `{}` → `{actions:[{name, steps}], recording}` (the name being recorded, or null) |
| `actions.get` | `{"action": name or index}` → `{name, steps:[[id, params], …]}`, the shape `file.automate.batch` and droplets take |
| `actions.record` | `{"name":"Red"}` starts a new action (default name `Action N`). `{"action": name or index}` appends to one that exists |
| `actions.stop` | `{}` → `{action, steps}`. Copies replayable journal entries since `actions.record` (queries and `actions.*` omitted) |
| `actions.play` | `{"action": name or index, "from": step?}`. `from` and `failed.step` are 0-based. Returns `{action, ran, failed?:{step, id, error}}` and still returns ok when a step fails, so a partial run is reported. Leaves one history step per step that ran. Refuses to play while a play is already running. On an untrusted session each step is authorized the same way as a top-level command |
| `actions.delete` | `{"action": name or index}` → `{deleted}`. Refused while recording |

UI-level commands (`view.zoomIn`, `window.theme.pro`, `edit.search`, …) are also accepted by `engine.execute` and `ui.menu.invoke`.

Rotate View: `view.rotate {angle: degrees}` sets clockwise view rotation without changing document pixels; `view.rotate {}` selects the R tool, and `view.resetRotation {}` restores zero degrees. `ui.inspect.views[].rotation` reports the angle. The options bar supports 15-degree Shift snapping during pointer drags and rotating all windows.

Workspace management (v41): `window.workspace.newWorkspace {name}` captures a named layout; `window.workspace.save {}` updates the current custom workspace; `window.workspace.rename {name}` renames it; `window.workspace.select {name}` restores it. `window.workspace.export {path}` writes a PhotoCraft workspace JSON under the authorized automation write root; `{dataOnly:true}` returns the envelope without writing. `window.workspace.import {path}` reads under the authorized read root, or `{data: envelope}` imports the supplied JSON. Import collisions get a numbered name. Native UI import/export uses file dialogs. `ui.inspect` exposes `workspace`, `dock` and `dockTabs`.

`layer.new.group {name?,empty?}` groups multiple selected layers automatically; `empty:true` explicitly makes an empty group. `layer.setLabel {color}` labels selected layers and all descendants of selected groups as one undoable edit; `none` clears labels. Layer-tree inspection includes each layer's `label`.

Editable color groups use `swatch.presets.list {}`, `swatch.presets.edit {action, ...}` and `swatch.presets.select {group?, preset, target?}`. Edit actions include `newGroup`, `renameGroup`, `deleteGroup`, `selectGroup`, `add`, `update`, `delete`, `move`, and `import`. `engine.commands` documents their parameters. Groups live in preferences and are shared by the Color panel and Swatches tab; they are not document edits.

Commands that read or write files by path, instead of through the automation roots, are refused with "automation command `…` uses ambient filesystem paths and is disabled; use capability-scoped document methods". That covers every `file.*` command except `file.new`, the `file.close*` commands and a few path-free ones such as `file.fileInfo`, so `file.open`, `file.save`, `file.saveAs` and `file.saveACopy` always fail here: open and save with `app.open` / `app.save`. Path parameters of other commands (`layer.exportAs {path}`, `filter.distort.displace {mapPath}`, preset imports, and plug-in install/reload) are refused the same way. `prefs.set` rejects whole-preference updates and file-backed sections (`colorSettings`, `scriptEvents`, `historyLog`, `plugIns` and `scratchDisks`) so automation cannot configure ambient file access indirectly. The desktop app also refuses `image.mode.*`, which can load the colour profiles set in its preferences. The rules are in `crates/automation/src/workspace.rs`.

`type.editText` starts inline editing of the active type layer and selects all its text, like
double-clicking its thumbnail in Layers. Text input, Commit and Cancel use the existing Type tool
editing session; non-type layers return an error without changing the tool or document.

### Background jobs (#210)

Long commands (every `filter.*`, `edit.contentAwareFill`, `edit.contentAwareScale`, `file.automate.photomerge`, `brush.presets.importAbr`) and file opens run as background jobs in the desktop app: the window keeps drawing, the status bar shows progress with a Cancel button, and jobs that lock the active document show a modal progress dialog (Esc cancels). `engine.execute`, `ui.menu.invoke` and `ui.dialog.confirm` still wait for the result by default; pass `"wait": false` to get `{job, pending: true}` at once, then poll `jobs.list` (`state`: running, done, failed, cancelled; `progress` 0–1; the result or error) and stop it with `jobs.cancel {job}`. A cancelled or failed job leaves the document unchanged. While a job runs, commands that would edit its document fail with "… is still running on this document". `ui.inspect` reports `jobs` (running jobs, opening files). Set `PHOTOCRAFT_INLINE_JOBS=1` to run everything inline.

## Preferences

Preferences (Edit › Preferences, grouped like Photoshop's dialog sections) live in the engine, so
the same commands work in the app, the CLI and headless MCP. Paths are dotted camelCase keys:
`<section>.<key>`, with sections `general`, `interface`, `workspace`, `tools`, `historyLog`,
`fileHandling`, `export`, `performance`, `scratchDisks`, `cursors`, `transparencyAndGamut`,
`unitsAndRulers`, `guidesGridAndSlices`, `plugIns`, `type`, `enhancedControls`, `rawDefaults`,
`integrations`, plus `shortcuts.<command id>`, `menus` (`hidden`, `colors.<id>`), `toolbar`
(`hidden`, `order`) and `colorSettings` (Edit › Color Settings).

| Command | Params |
|---|---|
| `prefs.get` | `{"path":"performance.historyStates"}`; no path returns everything |
| `prefs.set` | `{"path":"cursors.painting","value":"precise"}` or `{"values":{"unitsAndRulers.rulers":"cm","guidesGridAndSlices.gridColor":"#ff8800"}}`. Values are validated (choices, ranges, `#rrggbb` colours, shortcut syntax); a batch applies all or nothing. A section path takes an object and merges it key by key |
| `prefs.reset` | `{"path":"performance"}` (a section or key); no path resets everything |
| `edit.preferences.<section>` | the section's values; in the app (no params) it opens the Preferences dialog on that section |
| `edit.keyboardShortcuts` | `{"set":{"edit.fill":"Cmd+Shift+F"},"reset":true\|["id",…],"removeConflicts":true,"filter":"blur","list":false}`: returns overrides, matching commands and conflicts. A shortcut moved to another command is removed from its old owner unless `removeConflicts` is false. `""` removes a shortcut, `null` restores the default. The held temporary tools are bindable too: `tools.temporary.hand` (Space; also repositions a selection being drawn), `tools.temporary.zoomIn` (Cmd+Space), `tools.temporary.zoomOut` (Cmd+Alt+Space); they list with `"hold": true`. In the app it opens Keyboard Shortcuts and Menus |
| `edit.menus` / `edit.toolbar` | `{"hide":["edit.fade"],"show":[…],"color":{"edit.fill":"red"},"reset":false}` / `{"hidden":["Sponge"],"order":[…]}` |
| `edit.colorSettings` | `{"workingRgb":"display-p3","workingCmyk":"coated-cmyk","workingGray":"sgray","policyRgb":"preserve\|convert\|off",…,"askOnMismatch":true,"intent":"perceptual","bpc":true}`; honoured when opening files (`file.openAs`, the app's File › Open) and by Image › Mode and "working" profile specs. `color.profileMismatch {"action":"preserve\|convert\|discard\|assignWorking"}` answers the mismatch prompt |

Values the app honours live: history states (every open document), effect-cache budget, interface
theme, canvas colour and border, checkerboard size and colours (CPU and GPU canvas), gamut warning
colour and opacity, guide/grid/smart-guide colours and styles, grid spacing and subdivisions, ruler
units (rulers, Info panel, Image Size default unit), image interpolation (Image Size default),
painting and other cursors, zoom with scroll wheel, Use Shift Key for Tool Switch, keyboard
shortcuts, hidden and coloured menu items, autosave interval and crash recovery, and the history
log text file. GPU on/off and the GPU tile size apply at the next launch.

The desktop app stores them in `preferences.json` in the platform config directory (macOS
`~/Library/Application Support/Photocraft`, Windows `%APPDATA%\Photocraft`, Linux
`$XDG_CONFIG_HOME/photocraft`; override with `PHOTOCRAFT_CONFIG_DIR`); autosaves go to its
`Recovery` folder, and the window size and position, the dock width and floating-panel geometry
to `ui.ron` beside it (a file holding values that would crash startup is discarded). In portable mode (a `portable.txt` or `PhotoCraft.portable` file beside the
executable, as in the Windows portable zip) that directory is `PhotoCraftData` next to the
executable instead. The web build keeps them in `localStorage`. A save writes only the values
this instance changed since it last loaded or saved them over what storage holds now, so a second
browser tab (or app window) never reverts the other's changes; for a value changed in both, the
latest save wins. A failed write stays pending and is retried (after 2 s, doubling up to 30 s, and
sooner after a further change); the status bar reports the first failure and a notice a
persistent one.

User and imported (`.abr`) brush presets live in the config directory's `Presets` folder: one
`.pcbrushes` JSON file per preset group, content-addressed tip bitmaps under `tips/`, and an
`index.json` with the group order and deleted built-ins (see `photocraft_engine::preset_store`).
The store loads in the background at launch and syncs after every brush preset change; built-ins
are never written. The Actions list is `actions.json` in that same folder and survives a restart.
Headless CLI/MCP sessions and the web build keep brush presets and the action list for the session
only, unless a store is attached. Gradient presets (including imported `.grd` groups) persist with
the preferences.

## Snapping

With View › Snap on, tool gestures snap to the View › Snap To targets (guides and grid while they
are shown, layer edges and centres, document bounds and centre, selection edges) within 8 screen
pixels: Move tool drags (the moved layers' bounds), marquee, crop, shape, type-box and pen points,
Free Transform handles and drags inside the box, and guides. Holding Ctrl disables snapping for
the drag. With View › Show › Smart Guides on, the Move tool also snaps to other layers and draws
magenta alignment lines. `ui.pointer` drives the same code, so agents get identical results.

## MCP bridge

`photocraft-automation` provides an MCP server built on the official Rust SDK (`rmcp`). It runs in one of two modes:

- **Headless** (`photocraft-cli mcp`): an in-process `photocraft_engine::Session`. There is no window.
- **Bridge** (`photocraft-cli mcp --bridge 127.0.0.1:7878 --control-token-file <path>`): every tool is forwarded to a running `photocraft --control 7878 --control-token-file <path>` over this protocol, so agents see and drive the live app.

The bridge keeps one authenticated TCP connection open. It reconnects and authenticates once if a request fails, and it skips reply lines whose `id` doesn't match the request (for example, stale replies to requests that timed out). It only accepts loopback addresses, because the app only listens on loopback. Supply its bearer token with `--control-token-file`, `--control-token`, `PHOTOCRAFT_CONTROL_TOKEN_FILE`, or `PHOTOCRAFT_CONTROL_TOKEN`:

```sh
photocraft-cli mcp --bridge 127.0.0.1:7878 \
  --control-token-file /private/path/photocraft-control.token
```

How each MCP tool maps onto control methods in bridge mode:

| MCP tool | Control method |
|---|---|
| `command_run {id, params, wait?}` | `engine.execute {command: id, params, wait}` |
| `jobs_list` / `jobs_cancel {job?}` | `jobs.list` / `jobs.cancel {job?}` |
| `command_list {filter?, enabled_only?}` | `engine.commands` (filtered by the MCP server) |
| `doc_new {…}` | `engine.execute {command: "file.new", params}` |
| `doc_inspect` | `engine.execute {command: "document.inspect"}` |
| `doc_open {path}` | `app.open {path}` |
| `doc_save {path}` / `doc_export {path}` | `app.save {path}` |
| `doc_render_preview {max_side?}` | `ui.screenshot`, returned directly as PNG image content |
| `session_list`, `ui_inspect` | `ui.inspect` |
| `ui_screenshot {max_side?}` | `ui.screenshot`, returned as PNG image content |
| `ui_pointer {events, modifiers?, button?}` | `ui.pointer` (other arguments are an error) |
| `ui_menu_invoke {id}` | `ui.menu.invoke` |
| `ui_set {fields}` | `ui.set` |
| `control_call {method, params}` | any method, passed through unchanged |

`doc_select` and `doc_close` work only in headless mode. The `ui_*` tools and `control_call` work only in bridge mode; in headless mode they return a tool error that explains how to start bridge mode.

**Security note:** TCP control uses a bearer token, not client identity or general per-method
authorization. A client that possesses the token receives the non-filesystem control surface,
including UI input, command execution, and application control. Keep token files private, do not
commit or log tokens, and do not pass a token directly on a shared system where process command
lines are visible. The protocol is unencrypted and must remain on loopback; do not tunnel or proxy
it to an untrusted host.

Filesystem access fails closed unless launch-time read and/or write roots are granted with
`--automation-read-root` and `--automation-write-root` (or
`PHOTOCRAFT_AUTOMATION_READ_ROOT` / `PHOTOCRAFT_AUTOMATION_WRITE_ROOT`). Request paths must be
non-empty, forward-slash relative paths beneath the applicable root. Absolute paths, parent
traversal, alternate separators, drive/device/stream prefixes, malformed components, and link
escapes are rejected before file effects. Read and write authority are independent; the parent of
a new output file must already exist. Engine commands that still use ambient filesystem paths are
disabled for automation until they are migrated to the same capability interface. Interactive
desktop file pickers retain normal user-selected access.

## Headless server

`photocraft-cli serve` keeps one headless engine session (no window, no GPU) and answers the same
JSON-lines envelope on stdio, or on `127.0.0.1:<port>` with `--port <port>` (loopback only; each
authenticated connection shares the session). TCP uses the same first-frame `auth` exchange and
token options as desktop control. Stdio does not require this TCP handshake because access is
inherited from the process pipe. It is the fastest way for a script or agent to make many edits:
no MCP framing, no app start-up per command. Configure its file access with the same
`--automation-read-root` and `--automation-write-root` flags. Implementation:
`crates/automation/src/rpc.rs`.

| Method | Params |
|---|---|
| `engine.execute` | `{command, params?, wait?}`: any engine command (`wait: false` starts a long one as a background job: `{job, pending}`) |
| `jobs.list` / `jobs.cancel` | `{}` / `{job?}`: background jobs; cancel one or all. Every request (and MCP tool call) first applies the jobs that finished, so `doc.save`, `doc.inspect`, `doc.render` and `session.list` include a finished job's result without polling `jobs.list` first |
| `engine.commands` | `{filter?}`: registry with params docs and enablement |
| `session.list` | open documents and the active index |
| `doc.open` / `doc.new` | `{path}` / `file.new` params |
| `doc.save` | `{path?, format?, quality?, index?}` (`.pcraft` native, else export by extension). Without `path` only a PSD, PSB or `.pcraft` document is written back to its own file, in its own format; anything else is an error and the file is left unchanged |
| `doc.inspect` | `{index?}`: same JSON as `document.inspect` |
| `doc.render` | `{index?, maxSide? (1024; 0 = full), path?}`: PNG to `path`, else `{mime, base64}` |
| `doc.select` / `doc.close` | `{index}` / `{index?}` |
| `batch` | `{steps: [{command, params?, wait?} \| {method, params?}], stopOnError? (true)}` → `{completed, failed, results}` (a step with `wait: false` starts a long command as a background job, like `engine.execute`) |
| `methods` | the list above |

```sh
printf '%s\n' \
  '{"id":1,"method":"doc.open","params":{"path":"in.jpg"}}' \
  '{"id":2,"method":"batch","params":{"steps":[{"command":"image.adjustments.invert"},{"command":"filter.blur.gaussianBlur","params":{"radius":3}}]}}' \
  '{"id":3,"method":"doc.save","params":{"path":"out.png"}}' | \
  photocraft-cli serve --automation-read-root /work/project --automation-write-root /work/project
```

The MCP server has the same batching as the `command_batch` tool (`{steps:[{id, params, wait?}], stop_on_error}`),
in headless and bridge mode. A step with `wait: false` returns `{job, pending}` at once, as `command_run`
does; later steps that edit the same document fail with a message naming the job until it ends.

## Transport limits

The desktop and headless TCP listeners currently enforce:

- a 1 MiB maximum encoded request line;
- an 8 MiB maximum encoded JSON reply, including the newline;
- at most 16 simultaneously serviced connections per listener;
- a 30-second socket read/write timeout;
- at most 256 steps in a headless `batch` or MCP `command_batch` request.

An oversized line, excess connection, unauthenticated request, or unauthorized filesystem path is
rejected before command dispatch or file effects. The headless JSON-lines stdio server also
enforces the request and reply byte ceilings; MCP over stdio (`photocraft-cli mcp`) does not
cap request bytes, because the MCP SDK reads its own request lines (only MCP tool results are
checked). A TCP connection is closed after an oversized
line; on stdio an oversized or non-UTF-8 line gets one error reply (`id: null`), the rest of that
line is skipped without being dispatched, and the session and its open documents keep serving. MCP tool results are checked as encoded JSON,
including the text/image content envelope, and the MCP bridge bounds incoming desktop replies.
A `batch` or `command_batch` stops at the first step whose result no longer fits the reply budget
(that step may have run; later ones do not). MCP charges each result at its size escaped inside
the text content, so the reply still lists `completed`, `failed` and every result so far, ending
with the budget error.

Headless automation previews (`doc.render` / MCP `doc_render_preview`) allow a maximum requested
edge of 2048 pixels and a source document of at most 67,108,864 pixels. `maxSide: 0` (MCP
`max_side: 0`) still means full size, but fails if the document's longest edge exceeds 2048.
PNG results are capped at 5 MiB before base64 encoding or writing a rendered file. Preview
dimension/source checks run before compositing; the encoded-PNG check runs after encoding.
Explicit trusted-local CLI rendering keeps its existing behavior.

Batch replies have an aggregate byte budget with space reserved for the outer reply and ID.
Exhausting it stops later steps even when `stopOnError` is false. A result can exceed the reply
budget after an edit has run: the error says the operation may have completed. Earlier steps
are not rolled back; inspect state before retrying. The MCP bridge drops an oversized incoming
reply without automatically retrying the operation. Bridged screenshots are decoded with
8192-pixel edge, 16,777,216-pixel, and 64 MiB allocation ceilings, even without downscaling.

These ceilings do not implement explicit JSON-depth policy, total session/document-memory
accounting, compositor scratch-space accounting, command cancellation/duration limits, or
general per-method capabilities. Desktop screenshot capture/encoding and document import/export
still need their own operation budgets; the desktop reply ceiling applies after the UI creates
its response. A bounded output does not imply bounded command cost.

### Rendering modes

`performance.renderingMode` accepts `auto`, `gpu`, or `cpu`. Automatic is the default for new
settings; older `useGpu: false` or `gpuBackend: cpu` preferences continue to select CPU mode
until an explicit mode is saved. Changes apply at the next launch. Automatic and GPU both
fall back on graphics errors rather than risk documents. CPU compatibility composites images
on the CPU and prefers software window adapters, when available. macOS still uses Metal for
the window. A failed window renderer initialization retries once in CPU compatibility mode;
a driver process crash is detected by the startup marker on the next launch.

### Camera Raw dialog

The Masks page supports persistent radial center/four-edge handles and linear
endpoints/midpoint. `cameraRaw.maskEditor` exposes `selected`, `editing`,
`overlay`, `placing`, `dragging`, geometric `shape`, and
`handles[{kind,normalized,position}]`; screen positions use the actual
`previewRect`. A loaded radial/linear shape starts in edit mode when selected,
without redrawing it; only a newly created shape enters first-placement mode.

`ui.menu.invoke {"id":"filter.cameraRaw","params":{}}` opens Camera Raw on the active
RGB/Grayscale layer. `params: {"smartFilter": {"layer": id, "index": i}}` opens it on an existing
Camera Raw smart filter instead (as double-clicking the filter in the Layers panel does): the
stored settings over the pixels below that filter, previewed through the filter mask; commit
then runs `layer.smartFilter.setParams` with every setting. `params.ui` accepts `set` (filter settings), `before`, `scope`, `view`, `commit` and
`cancel`. All parts of one request are validated before any is applied; a rejected request
leaves the settings, view state, preferences and document unchanged (and closes a dialog it
opened). Unknown `ui` or settings properties, non-boolean `before` / `commit` / `cancel`, and
`commit` together with `cancel` are errors. Point curves (`pointCurve`, `pointCurveRed`,
`pointCurveGreen`, `pointCurveBlue`) are empty or 2–16 finite points in 0–255 with inputs at
least one level apart. Commit dispatches one `filter.cameraRaw` engine command; a failed commit
keeps the dialog open for correction. Nothing else writes document history.

`params.ui.tab` switches the right-side icon page among `edit`, `masks`, `presets`,
`colorSpaces`, `colorLookup` and `filmSimulation`.
Switching preserves pending filter settings, the selected mask and preset form state;
it does not render a new adjustment or add history. `ui.inspect.cameraRaw.tab` and
`tabs` expose the active page and actual button/content rectangles. Only the Masks
page edits masks on the preview; other pages retain preview pan/zoom behavior.

On the film page, `ui.inspect.cameraRaw.filmControls.search` locates the search
field. `stockCount` counts all 47 profiles, excluding the off option. The first
entry in `groups` is the favorites section above the adjustments. Each group
reports `id`, `label`, `rect`, `open` and `count`. Expand a group before targeting
its thumbnails. The legacy `favoriteFilter` now points to the favorites header
and `favoritesOnly` stays false.

The `options` array includes the off option and the cards in open groups.
A favorite may appear both in favorites and in its original group. Match
`group` and `stock` together. Each card reports a localized `label`, a `favorite`
flag, a selection rectangle `rect`, a `thumbnail` and a separate `star` target.
Rectangles use viewport points as `[left, top, right, bottom]` and are null
when fully clipped. Clicking a star does not apply the film.

Native slider edits run their proxy development off the UI thread. Control requests remain
synchronous by default; set `params.ui.async: true` to exercise the same bounded, latest-wins
queue. `previewPending`, `previewError`, and `requestedRevision` describe it; `previewRevision`
advances only when pixels and histogram are installed together. After the last request,
scheduled frames finish it without another pointer event. Full-resolution detail is deferred
until parameters have settled for 200 ms and must match the displayed proxy revision.

Imported PSD Camera Raw filters whose processing settings are all mapped or neutral use this
same editor. `params.__cameraRawPsd` is reserved import/export metadata: preserve it when editing
stored parameters. Other processing fields or versions remain opaque Photoshop filters. See
[PSD Smart Filters](camera-raw-histogram.md#psd-smart-filters) for the supported settings and export
limits.

The response and `ui.inspect.cameraRaw` contain:

- `histogram`: `source` (`before` | `after`), `size`, `approximate`, 256-bin `red` / `green` /
  `blue`, `samples`, `transparent`, `invalid`, per-channel `underflow` / `overflow`, and exact
  endpoint counters `shadows` (≤0) / `highlights` (≥1). Counts describe the bounded preview
  proxy in its RGB sample domain, not full-resolution or ICC display-gamut statistics.
- `previewRevision` (advances only when the proxy is re-developed), `renderMs`, `histogramMs`
  (CPU only; zero on WebAssembly).
- `curveState` (`selected`, `drag`) and `curveRect: [left, top, right, bottom] | null` (null while
  the Curve section is closed). Changing `set.pointCurve` cancels a stale gesture.
- `scope` (the view state below), `hasScopeSelection`, `vectorscope` (`bins`, `samples`,
  `before`, `selectedRegion`) or null, `scopeMs`, `scopeRevision`, `overlayRevision`.
- `pointerReadout` and `samplerReadouts`: `position`, `space` (`rgb` 0–255 in the preview sample
  space, or `lab` through the document ICC profile → D50), `values`, `alpha`; null on invisible
  pixels.
- `hoverSample`: `position`, `rgb` (histogram domain) and `hueSaturation` (turns, 0–1; only
  while the vectorscope is shown), or null.
- `hoveredZone`, `previewRect`, `scopeRect`, `vectorscopeRect`.
- `view` (`zoom: null` for fit, or a numeric factor where 1 = 100%, `center: [u,v]`,
  `hand`), `zoom` (effective factor, null before layout), `sourceSize`, `viewportRect`.
  At 100%, one source pixel maps to one physical display pixel, including on HiDPI displays.
- `previewApproximate`, `detailPending`, `detailError`: whether the visible image still uses
  the proxy, whether full-resolution refinement is running, and any refinement error.

`params.ui.view` changes navigation only: `zoom: "fit" | 0.0001..=16`, `center: [u,v]`
(finite coordinates in 0..=1, clamped to keep the image within view), `hand: bool`. Fit recentres
and follows window resizing; navigation resets when opening a different Camera Raw dialog.
Invalid mixed requests are atomic, just like scope and filter settings. View requests do not
re-develop the proxy or change filter parameters/history.

With the Zoom tool (Z), click toggles Fit / 100%; click-drag right/left scrubs in/out.
Ctrl-drag (Command on macOS) fits a rectangular region. H selects Hand; Space temporarily pans,
including while placing colour samplers. Alt/Option + wheel zooms at the pointer; an unmodified
wheel pans. Pinch zooms. Ctrl/Command +/- zoom, 0 fits, and Alt/Option + Ctrl/Command + 0 shows
100%; Ctrl/Command+Shift-click also selects 100%. Right-click opens Fit / 100% / preset
percentages. Tool double-clicks fit the image.
Text fields retain their keys and wheel gestures over the settings panel still scroll it.

The proxy remains the fast path while changing settings. Where more source pixels are needed,
Camera Raw lazily refines with the **same engine Camera Raw pipeline** at pixelScale=1 and the
same selection/filter-mask coverage. Native refinement runs off the UI thread (one revision at
a time); stale results are discarded. Only a bounded visible crop is uploaded to the GPU, and
pan/zoom reuse developed pixels. Before and neutral settings read the original pixels directly.
Absurd proxy domains (over 512 MP, including distant sparse off-canvas pixels) are rejected
before reading pixels. Full-resolution refinement is capped at 64 MP to bound the existing full-image engine pipeline;
above that it explicitly reports unavailability and keeps the proxy. Oversized viewport crops
also retain the proxy. Without a browser worker, wasm explicitly retains the filtered proxy
rather than block its UI; Before and neutral settings still crop the original source pixels.
The histogram and vectorscope continue to analyse the bounded proxy; readouts and clipping
warnings use the full-resolution pixels once refinement is visible.

`params.ui.scope` changes presentation only: `shadows` / `highlights` (clipping warnings, U / O),
`lab`, `samplerTool` (S), `vectorscope`, `selectedRegion` (requires a document selection),
`redRight`, `hideSkinLine`, `floating`, `floatingRect: [left, top, right, bottom]` (200×150 to
4096×4096 points), `sample: [u,v] | null`, and the probe list: `samplers: [[u,v], …]` replaces it,
or `clearSamplers: true`, `removeSampler: index` and `addSampler: [u,v]` edit it, applied in that
order (the two forms can't be combined). Coordinates are normalized to the displayed proxy; at
most nine probes. `tone: {zone: "blacks|shadows|exposure|highlights|whites", delta}` adjusts the
same parameter as a histogram drag (`reset: true` sets it to 0); Exposure clamps to ±5 stops, the
others to ±100.

Hover, probe movement, theme changes and panel resizing never re-develop the image; Before/After
and region changes rebuild only the dependent analysis. Display options and the floating panel
geometry persist in preferences `dialogs["filter.cameraRaw.scope"]`; probes and vectorscope
visibility reset when the dialog opens. HDR scopes are not implemented. See
[camera-raw-histogram.md](camera-raw-histogram.md).

### Color panel display (custom v9)

`ui.set` accepts `colorPanel: {background: false, mode: "wheel"}`. Display modes are
`hueCube`, `brightnessCube`, `wheel` (default), `gray`, `rgb`, `hsb`, `cmyk`, `lab`, and `web`.
Changing mode does not change the active color. Editing dispatches `tools.setColors`.
CMYK uses the embedded document CMYK profile where available, otherwise the built-in coated
CMYK profile. Lab is D50. Web sliders snap the edited channel to multiples of 51.
The color mode and Current Tool Only choice are saved with the remembered panel layout.

### v42 layer reordering

`layer.moveTo {layers:[id,...], target:id, position:"above"|"below"|"into"}` moves the specified rows as one atomic block, ordered by the document stack. An explicit `layer:id` remains the single-layer form; omitting both uses the current selection. `layer` and `layers` are mutually exclusive. Ancestors carry selected descendants once; invalid targets and cycles return an error without a partial move. The Layers-panel drag release uses the batch form for a selected row.

New authored layers inherit their actual direct parent folder's label. Copies/imports keep their metadata; this is a creation policy, not a perpetual parent-child label binding.

### v42 native brush picker control

`ui.brushPicker.open {x,y,window?}` opens the production native picker in the specified document viewport, or root when omitted. Coordinates are client points, finite and within ±100000. Requires an open document and painting tool without modal dialogs. `ui.brushPicker.resize {width,height}` sends a real native client resize (width 260–1600, height 280–1400). `ui.brushPicker.close {}` dismisses it. `ui.inspect.brushPicker` reports document, parent, viewport, position, size and opened, or null. `ui.screenshot {path,dialog:"brushPicker",focus:false}` captures its separate surface. Size persists in hidden preference `tools.brushPickerSize`.

### New Brush Preset native naming dialog (v43)

The New buttons in Brush Settings, Brushes and the quick picker now open a naming form. Opening/cancelling does not save a preset. Its existing `ui.inspect.dialogs` entry has `fields.__newBrushPreset=true`; `ui.dialog.set`, `.confirm` and `.cancel` use the same validation/save flow as the user interface. Empty or duplicate names leave the form open with `__preset_error`; successful confirmation saves once.

`ui.screenshot {path,dialog:"newBrushPreset",focus:false}` captures the desktop form's independent native surface. It errors if no such dialog is open or viewports are embedded. It retains the existing screenshot output authority. The form is a normal-level owned modal, not topmost; backend disables sibling windows until confirmation/cancellation.

Camera Raw v50: ui.menu.invoke(filter.cameraRaw) accepts ui.curveChannel = rgb|red|green|blue to select the point-curve editor without changing stored parameters or recomputing the image. Inspection returns curveChannel and the selected curveState/curveRect. Existing pointCurve, pointCurveRed/Green/Blue parameter keys remain the render/commit data.


#### v62 grouped local masks, rotation and comparison

`maskEditor` also accepts `selectedComponent: null | index`. `selected` is the
local-adjustment group index; `null` selects its primary shape, and a number
selects an entry in `components`. Invalid indices reject the request atomically.
The inspector reports all groups/components and the selected shape's rotated
screen-space handles. Radial `rotation` is degrees in pixel space, clockwise,
-180..180; absent values default to zero for existing presets/smart filters.

A local adjustment retains `mask` as its primary shape and adds `maskEnabled`
(default true) plus `components[{name,enabled,subtract,mask}]`. Components are
leaves, not nested groups. Enabled additions take max coverage, subtractions
multiply by one minus coverage, in component order; group inversion is last.
All components share the group's local color controls. New highlights/shadows/
whites/blacks controls use -100..100 and hue uses -180..180. Limits are 64 groups,
32 additional components per group, 256 total shapes, 4096 total brush points and
1,048,576 total raster samples. Existing 1 MiB preset/transport budgets still apply.

`view.comparison` accepts `single`, `sideBySide`, `leftRightSplit`, `topBottom`,
`topBottomSplit`; Q cycles this order, while editing text keeps typed Q/Y.
Comparison and swapped order persist across reopening, while zoom starts fitted.
Split modes clip registered before/after textures and do not queue proxy rendering.
`globalStageCacheHit` describes the installed proxy's reuse of its exact global
pipeline stage; `globalStageCacheBytes` is retained cache storage. Local edits do
not reduce the display proxy size. These CPU diagnostics are not physical input
latency, GPU-compute, or frame-rate measurements.

### v63局部参数接口
LocalAdjustment旧字段继续保留，新增33项默认中性的高级局部字段，与普通CameraRaw采用同名camelCase：vibrance、texture/clarity/dehaze、grainAmount/Size/Roughness、curveHighlights/Lights/Darks/Shadows/Splits、pointCurve及Red/Green/Blue、hslHue/Sat/Lum、gradeShadows/Midtones/Highlights/Global/Blending/Balance、sharpenAmount/Radius/Detail/Masking、noiseLuminance/LuminanceDetail/Color/ColorDetail。字段范围与普通页相同，曲线为空或2–16合法点，所有组（包括禁用组）受验证；不支持嵌套localAdjustments。
高级字段在预览/最终提交/预设/智能滤镜参数中保持。局部不提供全局裁剪暗角。maskEditor新增只读managerRect和sections:[{name,rect}]供诊断，name依次Light、Color、Effects、Curve、Color Mixer、Color Grading、Detail，rect为实际viewport逻辑坐标（可位于滚动可视区域之外）。没有另加只改界面不改图像的伪参数。

### Camera Raw local preview diagnostics (v64)

`cameraRaw.localStageCacheBytes` reports retained local prefix/candidate pixel storage (maximum 64 MiB); the existing global stage is reported separately. `localPrefixCacheHit` means an unchanged nonempty group prefix was reused for the installed preview. `localCandidateCacheHit` means the selected spatial group's complete unmasked candidate was reused after coverage/geometry-only changes. These describe computed proxy frames, not physical input latency or GPU processing. Source/global/size/format/scale/seed and relevant color/prefix changes invalidate reuse.

`cameraRaw.maskEditor.rows` lists actual mask manager rows with `group`, `component`, `kind` (`group`, `primary`, `component`), `rect`, `thumbnailRect`, `nameRect`, `checkboxRect`, and `deleteRect`. Rectangles use logical coordinates of the dialog viewport and may lie outside the visible scroll area. Optional rectangles are null. The required primary shape cannot be independently deleted; delete its group to remove the whole mask.

### Camera Raw mask row transactions (v65)

`cameraRaw.masks.edit` accepts `{items:[LocalAdjustment],operation:{kind,...}}` and returns `{items,oldToNew,preferredSelection}` after complete-list validation. It edits a supplied draft only, without changing document pixels, preferences or undo history. Actions include `rename`, `invert`, `duplicate` (explicit `invert` boolean), `intersect` (editable `shape`), `setEnabled`, `setPrimaryEnabled`, `delete`, `resetAdjustments`, `deleteCurrentIfEmpty`, `deleteAllEmpty`, `deleteAll`, `setComponentEnabled`, `renameComponent`, `deleteComponent`. Targeted actions use `index`; component actions additionally use `component`.

An open dialog routes these same operations through `ui.menu.invoke {id:"filter.cameraRaw",params:{ui:{maskEditor:{action:{kind,...}}}}}`. Send actions separately from all other UI/filter changes; automatic generation must finish first. Dialog installation keeps selection identity using `oldToNew`, and eye operations do not select a different row. Final OK continues to commit one filter/history operation. Row inspection adds `eyeRect`, `menuRect`, `eyeVisible`, `menuVisible`; `deleteRect` is null because deletion lives in the menu. Hidden eye-off remains visible while idle. No permanent rename field is drawn; use the row menu.

New component JSON fields `intersect` and `invertPrevious` default false. Intersection multiplies coverage; `invertPrevious` preserves an existing accumulated complement before a later shape and survives leaf visibility/deletion via operation mapping. Old add/subtract expressions remain unchanged. Empty cleanup is conservative geometry cleanup, never a test for hidden state or zero color adjustments. ResetAdjustments keeps shape/name/visibility/inversion and resets only adjustment values.

#### v66 gradient creation draft

`ui.menu.invoke {id:"filter.cameraRaw", params:{ui:{maskEditor:{create:"linear"}}}}`
arms a new linear gradient; `create:"radial"` arms a radial gradient. Send this
view action separately from other UI/filter changes. Only these two strings are
accepted. It selects the Masks tab and uses the visible menu's creation path,
without inserting a default `localAdjustments` entry or editing the document.
Actual egui drag/release creates the drawn range. Esc, selecting another row,
changing tabs or the visible Cancel Drawing button discards the draft.

`cameraRaw.maskEditor.creating` is the armed type's display label or null.
`placing` is true while armed. Before a drag, `shape` is null and `handles` is
empty; during a drag they describe the temporary geometry while filter params
remain unchanged. These diagnostics are UI state, not serialized filter data.
The ROOT-only `ui.click`/`ui.move`/`ui.key` synthetic queue and main-tool
`ui.pointer` controller do not inject input into native Camera Raw viewports.
Use native screenshots for state inspection and the production egui interaction
tests for drag/keyboard behavior; do not infer native pointer coverage from an
explicitly parameter-installed comparison state.

### v66 generated Raster storage

`MaskShape::Raster.values` accepts the legacy byte array and `zlib64-v1:<standard-base64-of-one-complete-zlib-stream>`. Small fields (at most4096 bytes) still serialize as arrays; larger fields serialize losslessly as the versioned string. Width/height and decoded byte count are unchanged: each side at most1024, bytes exactlywidth×height, all local groups/components together at most16MiB of u8 values. Decoders reject unknown encodings, over-budget or invalid arrays, invalid base64/zlib/checksum, truncation, appended data/streams and excessive expansion. Groups/components are read incrementally with quantity and aggregate decoded limits; one invalid request is atomic. Existingpreset1MiB and publicrequest1MiB/response8MiB budgets are retained. Extremely incompressible recipes can still exceed those public limits and fail explicitly. New encoding requires a compatible reader; old arrays remain readable without rewriting user files.


### v79取样与图层过滤

`ui.set.sampling` accepts a partial object: `size`/`mixerSize` in 1,3,5,11,31,51,101; `source` in current/currentBelow/all/allNoAdjustments/currentBelowNoAdjustments; `showRing` and `mixerSampleAllLayers` booleans. Changes persist as scoped sampling settings, independently of brush presets. Runtime ring/cache are excluded.

`ui.set.layerFilter` accepts enabled, mode (kind/name/effect/blend/attribute/color/smartObject/selected/artboard), query (at most 256 characters), value (valid choice for the mode), and kinds (pixel/adjustment/type/shape/smart). Changing mode through the API also requires its valid value if the previous choice is incompatible. Both new patches validate before any UI mutation; unsupported properties, types, and values return errors. `ui.inspect.sampling` and `layerFilter.options/kinds/rows` report current settings and the exact layer IDs/depths used by the panel. Filters affect panel rows only. Artboard mode follows selected artboard ancestry and releases when no selected layer belongs to an artboard; disclosure state is preserved.


### v80 智能滤镜折叠

`ui.menu.invoke {id:"ui.smartFilters.setExpanded",params:{layer?:id,expanded:bool}}`只改变当前打开文档中指定智能对象的滤镜列表展开状态，默认目标为当前图层。没有滤镜/无效layer/非bool/未知参数返回错误，失败不更改状态。该状态不修改文档revision、像素、滤镜启用标志、撤销历史或预设；临时DocId不写入工作区。`ui.inspect.smartFilters.layers`给出实际绘制主行的layer/expanded/filter_count/row/disclosure；`rows`给出层级子行layer/index(null为header)/row/eye/name，坐标是实际绘制UI points，可供真实点击验证。


### Copy smart filters between smart objects

Use `engine.execute {"command":"layer.smartFilter.copy","params":{"layer":12,"target":19,"index":0}}`
to append one filter by zero-based stack index. Omit `index` to append the
whole stack in order. Both IDs must identify distinct smart objects in the
active document. A locked pixel or fully locked target cannot receive a copy.
The source is unchanged. Existing destination filters and masks are retained.
An entire stack copied to an empty stack also transfers the master visibility
switch and, if the target has no filter mask, the source filter mask.

The result contains `layer` (destination ID), `source`, `index` (first appended
index) and `count`. A successful copy is one undo step. A rendering failure
leaves the target unchanged.

### InkPop v84 Photoshop collaboration copy

`doc.exportPhotoshopCopy {"path":"review.psd","masterPath":"review.inkpop.pcraft"}` uses the desktop automation write capability. Paths must be relative to its configured root. Omitting `masterPath` creates a same-stem `.inkpop.pcraft`; `null` or `false` disables the companion. Both outputs must be new files, and this method neither adopts a new current-document path nor marks the open document saved. The Photoshop copy bakes complete Camera Raw smart-filter stacks from their displayed caches; the native master keeps the editable recipe. External linked data is not implicitly read; embed sources explicitly where the export reports that it needs them.

`engine.execute {"command":"file.photoshopCompatibilityReport","params":{}}` reports affected layers and supported standard parameter mappings. A mapping does not guarantee equal recomputation in Photoshop. To change a recognized Photoshop-origin Raw stack, explicitly execute `layer.smartFilter.acceptRawRecompute {"layer":ID}` before retrying the edit. Acceptance is undoable and keeps cached pixels unchanged until a subsequent edit recomputes them. Opaque Photoshop Raw remains preserved and not editable.

A parameterless `ui.menu.invoke` of `file.export.photoshopCopy` may open the report/options dialog; file effects from automation use `doc.exportPhotoshopCopy`, never the ambient engine filesystem writer or a native picker. Interactive Save/Save As/Save a Copy can return a pending options dialog; the existence of that dialog is not a completed save.

### v93 candidate: object gestures and shared subject quality

`ui.set {"objectSelectionShape":"rectangle|lasso|foregroundStroke"}` selects the saved Object Selection gesture. These are individual string values, not a literal pipe-separated value. Rectangle drags submit only `rect:[x,y,width,height]`; lasso drags submit that bounding box plus an allowed `polygon:[[x,y],...]`; only Foreground Stroke submits its real foreground samples. A click in any mode remains a point. No mode guesses a centroid. `smartObjectSelection` accepts only a boolean; these patches are validated before mutation.

`select.smart` accepts `backend:"auto|sam2|mobilesam"`, foreground `points`, `negativePoints`, `rect`, and optional `polygon` of 3–256 finite non-collinear document-coordinate points. The polygon limits the newly inferred mask after refinement and before selection add/subtract; it does not clip a pre-existing selection. The automatic native backend prefers the bundled SAM 2.1 assets; an explicit legacy `PHOTOCRAFT_SMART_SELECTION_MODEL` preserves the MobileSAM path. Results report the actual backend, inference provider, cache hits and any fallback reason. A DirectML session may include CPU nodes and is not a claim that all operators execute on the GPU.

`prefs.set {"path":"performance.subjectRecognitionQuality","value":"fast|precise"}` selects one saved quality preference for subject/background selection, Remove Background, Mask All Objects and Camera Raw automatic subject masks. The default is `fast` (existing U2NETP automatic path); `precise` requests the local BiRefNet CPU path and reports failure explicitly. Sky remains a separate model. Explicit command backends override this default. Camera Raw captures the preference when its generation job starts; input layers/ranges still follow each command's existing contract, so unlike input pixels are not guaranteed identical masks.

Native ONNX overrides are `PHOTOCRAFT_ONNX_RUNTIME`, `PHOTOCRAFT_SAM2_MODEL_DIR`, `PHOTOCRAFT_BIREFNET_MODEL`, and `PHOTOCRAFT_ML_EXECUTION=auto|cpu|directml`. These are trusted local model/runtime configuration, not sandboxed untrusted ONNX uploads. The Windows runtime defaults to the executable directory. BiRefNet DirectML is disabled after a real device-error test; `directml` explicitly requested for that graph returns an error. Heavy model families share a serialized inference queue and release each other's session cache on switches; this is not a whole-process RAM cap. Waiting and pre/post-inference cancellation are supported, but running ORT kernels cannot be interrupted immediately.

The v93 second candidate reconstructs SAM2 selections as **semantic coverage**, not optical alpha: threshold model membership at probability >0.5, then integrate 2×2 document subpixels at its interpolated boundary. Confident foreground/background remain opaque/empty, regardless of confidence magnitude; actual model holes remain. It does not fill holes or choose a larger candidate by area. The original ML probability output remains available to numerical QA; BiRefNet matting alpha is unchanged. An ambiguous object part can require additional real foreground samples; the Foreground Stroke gesture provides these, while `negativePoints` remains an explicit command input. Alt still means selection subtraction, not an accumulated negative-point session.
