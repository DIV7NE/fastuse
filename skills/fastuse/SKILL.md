---
name: fastuse
description: Drive the Windows desktop with fastuse - screenshots, clicks, typing, keys, scrolling, window and process control, UI Automation reads, clipboard, file dialogs and file drops, and app logs. Input goes to the target window in the background first, so the user can keep working. Use for any Windows GUI task - testing a desktop app you are building, driving native, Electron, UWP or custom-rendered apps, filling dialogs, uploading files - and whenever the user says fastuse, computer use, click, type into, open an app and do X, or screenshot my screen.
---

# fastuse

Windows computer use through a long-lived daemon. Two surfaces talk to the
same daemon:

- **CLI** `fastuse-cli.exe` from Bash - one command per call, JSON on stdout,
  native pixels. Installed at `{{FASTUSE_CLI}}` (the installer fills this in;
  in a source checkout it is `target\release\fastuse-cli.exe`).
- **MCP** server `fastuse` (`mcp__fastuse__*`) when it is registered
  (`npx fastuse install --mcp`). Its `computer` tool takes coordinates in
  the scaled space of the last screenshot.

Use whichever this session has. The loop is the same: look, act, check.

## How input reaches the app

Input goes to the target **in the background first**. The user's cursor does
not move and their foreground window stays in front.

- Clicks, double clicks, drags inside one window, and scrolls are posted as
  window messages to the window under the point. What you click is what the
  screenshot shows at that point, as with a real mouse.
- On UWP, WPF and WinUI windows, which ignore posted mouse input, a plain left
  click presses the control through UI Automation (Invoke, Toggle, Select).
- Text and key chords go to **the window of your last background click**.
  `focus-window`, `launch-app` and any click that used the real mouse switch
  keys back to the foreground window.
- If a target pulls itself to the front when clicked (Edge, Chrome, UWP), the
  user's previous window is put back.

The real mouse and keyboard (`SendInput`) are used only when nothing could be
sent in the background: title bars and caption buttons, menus, the taskbar and
desktop, game engines, drags in Chromium/Electron or between windows, Win-key
chords, Alt+Tab, Ctrl+Esc, PrintScreen, held keys, separate mouse down/up, and
typing into UWP apps (that window is brought to the front first).

`computer …` (CLI) and the MCP `computer` tool report the route:
`"route":"window_message" | "uia_invoke" | "system"`. Top-level CLI commands
(`click`, `type`, `key` …) route the same way but do not report it.

**When an action says ok but nothing changed**, the app ignores background
input (games and raw-input apps do). Repeat it with `--input-mode foreground`
(CLI, on `computer` subcommands) or `input_mode: "foreground"` (MCP). The
choice is remembered for that app until the daemon restarts.
`--input-mode background` never touches the real mouse; it fails with
`BACKGROUND_UNAVAILABLE` instead.

## The loop

1. **Find the window.** `list-windows --title <substr>` (or `--process`).
   Note its `hwnd` and `bounds`; reuse the hwnd until the window closes.
2. **Look.** `screenshot-window <hwnd> --out shot.png` (client area plus
   offset) or `screenshot --out shot.png`, then read the image. For apps that
   expose UI Automation, `uia-tree --hwnd <hwnd>` gives names and exact bounds,
   which beat estimating from pixels.
3. **Act** at native pixel coordinates: `computer left-click X Y --instant`.
4. **Check** the effect: take a new screenshot, read a UIA name or value, or
   read the file the app wrote. A result of `ok` means the input was
   delivered, not that the app did what you wanted. UIA `value` is often
   `null` even for a text box that holds text (WinForms), so do not treat a
   null value as "empty".

Coordinates: CLI is native virtual-desktop pixels (a monitor left of the
primary has negative x). MCP `computer` uses the ~1024-wide space of the most
recent MCP screenshot and rejects clicks without one. Never mix them.

## Typing

- **Click into the field first**, then type. With background input that click
  is also what tells fastuse which window gets the keys.
- `computer type "text" --instant` types without per-key jitter. Without
  `--instant` it waits about 80 ms per character to look human.
- Top-level `type "text" --rate 30` sends one character every 30 ms. Use it
  when keys go through the real keyboard into Modern Notepad
  (RichEditD2DPT) or WinUI fields, where the bulk path drops characters.
- A newline in the text arrives as Enter on the background route. On the
  `system` route it is dropped: send `key enter` between lines instead.
- After typing, look at the field (screenshot, or the saved file) and quote
  what is actually there before saying it worked.

## Rules that decide whether a task works

1. **Verify by reading back, and quote it.** Show the actual text, value or
   file bytes you read. "The command returned ok" is not verification.
