# fastuse SessionStart hook.
#
# 1. Makes sure the daemon is up, using the pre-authorised scheduled task so no
#    UAC prompt appears. Silent when the task is absent or already running.
# 2. Injects a short primer so the session knows the tools exist. Detail lives
#    in the fastuse skill, not here - this stays small because it is paid for
#    on every session.

$ErrorActionPreference = 'SilentlyContinue'

$running = $null -ne (Get-Process -Name 'fastuse-daemon' -ErrorAction SilentlyContinue)
$started = $false

if (-not $running) {
    # Only via the scheduled task: a runas spawn here would pop UAC at session
    # start, which is exactly the annoyance this hook exists to avoid.
    $task = schtasks /Query /TN 'fastuse-daemon' 2>$null
    if ($LASTEXITCODE -eq 0) {
        # A dead sentinel makes the next client call take the recovery path.
        $sentinel = Join-Path $env:LOCALAPPDATA 'fastuse\daemon.pid'
        if (Test-Path $sentinel) { Remove-Item $sentinel -Force -ErrorAction SilentlyContinue }
        schtasks /Run /TN 'fastuse-daemon' 2>$null | Out-Null
        $started = $LASTEXITCODE -eq 0
    }
}

$state = if ($running) { 'already running' } elseif ($started) { 'started via scheduled task' } else { 'not running; it will auto-spawn on first call' }

$primer = @"
fastuse (Windows computer use) is available - daemon $state.

Drive the desktop with fastuse-cli.exe or the mcp__fastuse__* tools: look
(screenshot, uia-tree), act at the coordinates you see, check the result.
Input goes to the target window in the background first, so the user's cursor
and foreground window stay put; keys follow the window of the last background
click. Results report the route (window_message, uia_invoke, system).

Load the 'fastuse' skill before using these tools. It carries the rules that
decide whether a task works: click into a field before typing, verify by
reading the result back, retry with input mode foreground when an action
reports ok but changes nothing, and say before taking the real mouse or the
foreground.
"@

@{
    hookSpecificOutput = @{
        hookEventName     = 'SessionStart'
        additionalContext = $primer
    }
} | ConvertTo-Json -Depth 5 -Compress
