// Process/port/lock helpers for quiet-accept.mjs. Only owns processes it starts itself.
import fs from 'node:fs'
import net from 'node:net'
import path from 'node:path'
import crypto from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { RUNTIME, REPO_ROOT, ensureRuntime, assertInsideRuntime } from './quiet-build.mjs'

const PS1 = path.join(REPO_ROOT, 'tools', 'accept', 'quiet-launch.ps1')

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

export function isPidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false
  try { process.kill(pid, 0); return true } catch (err) { return err?.code === 'EPERM' }
}

export async function waitPidGone(pid, timeoutMs = 5000) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (!isPidAlive(pid)) return true
    await sleep(100)
  }
  return !isPidAlive(pid)
}

export class LogRing {
  constructor(limit = 100) { this.limit = limit; this.lines = [] }
  push(chunk) {
    for (const line of String(chunk).replace(/\r/g, '').split('\n')) {
      if (!line) continue
      this.lines.push(line)
      if (this.lines.length > this.limit) this.lines.shift()
    }
  }
  attach(child, label = '') {
    const onData = (chunk) => this.push(label + String(chunk))
    child.stdout?.on('data', onData)
    child.stderr?.on('data', onData)
  }
  tail(n = 30) { return this.lines.slice(-n).join('\n') }
}

export async function assertPortFree(port, label = 'port') {
  await new Promise((resolve, reject) => {
    const server = net.createServer()
    server.unref()
    server.once('error', (err) => {
      reject(new Error(`${label} ${port} is not free on 127.0.0.1: ${err.code || err.message}`))
    })
    server.listen({ host: '127.0.0.1', port, exclusive: true }, () => server.close(() => resolve()))
  })
}

export async function waitForHttp(url, { timeoutMs = 45000, check = () => null, intervalMs = 250 } = {}) {
  const deadline = Date.now() + timeoutMs
  let last = 'no response'
  while (Date.now() < deadline) {
    const stopReason = check()
    if (stopReason) throw new Error(stopReason)
    const ctrl = new AbortController()
    const timer = setTimeout(() => ctrl.abort(), 1200)
    try {
      const res = await fetch(url, { signal: ctrl.signal, cache: 'no-store' })
      if (res.ok) return
      last = `HTTP ${res.status}`
    } catch (err) { last = err?.message || String(err) } finally { clearTimeout(timer) }
    await sleep(intervalMs)
  }
  throw new Error(`HTTP endpoint not ready in ${timeoutMs}ms: ${url} (${last})`)
}

function readLock(lockPath) {
  try { return JSON.parse(fs.readFileSync(lockPath, 'utf8')) } catch (err) {
    throw new Error(`single-instance lock exists but is unreadable (${lockPath}): ${err.message}; inspect it manually before rerunning`)
  }
}

/** Exclusive run/build lock under target/quiet-accept. Refuses a live owner; clears a dead owner's stale lock. */
export function acquireLock(purpose, extra = {}) {
  ensureRuntime()
  const lockPath = path.join(RUNTIME, 'single-instance.lock')
  const token = crypto.randomUUID()
  const payload = { schema: 'phx.quiet-lock.v1', token, runnerPid: process.pid, purpose, startedAt: new Date().toISOString(), ...extra }
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const fd = fs.openSync(lockPath, 'wx')
      try { fs.writeFileSync(fd, JSON.stringify(payload, null, 2) + '\n', 'utf8') } finally { fs.closeSync(fd) }
      return () => {
        try {
          const cur = readLock(lockPath)
          if (cur.token === token) fs.unlinkSync(lockPath)
        } catch { /* best effort; never delete another owner's lock */ }
      }
    } catch (err) {
      if (err.code !== 'EEXIST') throw err
      const existing = readLock(lockPath)
      if (existing.runnerPid && isPidAlive(existing.runnerPid)) {
        throw new Error(`another quiet acceptance command is active (pid ${existing.runnerPid}, purpose ${existing.purpose}); refusing to start a second instance`)
      }
      if (attempt === 0) {
        console.log(`[quiet] removing stale lock from dead runner pid ${existing.runnerPid ?? '?'}`)
        fs.unlinkSync(lockPath)
        continue
      }
      throw new Error(`could not acquire single-instance lock ${lockPath}`)
    }
  }
  throw new Error(`could not acquire single-instance lock ${lockPath}`)
}

