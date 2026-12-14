# Installing the fastuse skill and hook

Both are optional. fastuse works without them; they tell a session that the
tools exist and how to use them.

Build first: `cargo build --release --workspace` puts `fastuse-cli.exe`,
`fastuse-daemon.exe` and `fastuse-mcp.exe` in `target\release\`. If that path
is not `D:\projects\computer-use\target\release\`, change the path in
`SKILL.md` to match.

## Skill

Copy `SKILL.md` and `REFERENCE.md` to `~/.claude/skills/fastuse/`
(Windows: `%USERPROFILE%\.claude\skills\fastuse\`). The agent loads it by
name.

## MCP server (optional)

`fastuse-cli setup-mcp --user` registers `fastuse-mcp.exe` with Claude Code.
Restart Claude Code afterwards. The CLI alone covers almost everything; MCP
adds `batch`, `tail_file` and the routed `computer` tool with scaled
coordinates.

## SessionStart hook

Copy `hooks/fastuse-session-start.ps1` to `~/.claude/hooks/`, then add it to
the `SessionStart` array in `~/.claude/settings.json`, alongside any hook
already there:

```json
{
  "hooks": {
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "pwsh -NoProfile -File \"C:\\Users\\<you>\\.claude\\hooks\\fastuse-session-start.ps1\"",
            "timeout": 15,
            "statusMessage": "Checking fastuse daemon"
          }
        ]
      }
    ]
  }
}
```

The hook starts the daemon only through the `install-autostart` scheduled
task, so it never raises a UAC prompt at session start. With no task
registered it does nothing and the daemon auto-spawns on first call.

Run `fastuse-cli install-autostart` once to register that task.
