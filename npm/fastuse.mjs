#!/usr/bin/env node
// fastuse installer: downloads the release binaries, installs the skill and,
// where asked, registers the MCP server with each detected agent.
// Never prompts: agents run npx without a terminal.

import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const PKG_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const PKG = JSON.parse(fs.readFileSync(path.join(PKG_DIR, 'package.json'), 'utf8'))
const RELEASE = JSON.parse(fs.readFileSync(path.join(PKG_DIR, 'npm', 'release.json'), 'utf8'))
const REPO = 'DIV7NE/fastuse'
const EXES = ['fastuse-cli.exe', 'fastuse-daemon.exe', 'fastuse-mcp.exe']
const SKILL_FILES = ['SKILL.md', 'REFERENCE.md']
const MARK_BEGIN = '# >>> fastuse (managed by npx fastuse) >>>'
const MARK_END = '# <<< fastuse <<<'
const AGENTS = ['claude-code', 'claude-desktop', 'codex', 'gemini', 'dsh']

// Every location comes from here so tests can point HOME and friends at a scratch tree.
function roots() {
  const home = process.env.USERPROFILE || os.homedir()
  const local = process.env.LOCALAPPDATA || path.join(home, 'AppData', 'Local')
  const roaming = process.env.APPDATA || path.join(home, 'AppData', 'Roaming')
  const dshHome = process.env.DSH_HOME || path.join(home, '.dsh')
  return {
    home,
    data: path.join(local, 'fastuse'),
    bin: path.join(local, 'fastuse', 'bin'),
    manifest: path.join(local, 'fastuse', 'install.json'),
    claudeSkills: path.join(home, '.claude', 'skills'),
    agentsSkills: path.join(process.env.DSH_AGENTS_HOME || path.join(home, '.agents'), 'skills'),
    claudeDesktopConfig: path.join(roaming, 'Claude', 'claude_desktop_config.json'),
    codexConfig: path.join(process.env.CODEX_HOME || path.join(home, '.codex'), 'config.toml'),
    geminiSettings: path.join(home, '.gemini', 'settings.json'),
    dshHome,
  }
}

const USAGE = `fastuse ${PKG.version} - Windows computer use for AI agents

Usage: npx fastuse [install|uninstall|status] [options]

  install      Download fastuse ${RELEASE.version}, install the skill and register it
               with every detected agent (default command)
  uninstall    Remove what install recorded: binaries, skills, config entries
  status       Show what is installed and which agents were detected

Options:
  --agent <list>       Comma list: ${AGENTS.join(', ')}
                       (default: every agent found on this machine)
  --mcp                Also register the MCP server with Claude Code, Codex,
                       Gemini CLI and DeepSeek Harness. Claude Desktop always
                       gets MCP: it has no shell to run the CLI from.
  --dsh-profile <name> DeepSeek Harness profile to add the MCP server to
                       (default: desktop)
  --from <dir>         Install binaries from a local build directory instead
                       of downloading the release
  --dry-run            Print what would change and change nothing
  -h, --help           Show this help
`

function parseArgs(argv) {
  const opts = { command: 'install', agents: null, mcp: false, dshProfile: 'desktop', from: null, dryRun: false }
  const rest = [...argv]
  while (rest.length) {
    const a = rest.shift()
    if (a === 'install' || a === 'uninstall' || a === 'status') opts.command = a
    else if (a === '--agent' || a === '--agents') opts.agents = (rest.shift() || '').split(',').map(s => s.trim()).filter(Boolean)
    else if (a === '--mcp') opts.mcp = true
    else if (a === '--dsh-profile') opts.dshProfile = rest.shift()
    else if (a === '--from') opts.from = rest.shift()
    else if (a === '--dry-run') opts.dryRun = true
    else if (a === '-h' || a === '--help' || a === 'help') opts.command = 'help'
    else fail(`unknown argument ${JSON.stringify(a)}; see --help`)
  }
  for (const ag of opts.agents || []) if (!AGENTS.includes(ag)) fail(`unknown agent ${JSON.stringify(ag)}; expected one of ${AGENTS.join(', ')}`)
  return opts
}

function fail(msg) {
  console.error(`fastuse: ${msg}`)
  process.exit(1)
}

const log = (msg) => console.log(msg)
const exists = (p) => fs.existsSync(p)

