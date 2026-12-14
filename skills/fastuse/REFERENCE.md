# fastuse reference

Every command takes `--help`. HWNDs are decimal or `0x` hex. CLI coordinates
are native virtual-desktop pixels.

## CLI

### Input

| Command | Notes |
|---|---|
| `computer left-click X Y` | Also `right-click`, `middle-click`, `double-click`, `triple-click`. Reports `route`. `--instant` skips humanized motion (only matters on the system route). |
| `computer drag SX SY EX EY` | In-window drags go in the background, except in Chromium/Electron. |
| `computer type "text"` | `--instant` drops the ~80 ms per-key jitter. No `--rate`. |
| `computer key ctrl+s` | Chords: `ctrl`, `shift`, `alt`, `win` + a key name (`enter`, `tab`, `esc`, `f4`, `pagedown`, a character). |
| `computer hold-key <chord> --ms N` | Always system input. |
| `computer scroll X Y --direction down --amount 3` | |
| `computer mouse-move X Y` | Background hover where possible. |
| `computer left-mouse-down/up [--x X --y Y]` | Always system input. |
| `computer zoom X Y --factor 2` | Needs a scale context in the same connection; works from MCP, not a fresh CLI process. |
| `click X Y [--button] [--count N] [--mods ctrl,shift]` | Same routing as `computer`, no `route` in the output. |
| `type "text" [--rate MS]` | `--rate 30` paces characters for RichEditD2DPT/WinUI on the system route. |
| `key <chord> [--repeat N]`, `hold-key <chord> --ms N` | |
| `drag SX SY EX EY`, `scroll X Y --dir down --amount N` | Note `--dir` here, `--direction` under `computer`. |
| `mouse-move X Y`, `mouse-down`, `mouse-up` | Real cursor: `mouse-down/up` press where the real cursor is. |

`--input-mode auto|background|foreground` goes on `computer` subcommands:
`fastuse-cli.exe computer --input-mode foreground left-click X Y`.

Action options on top-level input commands and `focus-window`:
`--wait-for '<selector>'` (poll UIA after the action), `--wait-timeout-ms N`
(default 2000), `--screenshot-after [--screenshot-region auto|full]
[--screenshot-format jpeg|png]`.

### Seeing

| Command | Notes |
|---|---|
| `screenshot [--monitor N] [--format png] --out f.png` | Full monitor. Without `--out` the image is base64 in the JSON. |
| `screenshot-window <HWND> --out f.png` | Client area, plus monitor offset and DPI scale. |
| `screenshot-region X Y W H --out f.png` | |
| `uia-tree [--hwnd H] [--depth N] [--view raw]` | Names, control types, automation ids, bounds, values. |
| `uia-query '<selector>' [--root-hwnd H]` | Root defaults to the foreground window. |
| `inspect-at X Y` | Element under a pixel; read-only. |
| `scroll-into-view '<selector>' [--root-hwnd H]` | ScrollItemPattern. |
| `click-element '<selector>' [--root-hwnd H] [--first] [--button] [--count]` | UIA Invoke on UWP/WPF/WinUI, a background click at the element's centre elsewhere. `--focus-first H` focuses a window first. |

### Windows and timing

`list-windows [--title S] [--process S]`, `foreground-window`,
`focus-window H`, `resize-move-window H X Y W H`, `list-monitors`,
`cursor-position`, `wait-for-window --title S [--process S] [--timeout-ms N]`,
`wait-for-idle [--hwnd H] [--timeout-ms N]` (→ `paint_observed`,
`focus_settled`), `wait --ms N`.

### Apps, processes, clipboard, files

| Command | Notes |
|---|---|
| `launch-app <path\|exe\|URI\|name> [--focus] [--capture-output]` | `--focus` waits for the window and returns its HWND; `--capture-output` logs stdout/stderr under `%LOCALAPPDATA%\fastuse\logs\`. |
| `list-processes [--name S] [--visible-only]` | |
| `kill-process pid:N\|name:stem [--force] [--process-tree]` | Authy-style targets are always refused. |
| `shell-exec "cmd" [--shell cmd\|powershell\|pwsh\|bash] [--cwd D] [--timeout-ms N]` | |
| `clipboard-get-text`, `clipboard-set-text "t"` | |
| `clipboard-set-files P... [--paste] [--hwnd H]` | CF_HDROP plus copy (not move) semantics. |
| `file-dialog-set P... [--hwnd H] [--allow-new] [--fill-only]` | Fills the `#32770` dialog and presses Enter; reports follow-up prompts. |
| `drag-files P... --x X --y Y [--start-x --start-y]` | Real OLE drop from a de-elevated helper, using the real mouse; check `drop_target`. |