2. **The desktop result must come from the desktop.** When the user asked you
   to drive an app, do not write the file yourself, paste an answer you
   computed elsewhere, or edit the output to fix it. Debug the input instead.
3. **Do not act in a window the user is working in** unless that is the task.
   Prefer windows you opened. Before typing, make sure your last click landed
   in the window you mean (keys follow it).
4. **Say when you are about to take the foreground or the real mouse or
   keyboard** (`focus-window`, `launch-app --focus`, `--input-mode
   foreground`, `drag-files`, a `system` route). Whatever the user is typing
   at that moment lands in the window you brought forward.
5. **Read app state through UI Automation when it exists.** Calculator's
   result is `uia-query '{"ByAutomationId":"CalculatorResults"}'` →
   `"Display is 54"`; do not copy it with Ctrl+C.
6. **One CLI call per Bash command**, no `;` chains, no `sleep` between
   actions: chains hide which step failed. Run the CLI from Bash, where JSON
   selectors quote cleanly.

## Recipes

**Launch an app and work in it**

```bash
fastuse-cli.exe launch-app notepad --focus            # returns pid and hwnd once it is in front
fastuse-cli.exe uia-tree --hwnd <HWND> --depth 3      # find the edit area
fastuse-cli.exe computer left-click X Y --instant
fastuse-cli.exe computer type "hello" --instant
fastuse-cli.exe screenshot-window <HWND> --out check.png  # look at the result
```

**Press a button by name** (CLI): `click-element '{"ByName":"Save"}' --root-hwnd <HWND>`.
Add `--first` when several elements match; without it you get `AMBIGUOUS_MATCH`.
It queries the foreground window unless `--root-hwnd` is given.

**Wait instead of sleeping**: `--wait-for '<selector>'` on an action polls UI
Automation until the selector matches (default 2000 ms,
`--wait-timeout-ms`). `wait-for-window --title X` waits for a window.
`wait-for-idle --hwnd H` reports `focus_settled`; treat it as a hint.

**Put a file into an app**

- A native Open/Save dialog is open (also what a browser `<input type=file>`
  opens): `file-dialog-set C:\path\file.png --hwnd <HWND>`. Save dialogs need
  `--allow-new`. An overwrite prompt is reported, not answered.
- Chat apps, Explorer, web drop zones that accept paste:
  `clipboard-set-files C:\path\a.png --paste --hwnd <HWND>`.
- Drop zones that only accept a drag: `drag-files C:\path\a.png --x X --y Y`.
  This uses the real mouse (say so first). The result's `drop_target` is the
  window that received the drop; compare it with the one you aimed at.

**Electron, games, custom-rendered apps**: UI Automation returns little or
`degraded: true`. Work from screenshots, use keyboard shortcuts (Ctrl+K, Ctrl+P),
and `inspect-at X Y` to probe a pixel. If clicks report ok but do nothing,
switch that app to `--input-mode foreground`.

**Follow what an app logs** (MCP): `launch_app({query, capture_output: true})`
returns `log_path`; `tail_file({path, contains, offset})` returns new lines and
`next_offset` for the next poll. CLI: `launch-app <q> --capture-output` prints
the log path; read it with the shell.

**Many steps at once** (MCP): `batch({steps: [...]})` runs click, type, key,
scroll, wait, wait_for_idle, focus_window and screenshot steps with no model
turn between them. Steps stop at the first failure unless `continue_on_error`.

## When it fails

| Symptom | Do |
|---|---|
| `ok` but nothing happened | Screenshot to confirm, then retry with `--input-mode foreground`. |
| Keys went to the wrong window | Keys follow your last background click. Click into the right field again, or `focus-window` it. |
| `BACKGROUND_UNAVAILABLE` | That point or key needs the real input (title bar, menu, shell hotkey). Retry without `--input-mode background`. |
| `no scale context` (MCP) | Take an MCP screenshot before the click. |
| `AMBIGUOUS_MATCH` | Narrow the selector with `And`, or pass `--first`. |
| `DAEMON_SPAWN_FAILED` | `taskkill //F //IM fastuse-daemon.exe`, delete `%LOCALAPPDATA%\fastuse\daemon.pid`, retry. Logs: `%LOCALAPPDATA%\fastuse\logs\`. |
| `Hit the end of buffer` | The daemon and CLI come from different builds. Stop the daemon and retry. |
| `PERMISSION_REQUIRED` | Safe mode is on (`FASTUSE_SAFE_MODE=1` or `config.toml`); ask the user. |

The daemon auto-spawns elevated on the first call and exits after 5 idle
minutes. `stop` asks it to exit but the process can linger for tens of
seconds; kill it if a rebuild needs the exe.

See [REFERENCE.md](REFERENCE.md) for every command, MCP tool, selector and
config option.