// npm puts an extensionless shell shim next to the .cmd launcher, and where.exe
// lists it first; Windows cannot execute it.
function onPath(name) {
  const r = spawnSync('where.exe', [name], { encoding: 'utf8' })
  if (r.status !== 0) return null
  const hits = r.stdout.split(/\r?\n/).filter(l => /\.(exe|cmd|bat)$/i.test(l))
  return hits.find(l => /\.exe$/i.test(l)) || hits[0] || null
}

function detectAgents(r) {
  return {
    'claude-code': exists(path.join(r.home, '.claude')) || !!onPath('claude'),
    'claude-desktop': exists(path.dirname(r.claudeDesktopConfig)),
    codex: exists(path.dirname(r.codexConfig)),
    gemini: exists(path.dirname(r.geminiSettings)),
    dsh: exists(path.join(r.dshHome, 'profiles')),
  }
}

// ---------------------------------------------------------------- manifest

function readManifest(r) {
  try {
    return JSON.parse(fs.readFileSync(r.manifest, 'utf8'))
  } catch {
    return null
  }
}

// ---------------------------------------------------------------- files

class Changes {
  constructor(dryRun) {
    this.dryRun = dryRun
    this.backedUp = new Set()
    this.stamp = new Date().toISOString().replace(/[:.]/g, '-')
  }

  backup(file) {
    if (this.dryRun || this.backedUp.has(file) || !exists(file)) return
    fs.copyFileSync(file, `${file}.fastuse-bak-${this.stamp}`)
    this.backedUp.add(file)
  }

  write(file, text, what) {
    log(`  ${this.dryRun ? 'would write' : 'write'} ${file}${what ? ` (${what})` : ''}`)
    if (this.dryRun) return
    this.backup(file)
    fs.mkdirSync(path.dirname(file), { recursive: true })
    fs.writeFileSync(file, text)
  }

  removeDir(dir) {
    log(`  ${this.dryRun ? 'would remove' : 'remove'} ${dir}`)
    if (!this.dryRun) fs.rmSync(dir, { recursive: true, force: true })
  }
}

// Text between the markers is ours; everything else in the file is left as it was.
function stripBlock(text) {
  const start = text.indexOf(MARK_BEGIN)
  if (start < 0) return text
  const end = text.indexOf(MARK_END, start)
  if (end < 0) throw new Error(`found "${MARK_BEGIN}" without its end marker; fix the file by hand`)
  let after = end + MARK_END.length
  if (text[after] === '\r') after++
  if (text[after] === '\n') after++
  return text.slice(0, start) + text.slice(after)
}

function withBlock(text, block) {
  const eol = text.includes('\r\n') ? '\r\n' : '\n'
  let base = stripBlock(text)
  if (base.length && !base.endsWith('\n')) base += eol
  return base + [MARK_BEGIN, ...block, MARK_END, ''].join(eol)
}

function readJson(file) {
  if (!exists(file)) return {}
  const raw = fs.readFileSync(file, 'utf8').replace(/^\uFEFF/, '')
  if (!raw.trim()) return {}
  return JSON.parse(raw)
}

// ---------------------------------------------------------------- binaries

async function download(url) {
  const res = await fetch(url, { headers: { 'user-agent': 'fastuse-installer' }, redirect: 'follow' })
  if (!res.ok) throw new Error(`download failed: HTTP ${res.status} for ${url}`)
  return Buffer.from(await res.arrayBuffer())
}

function sha256(buf) {
  return createHash('sha256').update(buf).digest('hex')
}

function runCli(exe, args, timeout = 15000) {
  return spawnSync(exe, args, { encoding: 'utf8', timeout, windowsHide: true })
}

// Running exes cannot be overwritten but can be renamed, so the old set moves
// aside and the new set lands under the real names.
function placeBinaries(srcDir, binDir, ch) {
  for (const exe of EXES) if (!exists(path.join(srcDir, exe))) throw new Error(`${exe} missing from ${srcDir}`)
  log(`  ${ch.dryRun ? 'would install' : 'install'} ${EXES.join(', ')} -> ${binDir}`)
  if (ch.dryRun) return
  fs.mkdirSync(binDir, { recursive: true })
  const cli = path.join(binDir, 'fastuse-cli.exe')
  if (exists(cli)) runCli(cli, ['stop'], 10000)
  for (const exe of EXES) {
    const dst = path.join(binDir, exe)
    if (exists(dst)) fs.renameSync(dst, `${dst}.old-${ch.stamp}`)
    fs.copyFileSync(path.join(srcDir, exe), dst)
  }
  cleanupOld(binDir)
}