export function resetDedicatedDirs() {
  const names = ['appdata', 'webview2', 'tmp', 'env', 'roaming', 'local', 'edge-profile']
  const removed = []
  for (const name of names) {
    const target = assertInsideRuntime(path.join(RUNTIME, name), name)
    if (fs.existsSync(target)) { fs.rmSync(target, { recursive: true, force: true }); removed.push(name) }
  }
  return removed
}

export function findEdge(override) {
  const candidates = []
  if (override) candidates.push(path.resolve(override))
  if (process.env.PHX_EDGE_EXE) candidates.push(path.resolve(process.env.PHX_EDGE_EXE))
  const pf86 = process.env['ProgramFiles(x86)']
  const pf = process.env.ProgramFiles
  const local = process.env.LOCALAPPDATA
  if (pf86) candidates.push(path.join(pf86, 'Microsoft', 'Edge', 'Application', 'msedge.exe'))
  if (pf) candidates.push(path.join(pf, 'Microsoft', 'Edge', 'Application', 'msedge.exe'))
  if (local) candidates.push(path.join(local, 'Microsoft', 'Edge', 'Application', 'msedge.exe'))
  const found = candidates.find((p) => p && fs.existsSync(p))
  if (!found) throw new Error(`msedge.exe not found (tried: ${candidates.join(', ')}); pass --edge <path>`)
  return found
}

async function spawnChecked(exe, args, opts, log) {
  const child = spawn(exe, args, { ...opts, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true })
  log.attach(child)
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`spawn timed out: ${exe}`)), 5000)
    child.once('spawn', () => { clearTimeout(timer); resolve() })
    child.once('error', (err) => { clearTimeout(timer); reject(err) })
  })
  return child
}

export async function startVite({ port, logLimit = 100 }) {
  const viteBin = path.join(REPO_ROOT, 'node_modules', 'vite', 'bin', 'vite.js')
  if (!fs.existsSync(viteBin)) throw new Error(`Vite not found at ${viteBin}; run npm install first`)
  const log = new LogRing(logLimit)
  const child = await spawnChecked(process.execPath, [viteBin, 'dev', '--host', '127.0.0.1', '--port', String(port), '--strictPort'], {
    cwd: REPO_ROOT,
    env: { ...process.env, BROWSER: 'none', NO_COLOR: '1' }
  }, log)
  const url = `http://127.0.0.1:${port}/`
  const proc = { kind: 'vite-dev-server', pid: child.pid, executable: process.execPath, args: ['vite', 'dev', '127.0.0.1', String(port)], child, log }
  try {
    await waitForHttp(url, {
      timeoutMs: 45000,
      check: () => child.exitCode !== null ? `Vite exited early (code ${child.exitCode}):\n${log.tail(20)}` : null
    })
  } catch (err) {
    await stopProcess(proc, { graceMs: 0 })
    err.message += `\n--- vite log tail ---\n${log.tail(30)}`
    throw err
  }
  return { ...proc, url }
}

