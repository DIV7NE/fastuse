// Runs the installer against a scratch home with existing agent configs and
// checks install, re-install and uninstall. Binaries come from --from, so no
// network. Claude Code is tested for the skill only: its MCP step calls the
// real `claude` CLI.
//
//   node npm/test.mjs [build-dir]     (default: target/release)

import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const build = path.resolve(process.argv[2] || path.join(repo, 'target', 'release'))
const home = fs.mkdtempSync(path.join(os.tmpdir(), 'fastuse-test-'))
const env = {
  ...process.env,
  USERPROFILE: home,
  LOCALAPPDATA: path.join(home, 'AppData', 'Local'),
  APPDATA: path.join(home, 'AppData', 'Roaming'),
}
delete env.CODEX_HOME
delete env.DSH_HOME
delete env.DSH_AGENTS_HOME

const p = (...xs) => path.join(home, ...xs)
const put = (f, text) => (fs.mkdirSync(path.dirname(f), { recursive: true }), fs.writeFileSync(f, text))
const read = (f) => fs.readFileSync(f, 'utf8')

const files = {
  claudeDesktop: p('AppData', 'Roaming', 'Claude', 'claude_desktop_config.json'),
  codex: p('.codex', 'config.toml'),
  gemini: p('.gemini', 'settings.json'),
  dshDesktop: p('.dsh', 'profiles', 'desktop', 'cordis.patch.yml'),
  dshFresh: p('.dsh', 'profiles', 'fresh', 'cordis.patch.yml'),
}
const original = {
  claudeDesktop: '{\n  "mcpServers": {\n    "other": { "command": "x.exe" }\n  },\n  "theme": "dark"\n}\n',
  codex: 'model = "gpt-5"\r\n\r\n[mcp_servers.other]\r\ncommand = "other.exe"\r\n',
  gemini: '{ "theme": "Default" }',
  dshDesktop: '# user patch\n- id: ui-chat\n  name: "@deepseek-ai/dsh-client-ui-chat"\n  config:\n    transcriptView: standard\n',
  dshFresh: '# fresh profile\n[]\n',
}
for (const k of Object.keys(files)) put(files[k], original[k])
fs.mkdirSync(p('.claude'), { recursive: true })

function run(...args) {
  const r = spawnSync(process.execPath, [path.join(repo, 'npm', 'fastuse.mjs'), ...args], { env, encoding: 'utf8' })
  if (r.status !== 0) throw new Error(`fastuse ${args.join(' ')} failed:\n${r.stdout}\n${r.stderr}`)
  return r.stdout
}

const mcpExe = p('AppData', 'Local', 'fastuse', 'bin', 'fastuse-mcp.exe')
const cliExe = p('AppData', 'Local', 'fastuse', 'bin', 'fastuse-cli.exe')

function checkInstalled() {
  for (const exe of ['fastuse-cli.exe', 'fastuse-daemon.exe', 'fastuse-mcp.exe']) assert.ok(fs.existsSync(p('AppData', 'Local', 'fastuse', 'bin', exe)), exe)
  for (const dir of [p('.claude', 'skills', 'fastuse'), p('.agents', 'skills', 'fastuse')]) {
    const skill = read(path.join(dir, 'SKILL.md'))
    assert.ok(skill.includes(cliExe), `skill in ${dir} names the installed CLI`)
    assert.ok(!skill.includes('{{FASTUSE_CLI}}'), 'path token replaced')
    assert.ok(fs.existsSync(path.join(dir, 'REFERENCE.md')))
  }
  const cd = JSON.parse(read(files.claudeDesktop))
  assert.equal(cd.mcpServers.fastuse.command, mcpExe)
  assert.equal(cd.mcpServers.other.command, 'x.exe', 'other servers kept')
  assert.equal(cd.theme, 'dark', 'other settings kept')
  assert.equal(JSON.parse(read(files.gemini)).mcpServers.fastuse.command, mcpExe)
  const codex = read(files.codex)
  assert.equal(codex.match(/\[mcp_servers\.fastuse\]/g).length, 1, 'one codex block')
  assert.ok(codex.includes(`command = '${mcpExe}'`))
  assert.ok(codex.startsWith(original.codex), 'codex config untouched above the block')
  for (const f of [files.dshDesktop]) {
    const y = read(f)
    assert.equal(y.match(/serverName: fastuse/g).length, 1, 'one dsh row')
    assert.ok(y.startsWith(original.dshDesktop), 'dsh patch untouched above the block')
    assert.ok(y.includes(`command: '${mcpExe}'`))
  }
}

try {
  run('install', '--agent', 'claude-code', '--from', build)
  run('install', '--agent', 'claude-desktop,codex,gemini,dsh', '--mcp', '--from', build)
  // A profile patch that is a bare `[]` must stay valid YAML once the row is added.
  run('install', '--agent', 'dsh', '--mcp', '--dsh-profile', 'fresh', '--from', build)
  checkInstalled()
  const fresh = read(files.dshFresh)
  assert.ok(!/^\[\]\s*$/m.test(fresh), 'bare [] removed when a row is added')
  assert.ok(fresh.includes('- insert:'))

  // Re-running changes nothing that matters and duplicates nothing.
  run('install', '--agent', 'claude-desktop,codex,gemini,dsh', '--mcp', '--from', build)
  checkInstalled()

  const manifest = JSON.parse(read(p('AppData', 'Local', 'fastuse', 'install.json')))
  assert.equal(manifest.skills.length, 2)
  assert.deepEqual(manifest.mcp.map(m => m.agent + (m.profile ? ':' + m.profile : '')).sort(),
    ['claude-desktop', 'codex', 'dsh:desktop', 'dsh:fresh', 'gemini'])

  const st = run('status')
  assert.ok(st.includes('Skills:') && st.includes('dsh:fresh'), st)

  // Dry run writes nothing.
  const before = read(files.codex)
  run('uninstall', '--dry-run')
  assert.equal(read(files.codex), before)

  run('uninstall')
  assert.equal(read(files.codex), original.codex, 'codex restored byte for byte')
  assert.equal(read(files.dshDesktop), original.dshDesktop, 'dsh desktop patch restored')
  assert.equal(read(files.dshFresh), original.dshFresh, 'dsh fresh patch back to []')
  assert.deepEqual(JSON.parse(read(files.claudeDesktop)), JSON.parse(original.claudeDesktop))
  assert.deepEqual(JSON.parse(read(files.gemini)), { theme: 'Default', mcpServers: {} })
  assert.ok(!fs.existsSync(p('.claude', 'skills', 'fastuse')))
  assert.ok(!fs.existsSync(p('.agents', 'skills', 'fastuse')))
  assert.ok(!fs.existsSync(p('AppData', 'Local', 'fastuse', 'install.json')))
  console.log('ok: install, re-install, status, dry run and uninstall')
} finally {
  fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
}