function cleanupOld(binDir) {
  for (const f of fs.readdirSync(binDir)) {
    if (/\.exe\.old-/.test(f)) {
      try {
        fs.unlinkSync(path.join(binDir, f))
      } catch {
        // Still running; a later install removes it.
      }
    }
  }
}

async function installBinaries(r, opts, ch) {
  let src = opts.from
  if (src) {
    src = path.resolve(src)
    log(`Binaries from ${src}`)
  } else {
    if (RELEASE.version !== PKG.version) throw new Error(`npm/release.json is for ${RELEASE.version}, package is ${PKG.version}`)
    const url = `https://github.com/${REPO}/releases/download/v${RELEASE.version}/${RELEASE.asset}`
    log(`Binaries: fastuse ${RELEASE.version} from ${url}`)
    if (ch.dryRun) return log(`  would download, check sha256 ${RELEASE.sha256}, install to ${r.bin}`)
    const zip = await download(url)
    const got = sha256(zip)
    if (got !== RELEASE.sha256) throw new Error(`checksum mismatch for ${RELEASE.asset}: expected ${RELEASE.sha256}, got ${got}; nothing was installed`)
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'fastuse-'))
    const zipPath = path.join(tmp, RELEASE.asset)
    fs.writeFileSync(zipPath, zip)
    const tar = path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe')
    if (!exists(tar)) throw new Error(`${tar} not found; it ships with Windows 10 1803 and later`)
    execFileSync(tar, ['-xf', zipPath, '-C', tmp], { stdio: 'ignore' })
    src = tmp
  }
  placeBinaries(src, r.bin, ch)
  if (ch.dryRun) return
  const v = runCli(path.join(r.bin, 'fastuse-cli.exe'), ['--version'])
  if (v.status !== 0) throw new Error(`installed fastuse-cli.exe does not run: ${v.stderr || v.error}`)
  log(`  ${v.stdout.trim()}`)
}

// ---------------------------------------------------------------- skill

function skillText(file, r) {
  const text = fs.readFileSync(path.join(PKG_DIR, 'skills', 'fastuse', file), 'utf8')
  return text.replaceAll('{{FASTUSE_CLI}}', path.join(r.bin, 'fastuse-cli.exe'))
}

function installSkill(dir, r, ch) {
  for (const f of SKILL_FILES) ch.write(path.join(dir, 'fastuse', f), skillText(f, r), 'skill')
  return path.join(dir, 'fastuse')
}

// ---------------------------------------------------------------- MCP per agent

const mcpExe = (r) => path.join(r.bin, 'fastuse-mcp.exe')