export async function startHeadlessEdge({ exe, port, profileDir, width = 1100, height = 860 }) {
  fs.mkdirSync(profileDir, { recursive: true })
  const log = new LogRing(120)
  const args = [
    '--headless=new',
    '--mute-audio',
    `--remote-debugging-port=${port}`,
    '--remote-debugging-address=127.0.0.1',
    `--remote-allow-origins=http://127.0.0.1:${port}`,
    `--user-data-dir=${profileDir}`,
    '--no-first-run', '--no-default-browser-check',
    '--disable-background-networking', '--disable-component-update', '--disable-sync',
    '--disable-extensions', '--disable-default-apps',
    '--disable-background-timer-throttling', '--disable-renderer-backgrounding', '--disable-backgrounding-occluded-windows',
    '--disable-features=msEdgeFirstRunExperience,msEdgeSidebarV2,msEdgeTranslate',
    `--window-size=${width},${height}`, '--force-device-scale-factor=1',
    'about:blank'
  ]
  const child = await spawnChecked(exe, args, { cwd: RUNTIME, env: { ...process.env, NO_COLOR: '1' } }, log)
  return { kind: 'msedge-headless', pid: child.pid, executable: exe, args: ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${profileDir}`], child, log }
}

export function killTree(pid) {
  if (!isPidAlive(pid)) return { alreadyGone: true, status: 0, output: '' }
  const res = spawnSync('taskkill.exe', ['/PID', String(pid), '/T', '/F'], { windowsHide: true, encoding: 'utf8', timeout: 15000 })
  return { alreadyGone: false, status: res.status, output: `${res.stdout || ''}${res.stderr || ''}${res.error ? res.error.message : ''}`.trim() }
}

export async function stopProcess(proc, { graceMs = 0 } = {}) {
  if (!proc || !proc.pid) return { name: proc?.kind || 'unknown', ok: true, note: 'never started' }
  const child = proc.child
  if (graceMs > 0 && child && child.exitCode === null && isPidAlive(proc.pid)) {
    await Promise.race([new Promise((res) => child.once('exit', res)), sleep(graceMs)])
  }
  if (!isPidAlive(proc.pid)) {
    if (child && child.exitCode === null) await Promise.race([new Promise((res) => child.once('exit', res)), sleep(1000)])
    return { name: proc.kind, pid: proc.pid, ok: true, alreadyGone: true }
  }
  const killed = killTree(proc.pid)
  const gone = await waitPidGone(proc.pid, 6000)
  if (gone && child && child.exitCode === null) await Promise.race([new Promise((res) => child.once('exit', res)), sleep(1000)])
  return {
    name: proc.kind, pid: proc.pid, ok: gone,
    taskkillStatus: killed.status, alreadyGone: !!killed.alreadyGone,
    ...(gone ? {} : { error: `pid ${proc.pid} still alive after taskkill: ${killed.output}` })
  }
}

function parseHelperOutput(result) {
  const text = `${result.stdout || ''}`.trim()
  const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean)
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    if (!lines[i].startsWith('{')) continue
    try { return JSON.parse(lines[i]) } catch { /* keep looking */ }
  }
  throw new Error(`quiet-launch helper returned no JSON (exit ${result.status}): ${text || result.stderr || result.error?.message || 'no output'}`)
}

function runHelper(extraArgs) {
  const args = ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', PS1, ...extraArgs]
  const result = spawnSync('powershell.exe', args, { cwd: REPO_ROOT, encoding: 'utf8', windowsHide: true, timeout: 25000 })
  if (result.error) throw result.error
  const parsed = parseHelperOutput(result)
  if (result.status !== 0 || parsed.ok === false) throw new Error(parsed.error || `quiet-launch helper failed (exit ${result.status})`)
  return parsed
}

export function inspectForeground() {
  return runHelper(['-InspectForeground']).foreground
}

/**
 * Launch the owned editor hidden (SW_HIDE) on the caller's CURRENT desktop, under a Job Object,
 * with PHX_QUIET_ACCEPT=1 and without any activation/focus/input call. The historical export name
 * and desktopName argument are retained for callers, but the desktop is never switched or created:
 * WebView2 on an inactive desktop fails initialization with 0xC0000142. The launcher returns
 * foregroundBefore/foregroundAfter observations, checked fail-closed by quiet-accept.mjs.
 */
export function launchOnQuietDesktop({ binary, desktopName, workingDir, env }) {
  // Pass only an explicit allow-list of child overrides. The PowerShell helper itself starts with
  // the caller's normal environment, then applies these to its own process for CreateProcessW to inherit.
  // Tauri/WebView2 在本机非活动桌面会在 DLL 初始化阶段退出（0xC0000142）；改用 SW_HIDE
  // 启动在调用者桌面，绝不激活、移动或向窗口发系统输入。所有交互仍只走本进程 CDP。
  const extra = ['-Executable', binary, '-DesktopName', desktopName, '-WorkingDirectory', workingDir, '-HiddenOnCurrentDesktop']
  if (env?.TEMP) extra.push('-ChildTemp', env.TEMP)
  if (env?.APPDATA) extra.push('-ChildAppData', env.APPDATA)
  if (env?.LOCALAPPDATA) extra.push('-ChildLocalAppData', env.LOCALAPPDATA)
  if (env?.WEBVIEW2_USER_DATA_FOLDER) extra.push('-ChildWebView2UserData', env.WEBVIEW2_USER_DATA_FOLDER)
  return runHelper(extra)
}
