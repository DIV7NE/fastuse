# Installing the fastuse skill

```powershell
npx fastuse install            # skill + binaries for every detected agent
npx fastuse install --mcp      # also register the MCP server everywhere
npx fastuse status
npx fastuse uninstall
```

See the Install section of the repository README for what goes where. The
installer replaces `{{FASTUSE_CLI}}` in `SKILL.md` with the installed CLI path;
a hand-copied skill needs that edit too.

## SessionStart hook (Claude Code, optional)

`hooks/fastuse-session-start.ps1` starts the daemon at session start through
the `install-autostart` scheduled task, so no UAC prompt appears, and tells
the session that fastuse exists. Copy it to `~/.claude/hooks/`, then add it
to the `SessionStart` array in `~/.claude/settings.json`:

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

Run `fastuse-cli install-autostart` once to register that task. Without it
the hook does nothing and the daemon auto-spawns on first call.