function claudeCodeMcp(r, ch, remove) {
  const claude = onPath('claude')
  if (!claude) {
    log('  claude not on PATH; register by hand: claude mcp add fastuse -s user -- "' + mcpExe(r) + '"')
    return false
  }
  const args = remove ? ['mcp', 'remove', 'fastuse', '-s', 'user'] : ['mcp', 'add', 'fastuse', '-s', 'user', '--', mcpExe(r)]
  log(`  ${ch.dryRun ? 'would run' : 'run'} claude ${args.join(' ')}`)
  if (ch.dryRun) return true
  if (!remove) spawnSync(claude, ['mcp', 'remove', 'fastuse', '-s', 'user'], { shell: claude.endsWith('.cmd'), stdio: 'ignore' })
  const quoted = args.map(a => (/[\s"]/.test(a) ? `"${a}"` : a))
  const res = spawnSync(claude, claude.endsWith('.cmd') ? quoted : args, { shell: claude.endsWith('.cmd'), encoding: 'utf8' })
  if (res.status !== 0 && !remove) throw new Error(`claude mcp add failed: ${res.error?.message || res.stderr || res.stdout}`)
  return true
}

function jsonMcp(file, r, ch, remove) {
  if (!remove && !exists(path.dirname(file))) return false
  let cfg
  try {
    cfg = readJson(file)
  } catch (e) {
    log(`  skipped ${file}: not valid JSON (${e.message}); add the server by hand`)
    return false
  }
  if (remove) {
    if (!cfg.mcpServers || !cfg.mcpServers.fastuse) return false
    delete cfg.mcpServers.fastuse
  } else {
    cfg.mcpServers = { ...(cfg.mcpServers || {}), fastuse: { command: mcpExe(r), args: [] } }
  }
  ch.write(file, JSON.stringify(cfg, null, 2) + '\n', remove ? 'remove MCP server' : 'MCP server')
  return true
}

const tomlLiteral = (s) => `'${s}'`

function codexMcp(r, ch, remove) {
  const file = r.codexConfig
  const text = exists(file) ? fs.readFileSync(file, 'utf8') : ''
  if (remove) {
    if (!text.includes(MARK_BEGIN)) return false
    ch.write(file, stripBlock(text), 'remove MCP server')
    return true
  }
  if (/^\s*\[mcp_servers\.fastuse\]/m.test(stripBlock(text))) {
    log(`  ${file} already defines [mcp_servers.fastuse] outside the managed block; left as is`)
    return false
  }
  ch.write(file, withBlock(text, [
    '[mcp_servers.fastuse]',
    `command = ${tomlLiteral(mcpExe(r))}`,
    'args = []',
    'startup_timeout_sec = 30',
  ]), 'MCP server')
  return true
}

const yamlSingle = (s) => `'${s.replaceAll("'", "''")}'`

function dshMcp(r, profile, ch, remove) {
  const file = path.join(r.dshHome, 'profiles', profile, 'cordis.patch.yml')
  if (!exists(path.dirname(file))) {
    if (!remove) log(`  DeepSeek Harness profile "${profile}" not found under ${r.dshHome}\\profiles; skipped MCP`)
    return false
  }
  const text = exists(file) ? fs.readFileSync(file, 'utf8') : ''
  if (remove) {
    if (!text.includes(MARK_BEGIN)) return false
    ch.write(file, emptyListIfBare(stripBlock(text)), 'remove MCP server row')
    return true
  }
  // A fresh profile patch is a flow-style empty list; block items cannot follow it.
  const base = stripBlock(text).replace(/^\[\]\s*$/m, '')
  ch.write(file, withBlock(base, [
    '- insert:',
    '    - id: mcp-server-fastuse',
    "      name: '@deepseek-ai/dsh-mcp-manager/server'",
    '      config:',
    '        serverName: fastuse',
    '        transport: stdio',
    `        command: ${yamlSingle(mcpExe(r))}`,
  ]), 'MCP server row')
  return true
}

// A patch with no entries left must still be a YAML list.
function emptyListIfBare(text) {
  const meaningful = text.split(/\r?\n/).some(l => l.trim() && !l.trim().startsWith('#'))
  return meaningful ? text : text.replace(/\s*$/, '\n[]\n')
}

// ---------------------------------------------------------------- commands

async function install(opts) {
  if (process.platform !== 'win32' || process.arch !== 'x64') fail(`fastuse runs on Windows x64 only (this is ${process.platform}-${process.arch})`)
  const r = roots()
  const ch = new Changes(opts.dryRun)
  const detected = detectAgents(r)
  const agents = opts.agents || AGENTS.filter(a => detected[a])
  log(`Agents: ${agents.length ? agents.join(', ') : 'none detected (binaries and CLI only)'}`)

  await installBinaries(r, opts, ch)

  const previous = readManifest(r)
  const manifest = { version: opts.from ? `local:${path.resolve(opts.from)}` : RELEASE.version, bin: r.bin, skills: [], mcp: [] }

  log('Skill:')
  if (agents.includes('claude-code')) manifest.skills.push(installSkill(r.claudeSkills, r, ch))
  if (agents.some(a => a === 'codex' || a === 'gemini' || a === 'dsh')) manifest.skills.push(installSkill(r.agentsSkills, r, ch))
  if (!manifest.skills.length) log('  no agent that loads skills was selected')

  log('MCP:')
  // One agent failing must not leave the others half-done and unrecorded.
  const failed = []
  for (const agent of agents) {
    const wanted = agent === 'claude-desktop' || opts.mcp
    if (!wanted) continue
    let done = false
    try {
      if (agent === 'claude-code') done = claudeCodeMcp(r, ch, false)
      if (agent === 'claude-desktop') done = jsonMcp(r.claudeDesktopConfig, r, ch, false)
      if (agent === 'codex') done = codexMcp(r, ch, false)
      if (agent === 'gemini') done = jsonMcp(r.geminiSettings, r, ch, false)
      if (agent === 'dsh') done = dshMcp(r, opts.dshProfile, ch, false)
    } catch (e) {
      failed.push(agent)
      log(`  ${agent}: ${e.message}`)
    }
    if (done) manifest.mcp.push(agent === 'dsh' ? { agent, profile: opts.dshProfile } : { agent })
  }
  if (!manifest.mcp.length) log(`  none${opts.mcp ? '' : ' (pass --mcp to register the MCP server too)'}`)

  // Keep registrations from earlier runs that this run did not touch.
  for (const old of previous?.mcp || []) if (!manifest.mcp.some(m => m.agent === old.agent && m.profile === old.profile)) manifest.mcp.push(old)
  for (const s of previous?.skills || []) if (!manifest.skills.includes(s)) manifest.skills.push(s)
  if (!opts.dryRun) {
    fs.mkdirSync(r.data, { recursive: true })
    fs.writeFileSync(r.manifest, JSON.stringify(manifest, null, 2) + '\n')
  }

  if (opts.dryRun) return log('\nDry run: nothing was changed.')
  if (failed.length) fail(`MCP registration failed for ${failed.join(', ')}; everything else is installed and recorded`)
  log(`
Done. CLI: ${path.join(r.bin, 'fastuse-cli.exe')}
Restart your agent so it loads the skill${manifest.mcp.length ? ' and MCP server' : ''}.
The daemon starts elevated on first use; \`fastuse-cli install-autostart\` makes that one UAC prompt the last.`)
}

async function uninstall(opts) {
  const r = roots()
  const ch = new Changes(opts.dryRun)
  const m = readManifest(r)
  if (!m) fail(`nothing to uninstall: no ${r.manifest}`)
  for (const reg of m.mcp) {
    if (reg.agent === 'claude-code') claudeCodeMcp(r, ch, true)
    if (reg.agent === 'claude-desktop') jsonMcp(r.claudeDesktopConfig, r, ch, true)
    if (reg.agent === 'codex') codexMcp(r, ch, true)
    if (reg.agent === 'gemini') jsonMcp(r.geminiSettings, r, ch, true)
    if (reg.agent === 'dsh') dshMcp(r, reg.profile, ch, true)
  }
  for (const dir of m.skills) {
    // Only a directory that still holds a fastuse skill is ours to delete.
    const skill = path.join(dir, 'SKILL.md')
    if (exists(skill) && /^name:\s*fastuse\s*$/m.test(fs.readFileSync(skill, 'utf8'))) ch.removeDir(dir)
  }
  const cli = path.join(m.bin, 'fastuse-cli.exe')
  if (!opts.dryRun && exists(cli)) runCli(cli, ['stop'], 10000)
  if (exists(m.bin)) {
    log(`  ${opts.dryRun ? 'would remove' : 'remove'} ${m.bin}`)
    if (!opts.dryRun) {
      for (const f of fs.readdirSync(m.bin)) {
        const p = path.join(m.bin, f)
        try {
          fs.unlinkSync(p)
        } catch {
          fs.renameSync(p, `${p}.old-${ch.stamp}`)
          log(`  ${f} is still running; renamed aside, delete it after the daemon exits`)
        }
      }
      try {
        fs.rmdirSync(m.bin)
      } catch {}
    }
  }
  if (!opts.dryRun) fs.rmSync(r.manifest, { force: true })
  log(`Removed. Logs and config.toml in ${r.data} were kept.`)
}

function status() {
  const r = roots()
  const detected = detectAgents(r)
  const m = readManifest(r)
  log(`Package ${PKG.version}, release ${RELEASE.version}`)
  log(`Detected agents: ${AGENTS.filter(a => detected[a]).join(', ') || 'none'}`)
  if (!m) return log('Not installed.')
  const cli = path.join(m.bin, 'fastuse-cli.exe')
  const v = exists(cli) ? runCli(cli, ['--version']).stdout.trim() : 'missing'
  log(`Installed: ${m.version} (${v}) in ${m.bin}`)
  log(`Skills: ${m.skills.join(', ') || 'none'}`)
  log(`MCP: ${m.mcp.map(x => x.agent + (x.profile ? `:${x.profile}` : '')).join(', ') || 'none'}`)
}

const opts = parseArgs(process.argv.slice(2))
try {
  if (opts.command === 'help') log(USAGE)
  else if (opts.command === 'status') status()
  else if (opts.command === 'uninstall') await uninstall(opts)
  else await install(opts)
} catch (e) {
  fail(e.message)
}