### Daemon

`ping`, `status`, `start`, `stop`, `warmup`, `install-autostart` (logon task,
no UAC prompts after the first), `uninstall-autostart`,
`setup-mcp [--user]` (registers the MCP server in Claude Code).

## MCP tools

`computer` (Anthropic `computer_20251124` actions: screenshot, left_click,
right_click, middle_click, double_click, triple_click, left_click_drag,
left_mouse_down, left_mouse_up, mouse_move, cursor_position, type, key,
hold_key, scroll, wait, zoom; plus `input_mode` and `humanize`; coordinates in
scaled screenshot space; result carries `route`).

Native-pixel tools: `click`, `mouse_move`, `mouse_down`, `mouse_up`, `drag`,
`scroll`, `type` (`rate_ms`, default 30), `key`, `hold_key`, `wait`,
`screenshot`, `screenshot_region`.

Others: `batch`, `tail_file` (`path`, `offset`, `max_lines`, `contains` →
`lines`, `next_offset`, `rotated`; 256 KiB per read), `wait_for_idle`,
`wait_for_window`, `list_windows`, `foreground_window`, `focus_window`,
`resize_move_window`, `list_monitors`, `cursor_position`, `uia_tree`,
`uia_query`, `inspect_at`, `scroll_into_view`, `launch_app`
(`capture_output`), `list_processes`, `kill_process`, `shell_exec`,
`clipboard_get_text`, `clipboard_set_text`, `clipboard_get_image`,
`clipboard_set_image`, `clipboard_set_files`, `file_dialog_set`,
`drag_files`, `ping`, `status`, `stop`, `warmup`.

There is no MCP `click_element`; query with `uia_query` and click the centre.

## Selectors

```json
{"ByName": "OK"}
{"ByAutomationId": "num7Button"}
{"ByControlType": "Button"}
{"ByClass": "Edit"}
{"And": [{"ByName": "Send"}, {"ByControlType": "Button"}]}
{"Or": [{"ByName": "Send"}, {"ByName": "Submit"}]}
{"Not": {"ByName": "Cancel"}}
```

Control types: Button, Edit, Text, ComboBox, List, ListItem, MenuItem, Tab,
TabItem, Hyperlink, Window, Pane, Group, CheckBox, RadioButton, Custom.

## Configuration

`%LOCALAPPDATA%\fastuse\config.toml`, all optional:

```toml
[input]
mode = "auto"            # auto | background | foreground
default_humanize = true

[permissions]
safe_mode = false        # true gates launch_app, kill_process, shell_exec,
                         # clipboard writes (text, image, files) and drag_files
```

`FASTUSE_SAFE_MODE=1` in the daemon's environment also turns safe mode on.
Without safe mode every tool is available.

## Error codes worth knowing

`BACKGROUND_UNAVAILABLE` (background-only mode could not deliver),
`AMBIGUOUS_MATCH`, `NO_ELEMENT_MATCHED`, `ELEMENT_NOT_FOUND`,
`WINDOW_NOT_FOUND`, `UIPI_BLOCKED` (target is more privileged than the
daemon), `PERMISSION_REQUIRED` (safe mode), `FILE_NOT_FOUND`,
`DIALOG_NOT_FOUND`, `DIALOG_STILL_OPEN`, `DRAG_FAILED`, `INVALID_ARGUMENT`,
`DAEMON_SPAWN_FAILED`.

## Limits

- No input on the UAC secure desktop or the lock screen.
- Anti-cheat-protected games and kernel-level input are out of scope.
- The wire format is postcard: the daemon, CLI and MCP server must come from
  the same build.
- OCR is not available; read text through UI Automation or the screenshot.
