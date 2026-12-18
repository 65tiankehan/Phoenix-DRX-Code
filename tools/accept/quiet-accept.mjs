#!/usr/bin/env node
// Quiet single-instance acceptance runner. This is tooling only: it never edits product code or tests.
import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import {
  RUNTIME, EVIDENCE_ROOT, buildQuietEditor, loadBuild, WEBVIEW2_DIR, QUIET_CDP_PORT, editorBrowserArgs
} from './quiet-build.mjs'
import { openPage } from './quiet-cdp.mjs'
import { buildMockInitScript, readMockLog } from './quiet-mock-init.mjs'
import {
  assertPortFree, acquireLock, resetDedicatedDirs, findEdge, startVite, startHeadlessEdge,
  isPidAlive, waitPidGone, stopProcess, inspectForeground, launchOnQuietDesktop
} from './quiet-process.mjs'
import { makeContext, withTimeout, safeClone } from './quiet-context.mjs'
import { loadFixtureManifest, materializeFixture } from './quiet-fixture.mjs'

const HELP = `Phoenix-DRX 静默验收工具（只写 tools/accept，不改产品代码/测试）

用法：
  node tools/accept/quiet-accept.mjs build
  node tools/accept/quiet-accept.mjs run --spec tools/accept/quiet-example.spec.mjs
  node tools/accept/quiet-accept.mjs run --spec <spec.mjs> --mode renderer-mock [选项]
  node tools/accept/quiet-accept.mjs --help

build
  用验收专用 overlay 编译 debug 原版编辑器（无 bundle），二进制、编译目标、数据目录、日志均落在
  src-tauri/target/quiet-accept。它不启动任何窗口。不要用 npm run tauri build/dev 代替。

run 选项：
  --mode editor-real|renderer-mock  省略时取 spec.backend；两者同时给出时必须一致。
  --route <应用内路由，如 /settings>  省略则停在各后端初始页；不能是外部 URL。
  --out <证据目录>                 省略则落在 src-tauri/target/quiet-accept/evidence/<mode>-<时间>-<pid>。
  --fresh-data                    在持锁后清空专用运行数据（只清 quiet-accept 下的 appdata/webview2/tmp/
                                  env/roaming/local/edge-profile，不动产品真实目录和旧证据）。
  --fixture <manifest.json>      仅 editor-real，且必须同时给 --fresh-data。持锁并清空后，按清单把明确给定的
                                  隔离 SPT_Runtime/profile/数据库副本复制到 appdata/semantics/SPT_Runtime，
                                  生成指向该副本的 appdata/config.json、可选 state.json/settings.json。
                                  --seed-config 是本选项的别名；源目录只读，详见 QUIET-ACCEPTANCE.md。
  --timeout <ms>                  场景超时，默认取 spec.timeoutMs 或 120000。
  --cdp-port <port>               仅 127.0.0.1 的 CDP 调试端口。editor-real 固定 9477（编译进验收构建的
                                  window.additionalBrowserArgs，由 wry 显式传给 WebView2）；renderer-mock 可改，默认 9477。
  --vite-port <port>              renderer-mock 的 Vite 端口，默认 1477，不与 CDP 端口相同。
  --edge <msedge.exe>             renderer-mock 可选显式 Edge 路径（也可用 PHX_EDGE_EXE）。

两种证据，互不替代：
  editor-real    原版完整页面 + 真实 Tauri 后端。验收构建用 appDirectoriesOverride 把 Tauri 应用目录
                 编到专用 appdata；WebView2 不放自定义 dataDirectory，沿用
                 覆盖后的 app local data 目录，并以 WEBVIEW2_USER_DATA_FOLDER 和重定向的 TEMP/APPDATA 作隔离。
                 window.additionalBrowserArgs 编译加入回环 CDP 与后台节流参数（wry 不会合并环境变量里的浏览器参数），
                 不用无窗口模式。Tauri/WebView2 在非活动桌面会 0xC0000142；当前路线是当前桌面 SW_HIDE 隐藏窗口。
                 验收 overlay 设 visible=false/focus=false；子进程仅 PHX_QUIET_ACCEPT=1 时跳过 tray、外部登录恢复、更新检查。
                 前台守卫只读采样创建前后、CDP 就绪后及结束时的前台 PID；样本不可读或属于该编辑器即失败。
                 不激活、不聚焦、不切桌面，不发送任何 OS 键鼠输入；真实窗口/焦点与真实后端仍须实跑取证。
  renderer-mock  仅无头 Edge --headless=new + Vite 开发服务器；在文档加载前注入纯 JS 的 mock IPC。只证明前端
                 渲染器 DOM/输入/布局/交互，不调用 Rust 命令、不证明真实 IPC 数据或 Tauri 窗口行为。
                 每个未声明命令会显式抛错并写进 result.json 的 mockCalls，不存在回退真实桌面浏览器的路径。

输入与截图：
  场景只经 ctx 下的 CDP Runtime.evaluate / Input.dispatchMouseEvent / Input.insertText / Input.dispatchKeyEvent /
  Input.dispatchDragEvent / Page.captureScreenshot；没有 SendKeys、SendInput、CUA、真实桌面键鼠。
  运行期间持有 single-instance.lock，别的 quiet-accept 命令会拒绝并发；正常或失败路径都只回收自己启动的 PID 树。
  退出码：0 场景及清理均通过；1 场景/取证/隔离检查/清理失败（仍会写 result.json）；2 用法或加载失败。
`

const MODE_ALIASES = Object.freeze({ editor: 'editor-real', 'renderer-mock': 'renderer-mock', 'editor-real': 'editor-real', 'tauri-real': 'editor-real' })
const ALLOWED_FLAGS = new Set(['mode', 'spec', 'route', 'out', 'timeout', 'cdp-port', 'vite-port', 'edge', 'fixture', 'seed-config'])

function parseFlags(argv) {
  const flags = {}
  for (let i = 0; i < argv.length; i += 1) {
    const raw = argv[i]
    if (raw === '--help' || raw === '-h') { flags.help = true; continue }
    if (!raw.startsWith('--')) throw new Error(`unexpected positional argument: ${raw}`)
    let key = raw.slice(2)
    let value
    const eq = key.indexOf('=')
    if (eq >= 0) { value = key.slice(eq + 1); key = key.slice(0, eq) }
    if (key === 'fresh-data') {
      if (value !== undefined) throw new Error('--fresh-data does not take a value')
      flags.freshData = true
      continue
    }
    if (!ALLOWED_FLAGS.has(key)) throw new Error(`unknown option --${key}`)
    if (value === undefined) {
      i += 1
      if (i >= argv.length || argv[i].startsWith('--')) throw new Error(`option --${key} needs a value`)
      value = argv[i]
    }
    if (!value) throw new Error(`option --${key} needs a non-empty value`)
    flags[key] = value
  }
  return flags
}

function intFlag(raw, name, { min = 1, max = 2147483647, fallback } = {}) {
  if (raw === undefined) return fallback
  if (!/^[0-9]+$/.test(String(raw))) throw new Error(`${name} must be a positive integer (got ${JSON.stringify(raw)})`)
  const value = Number(raw)
  if (!Number.isSafeInteger(value) || value < min || value > max) throw new Error(`${name} must be in ${min}..${max} (got ${raw})`)
  return value
}

function normalizeMode(value) {
  const normalized = MODE_ALIASES[value]
  if (!normalized) throw new Error(`unknown mode ${JSON.stringify(value)}; expected editor-real or renderer-mock`)
  return normalized
}

function normalizeRoute(route, origin, label = 'route') {
  if (route === null || route === undefined) return null
  if (typeof route !== 'string' || !route) throw new Error(`${label} must be a non-empty app route`)
  if (/^[A-Za-z][A-Za-z0-9+.-]*:/.test(route) || route.startsWith('//')) throw new Error(`${label} must be origin-relative, not an external URL: ${route}`)
  const url = new URL(route, `${origin}/`)
  if (url.origin !== origin) throw new Error(`${label} escapes the owned origin ${origin}: ${route}`)
  return url.href
}

function stampForPath() { return new Date().toISOString().replace(/[:.]/g, '-') }
function serializeError(err) {
  return { name: err?.name || 'Error', message: err?.message || String(err), stack: typeof err?.stack === 'string' ? err.stack.split('\n').slice(0, 10).join('\n') : undefined }
}
function writeJson(file, value) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.writeFileSync(file, JSON.stringify(value, null, 2) + '\n', 'utf8')
}
function appendEvidenceLog(file, line) {
  try { fs.appendFileSync(file, `[${new Date().toISOString()}] ${line}\n`, 'utf8') } catch { /* stdout/stderr remains */ }
}

async function commandBuild(flags) {
  if (flags.freshData) throw new Error('--fresh-data applies to run, not build')
  const release = acquireLock('build')
  try {
    console.log('[quiet] building isolated acceptance editor (no window is started by build)...')
    const result = await buildQuietEditor()
    const report = { ok: true, command: 'build', ...result }
    console.log(`[quiet] BUILD OK ${result.binary}`)
    console.log(`[quiet] manifest: ${path.join(RUNTIME, 'build.json')}`)
    return report
  } finally { release() }
}

function validateMock(spec) {
  if (!spec.mock || typeof spec.mock !== 'object' || Array.isArray(spec.mock)) throw new Error('renderer-mock spec must export a plain object `mock` mapping IPC command names to JSON values or functions')
  for (const command of Object.keys(spec.mock)) if (!command) throw new Error('mock keys must be non-empty IPC command names')
  // Keep original values/functions intact: quiet-mock-init serializes each handler's source into the init script.
  return spec.mock
}

async function startRenderer({ resources, flags, routeRequested, mock, evidenceDir, reportLog, extra }) {
  const edgeExe = findEdge(flags.edge)
  await assertPortFree(flags.vitePort, '--vite-port')
  await assertPortFree(flags.cdpPort, '--cdp-port')
  const vite = await startVite({ port: flags.vitePort })
  resources.vite = vite
  resources.owned.push({ kind: vite.kind, pid: vite.pid, executable: vite.executable, args: vite.args, purpose: 'owned frontend dev server, loopback only' })
  const viteOrigin = new URL(vite.url).origin
  const targetUrl = normalizeRoute(routeRequested, viteOrigin, '--route')
  if (targetUrl === null) throw new Error('renderer-mock needs a route (about:blank has no application DOM)')
  const edge = await startHeadlessEdge({ exe: edgeExe, port: flags.cdpPort, profileDir: path.join(RUNTIME, 'edge-profile') })
  resources.edge = edge
  resources.owned.push({ kind: edge.kind, pid: edge.pid, executable: edge.executable, args: edge.args, purpose: 'owned headless renderer, loopback CDP only' })
  extra.rendererLogTails = { vite: () => vite.log.tail(40), edge: () => edge.log.tail(40) }
  const page = await openPage(flags.cdpPort, (targets) => targets.find((t) => t.type === 'page' && (t.url === 'about:blank' || t.url.startsWith('edge://newtab') || t.url.startsWith('chrome://newtab'))) || targets.find((t) => t.type === 'page'), { timeoutMs: 30000 })
  resources.page = page
  await page.send('Page.addScriptToEvaluateOnNewDocument', { source: buildMockInitScript(mock) }, 10000)
  resources.phase = 'renderer navigation'
  await page.navigate(targetUrl, { timeoutMs: 30000 })
  await page.waitFor(`location.origin === ${JSON.stringify(viteOrigin)}`, { timeoutMs: 8000, description: 'expected Vite renderer origin' })
  await page.waitFor('!!globalThis.__PHX_QUIET_MOCK__', { timeoutMs: 8000, description: 'quiet mock transport installed before app scripts' })
  const probe = JSON.parse(await page.evaluate(`JSON.stringify({href: location.href, title: document.title, mockInstalled: !!window.__PHX_QUIET_MOCK__, mockEntries: Object.keys(window.__PHX_QUIET_MOCK__?.handlers || {}), browser: navigator.userAgent})`))
  const info = { mode: 'renderer-mock', backend: 'renderer-only-ipc-mocked', edgeExe, viteUrl: vite.url, targetUrl, browserVersion: page.version.Browser, runtimeProbe: probe }
  const display = { kind: 'msedge --headless=new', visibleOnUserDesktop: false, note: 'No Edge window on the user desktop; DOM/input evidence is renderer-only.' }
  extra.viteLogFile = path.join(evidenceDir, 'vite.log')
  fs.writeFileSync(extra.viteLogFile, '(tail flushed at end of run)\n', 'utf8')
  appendEvidenceLog(reportLog, `renderer ready at ${targetUrl}; vite pid=${vite.pid}, edge pid=${edge.pid}`)
  return { info, display }
}

function mainTauriTargets(targets) {
  return (Array.isArray(targets) ? targets : []).filter((t) => {
    if (t.type !== 'page') return false
    try {
      const u = new URL(t.url)
      const pathname = u.pathname.replace(/\/+$/, '') || '/'
      return u.hostname === 'tauri.localhost' && pathname !== '/tray' && pathname !== '/update-window'
    } catch { return false }
  })
}

// The guard is observation-only: GetForegroundWindow + GetWindowThreadProcessId/GetWindowTextW,
// invoked in a hidden PowerShell process (windowsHide). It never activates or focuses a window.
// A missing/unreadable sample is a failure, not a pass. A user changing focus to an unrelated
// process is allowed; only a foreground window owned by THIS editor PID trips the guard.
function recordForeground(resources, at, fg) {
  const editorPid = Number(resources.editor.pid)
  const pid = Number(fg?.pid)
  const valid = !!fg && Number.isInteger(pid) && pid >= 0
  const sample = {
    at, atTime: new Date().toISOString(), editorPid, method: 'read-only GetForegroundWindow sample',
    ok: valid, foregroundPid: valid ? pid : null, foregroundHwnd: valid ? (fg?.hwnd ?? null) : null,
    foregroundTitle: valid ? (fg?.title ?? null) : null, stolen: valid ? pid === editorPid : null
  }
  if (!valid) sample.error = 'foreground helper returned no valid pid'
  resources.foregroundSamples.push(sample)
  return sample
}

function sampleForeground(resources, at, knownForeground) {
  if (!resources.editor) return null
  if (knownForeground !== undefined) return recordForeground(resources, at, knownForeground)
  try { return recordForeground(resources, at, inspectForeground()) } catch (err) {
    const sample = recordForeground(resources, at, null)
    sample.error = err.message
    return sample
  }
}

function assertForegroundSafe(resources, at, knownForeground) {
  const sample = sampleForeground(resources, at, knownForeground)
  if (!sample?.ok) throw new Error(`foreground guard could not read the foreground at ${at}: ${sample?.error || 'unknown error'}`)
  if (sample.stolen) throw new Error(`foreground guard: the hidden editor owns the foreground at ${at} (pid ${resources.editor.pid}, hwnd ${sample.foregroundHwnd})`)
  return sample
}

async function startEditor({ resources, flags, routeRequested, evidenceDir, reportLog }) {
  const build = loadBuild()
  await assertPortFree(flags.cdpPort, '--cdp-port')
  const dirs = {
    webview2: WEBVIEW2_DIR, tmp: path.join(RUNTIME, 'tmp'), env: path.join(RUNTIME, 'env'),
    roaming: path.join(RUNTIME, 'roaming'), local: path.join(RUNTIME, 'local')
  }
  for (const dir of Object.values(dirs)) fs.mkdirSync(dir, { recursive: true })
  const browserArgs = editorBrowserArgs()
  const childEnv = {
    ...process.env,
    WEBVIEW2_USER_DATA_FOLDER: dirs.webview2,
    TEMP: dirs.tmp, TMP: dirs.tmp, APPDATA: dirs.roaming, LOCALAPPDATA: dirs.local
  }
  const desktopName = ('PhoenixQuiet-' + process.pid + '-' + Date.now().toString(36)).slice(0, 64)
  const launched = launchOnQuietDesktop({ binary: build.binary, desktopName, workingDir: path.dirname(build.binary), env: childEnv })
  const pid = Number(launched.pid)
  if (!Number.isInteger(pid) || pid <= 0) throw new Error('quiet-launch helper returned no valid editor pid')
  const editorLog = path.join(RUNTIME, 'logs', 'editor-' + path.basename(evidenceDir) + '.log')
  fs.mkdirSync(path.dirname(editorLog), { recursive: true })
  const proc = { kind: 'tauri-editor-isolated-build', pid, executable: build.binary, desktop: launched.desktopName || desktopName, launchInfo: launched, logFile: editorLog }
  resources.editor = proc
  resources.owned.push({ kind: proc.kind, pid, executable: build.binary, desktop: proc.desktop, purpose: 'isolated real-backend editor hidden on the current desktop' })
  appendEvidenceLog(reportLog, 'editor launched pid=' + pid + ' desktop=' + proc.desktop + ' binary=' + build.binary + ' sha256=' + build.sha256)
  fs.appendFileSync(editorLog, '[' + new Date().toISOString() + '] launched pid=' + pid + ' desktop=' + proc.desktop + ' foregroundBefore=' + JSON.stringify(launched.foregroundBefore) + ' foregroundAfter=' + JSON.stringify(launched.foregroundAfter) + '\n', 'utf8')
  // Cover the launch itself: the helper samples immediately before and after CreateProcessW.
  assertForegroundSafe(resources, 'beforeLaunch', launched.foregroundBefore)
  assertForegroundSafe(resources, 'immediatelyAfterLaunch', launched.foregroundAfter)
  resources.phase = 'editor CDP discovery'
  const page = await openPage(flags.cdpPort, (targets) => mainTauriTargets(targets)[0] || null, { timeoutMs: 35000 })
  resources.page = page
  assertForegroundSafe(resources, 'afterPageAttach')
  // Re-list after connecting so a second non-tray Tauri page cannot be silently ignored.
  const listed = await (await fetch('http://127.0.0.1:' + flags.cdpPort + '/json/list', { signal: AbortSignal.timeout(2000) })).json()
  const mains = mainTauriTargets(listed)
  if (mains.length > 1) throw new Error('multiple non-tray Tauri page targets detected (refusing ambiguous window evidence): ' + mains.map((t) => t.targetId + '=' + t.url).join(', '))
  // WebView2 exposes its target before the bootstrap document commits. Wait for the owned origin
  // and real Tauri bridge instead of mistaking the short-lived about:blank document for the app.
  await page.waitFor(`location.origin === 'http://tauri.localhost' && document.readyState !== 'loading' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`, { timeoutMs: 45000, description: 'real Tauri app document with invoke bridge' })
  assertForegroundSafe(resources, 'afterDocumentReady')
  const initialProbe = JSON.parse(await page.evaluate(`JSON.stringify({href: location.href, title: document.title, invokeType: typeof window.__TAURI_INTERNALS__?.invoke, mockInstalled: !!window.__PHX_QUIET_MOCK__, isolatedDesktopMarker: window.__PHX_QUIET_MOCK__ === undefined})`))
  if (initialProbe.invokeType !== 'function') throw new Error('editor target has no Tauri invoke bridge: ' + JSON.stringify(initialProbe))
  if (initialProbe.mockInstalled) throw new Error('editor-real target unexpectedly has the renderer mock installed')
  if (!/^https?:$/.test(new URL(initialProbe.href).protocol) || new URL(initialProbe.href).hostname !== 'tauri.localhost') throw new Error('editor target is not the owned Tauri origin: ' + initialProbe.href)
  const origin = new URL(initialProbe.href).origin
  const targetUrl = normalizeRoute(routeRequested, origin, '--route')
  resources.phase = 'editor route'
  if (targetUrl !== null) await page.navigate(targetUrl, { timeoutMs: 30000 })
  await page.waitFor(`location.origin === ${JSON.stringify(origin)}`, { timeoutMs: 8000, description: 'owned Tauri origin after navigation' })
  await page.waitFor(`document.readyState === 'complete' && typeof window.__TAURI_INTERNALS__?.invoke === 'function' && !window.__PHX_QUIET_MOCK__`, { timeoutMs: 12000, description: 'real Tauri page ready without mock' })
  const probe = JSON.parse(await page.evaluate(`JSON.stringify({href: location.href, title: document.title, invokeType: typeof window.__TAURI_INTERNALS__?.invoke, mockInstalled: !!window.__PHX_QUIET_MOCK__, visibility: document.visibilityState, hasFocus: document.hasFocus(), viewport: {width: innerWidth, height: innerHeight, dpr: devicePixelRatio}})`))
  const afterConnect = assertForegroundSafe(resources, 'afterConnect')
  resources.phase = 'scenario'
  appendEvidenceLog(reportLog, 'editor connected at ' + probe.href + '; probe=' + JSON.stringify(probe))
  const info = {
    mode: 'editor-real', backend: 'real-tauri-backend-isolated-build', binary: build.binary, binarySha256: build.sha256,
    binaryBuiltAt: build.builtAt, appDataDir: build.appDataDir, runtimeProbe: probe, initialProbe,
    launch: launched, editorLogFile: editorLog, webview2Args: browserArgs,
    browserArgsSource: 'compiled window.additionalBrowserArgs in the isolated acceptance build (wry explicitly sets WebView2 options from this value)',
    foregroundAtConnect: afterConnect
  }
  const display = {
    kind: 'hidden WebView2 acceptance window on current desktop', desktop: proc.desktop, visibleOnUserDesktop: false,
    note: 'Started SW_HIDE without activation or system input; tray, external login restore and updater are skipped only for PHX_QUIET_ACCEPT. Layout/focus limitations are recorded in environment.runtimeProbe.'
  }
  return { info, display }
}

async function cleanupResources(resources, { mode, reportLog }) {
  const records = []
  const page = resources.page
  if (page && !page.conn.closed) {
    try {
      if (mode === 'renderer-mock') {
        await page.send('Browser.close', {}, 2000)
      } else if (resources.editor && isPidAlive(resources.editor.pid)) {
        // Ask the real backend's own quit command; then bounded wait and owned-tree fallback below.
        await page.send('Runtime.evaluate', { expression: 'Promise.resolve(window.__TAURI_INTERNALS__?.invoke("app_quit")).catch(function(){})', awaitPromise: false, returnByValue: true }, 2000)
      }
    } catch (err) { appendEvidenceLog(reportLog, 'graceful close request: ' + err.message) }
  }
  if (resources.edge && isPidAlive(resources.edge.pid)) await waitPidGone(resources.edge.pid, 2500)
  if (resources.editor && isPidAlive(resources.editor.pid)) await waitPidGone(resources.editor.pid, 6000)
  if (page) { try { page.close() } catch { /* websocket may already be closed by Browser.close/app exit */ } resources.page = null }
  for (const key of ['edge', 'editor', 'vite']) {
    const proc = resources[key]
    if (!proc) continue
    try {
      const rec = await stopProcess(proc)
      records.push(rec)
      appendEvidenceLog(reportLog, 'cleanup ' + proc.kind + ' pid=' + proc.pid + ' -> ' + (rec.ok ? 'gone' : 'FAILED'))
    } catch (err) {
      records.push({ name: proc.kind, pid: proc.pid, ok: false, error: err.message })
      appendEvidenceLog(reportLog, 'cleanup ' + proc.kind + ' pid=' + proc.pid + ' -> exception ' + err.message)
    }
    resources[key] = null
  }
  return records
}

async function commandRun(flags) {
  if (!flags.spec) throw new Error('run requires --spec <spec.mjs>')
  const specPath = path.resolve(process.cwd(), flags.spec)
  if (!fs.existsSync(specPath)) throw new Error('spec not found: ' + specPath)
  const mod = await import(pathToFileURL(specPath).href + '?quiet=' + Date.now())
  if (!mod.default || typeof mod.default !== 'object') throw new Error('spec must default-export an object { name, backend?, route?, timeoutMs?, mock?, run(ctx) }')
  const spec = mod.default
  if (typeof spec.name !== 'string' || !spec.name.trim()) throw new Error('spec.name must be a non-empty string')
  if (typeof spec.run !== 'function') throw new Error('spec.run(ctx) must be a function')
  const specMode = spec.backend !== undefined ? normalizeMode(spec.backend) : null
  const flagMode = flags.mode !== undefined ? normalizeMode(flags.mode) : null
  if (specMode && flagMode && specMode !== flagMode) throw new Error('spec.backend ' + specMode + ' conflicts with --mode ' + flagMode)
  const mode = flagMode || specMode || 'editor-real'
  const hasOwnMock = Object.prototype.hasOwnProperty.call(spec, 'mock')
  if (mode === 'renderer-mock' && !hasOwnMock) throw new Error('renderer-mock requires spec.mock (an explicit IPC mock table); it never falls back to the real backend')
  if (mode === 'editor-real' && hasOwnMock) throw new Error('editor-real refuses a spec with `mock`: real-backend evidence must not inject renderer mocks')
  const hasFixture = flags.fixture !== undefined
  const hasSeedConfig = flags['seed-config'] !== undefined
  if (hasFixture && hasSeedConfig) throw new Error('use either --fixture or --seed-config (they are aliases), not both')
  let fixturePlan = null
  if (hasFixture || hasSeedConfig) {
    if (mode !== 'editor-real') throw new Error('--fixture/--seed-config only applies to editor-real; renderer-mock has no backend data to seed')
    if (!flags.freshData) throw new Error('--fixture/--seed-config requires --fresh-data so old appdata/runtime copies cannot leak into the seeded run')
    const manifestArg = hasFixture ? flags.fixture : flags['seed-config']
    fixturePlan = loadFixtureManifest(path.resolve(process.cwd(), manifestArg))
  }
  const cdpPort = intFlag(flags['cdp-port'], '--cdp-port', { min: 1024, max: 65535, fallback: 9477 })
  const vitePort = intFlag(flags['vite-port'], '--vite-port', { min: 1024, max: 65535, fallback: 1477 })
  flags.cdpPort = cdpPort
  flags.vitePort = vitePort
  if (mode === 'editor-real' && cdpPort !== QUIET_CDP_PORT) {
    throw new Error('editor-real CDP port is compiled into the isolated build window.additionalBrowserArgs (fixed ' + QUIET_CDP_PORT + '); use that port, or --mode renderer-mock for a configurable --cdp-port')
  }
  if (mode === 'renderer-mock' && vitePort === cdpPort) throw new Error('--vite-port and --cdp-port must differ')
  const specTimeout = intFlag(spec.timeoutMs, 'spec.timeoutMs', { min: 1000, max: 3600000, fallback: 120000 })
  const timeoutMs = intFlag(flags.timeout, '--timeout', { min: 1000, max: 3600000, fallback: specTimeout })
  const routeRequested = flags.route !== undefined ? flags.route : (spec.route !== undefined ? spec.route : null)
  if (typeof routeRequested === 'string' && (/^[A-Za-z][A-Za-z0-9+.-]*:/.test(routeRequested) || routeRequested.startsWith('//'))) {
    throw new Error('route must be an app-internal origin-relative path, not an external URL: ' + routeRequested)
  }
  const mock = mode === 'renderer-mock' ? validateMock(spec) : null
  const startedAt = new Date()
  const startedMs = startedAt.getTime()
  const runId = mode + '-' + stampForPath() + '-' + process.pid
  const evidenceDir = flags.out ? path.resolve(process.cwd(), flags.out) : path.join(EVIDENCE_ROOT, runId)
  const reportFile = path.join(evidenceDir, 'result.json')
  if (fs.existsSync(reportFile)) throw new Error('evidence directory already has result.json; choose a fresh --out: ' + evidenceDir)
  const release = acquireLock('run:' + mode, { runId, mode, cdpPort, vitePort: mode === 'renderer-mock' ? vitePort : null })
  const resources = { owned: [], vite: null, edge: null, editor: null, page: null, foregroundSamples: [], phase: 'setup', cleanup: [] }
  const extra = {}
  let ctx = null
  let scenarioActive = false
  let started = null
  let scenarioResult = null
  let scenarioError = null
  let infrastructureError = null
  let mockCalls = null
  let pageLogs = { console: [], exceptions: [], logEntries: [] }
  let cleanupRecords = []
  let ownershipWriteError = null
  let report = null
  let exitCode = 1
  const reportLog = path.join(evidenceDir, 'run.log')
  try {
    fs.mkdirSync(evidenceDir, { recursive: true })
    fs.writeFileSync(reportLog, '', 'utf8')
    appendEvidenceLog(reportLog, 'run start id=' + runId + ' runnerPid=' + process.pid + ' mode=' + mode + ' spec=' + specPath)
    try {
      if (flags.freshData) {
        const removed = resetDedicatedDirs()
        extra.freshDataRemoved = removed
        appendEvidenceLog(reportLog, 'fresh-data removed: ' + JSON.stringify(removed))
      }
      if (fixturePlan) {
        resources.phase = 'fixture materialization'
        const staged = await materializeFixture(fixturePlan, { evidenceDir })
        extra.fixture = staged.summary
        fs.writeFileSync(path.join(evidenceDir, 'fixture-files.jsonl'), staged.filesJsonl, 'utf8')
        appendEvidenceLog(reportLog, 'fixture staged: ' + JSON.stringify(staged.summary))
      }
      const ownershipFile = path.join(evidenceDir, 'ownership.json')
      writeJson(ownershipFile, {
        schema: 'phx.quiet-ownership.v1', runId, mode, runnerPid: process.pid, updatedAt: new Date().toISOString(),
        note: 'Only PIDs spawned by this runner are listed. IDs are never reused from an earlier run.',
        owned: resources.owned, cleanup: null
      })
      if (mode === 'renderer-mock') {
        started = await startRenderer({ resources, flags, routeRequested, mock, evidenceDir, reportLog, extra })
      } else {
        started = await startEditor({ resources, flags, routeRequested, evidenceDir, reportLog })
      }
      ctx = makeContext({ mode, spec, evidenceDir, page: resources.page, isActive: () => scenarioActive })
      resources.phase = 'scenario'
      appendEvidenceLog(reportLog, 'scenario start: ' + spec.name + ' timeoutMs=' + timeoutMs)
      scenarioActive = true
      try {
        scenarioResult = await withTimeout(Promise.resolve().then(() => spec.run(ctx)), timeoutMs, 'scenario ' + spec.name)
        appendEvidenceLog(reportLog, 'scenario resolved')
      } catch (err) {
        scenarioError = err
        appendEvidenceLog(reportLog, 'scenario failed: ' + (err.stack || err))
      } finally {
        // Also fences off a timed-out spec's still-pending promise from touching the page during cleanup.
        scenarioActive = false
      }
    } catch (err) {
      infrastructureError = err
      appendEvidenceLog(reportLog, 'setup/infrastructure error: ' + (err.stack || err))
    }

    // Collect observations while our page is still open, before any graceful shutdown.
    const livePage = resources.page
    if (livePage) {
      pageLogs = { console: [...livePage.console], exceptions: [...livePage.exceptions], logEntries: [...livePage.logEntries] }
      if (mode === 'renderer-mock' && !livePage.conn.closed) {
        try { mockCalls = await readMockLog(livePage) } catch (err) { extra.mockLogError = err.message }
        try {
          if (extra.viteLogFile && extra.rendererLogTails) fs.writeFileSync(extra.viteLogFile, extra.rendererLogTails.vite() + '\n', 'utf8')
          extra.edgeLogTail = extra.rendererLogTails ? extra.rendererLogTails.edge() : null
        } catch (err) { extra.logTailError = err.message }
      }
    }
    if (resources.editor && isPidAlive(resources.editor.pid)) sampleForeground(resources, 'afterRun')
    resources.phase = 'cleanup'
    try { cleanupRecords = await cleanupResources(resources, { mode, reportLog }) } catch (err) {
      cleanupRecords = [{ name: 'coordinated cleanup', ok: false, error: err.message }]
      appendEvidenceLog(reportLog, 'cleanup exception: ' + (err.stack || err))
    }

    const errors = []
    if (scenarioError) errors.push({ stage: 'scenario', ...serializeError(scenarioError) })
    if (infrastructureError) errors.push({ stage: 'setup-or-infrastructure', ...serializeError(infrastructureError) })
    if (resources.foregroundSamples.some((s) => s.stolen === true)) {
      errors.push({ stage: 'foreground-guard', name: 'ForegroundGuard', message: 'isolated editor process owned the foreground window; acceptance fails even if the scenario assertions passed' })
    }
    if (mode === 'editor-real' && resources.foregroundSamples.some((s) => s.ok !== true)) {
      errors.push({ stage: 'foreground-guard', name: 'ForegroundGuardUnavailable', message: 'at least one foreground observation failed; refusing to treat an unreadable guard as proof that focus was not stolen' })
    }
    for (const rec of cleanupRecords) if (!rec.ok) errors.push({ stage: 'cleanup', name: 'CleanupError', message: (rec.name || 'process') + ' pid=' + (rec.pid ?? '?') + ': ' + (rec.error || 'not gone after cleanup') })
    extra.editorLogFile = resources.owned.find((x) => x.kind === 'tauri-editor-isolated-build') ? path.join(RUNTIME, 'logs', 'editor-' + path.basename(evidenceDir) + '.log') : undefined
    const endedAt = new Date()
    const ok = errors.length === 0 && !scenarioError && !infrastructureError
    report = {
      schema: 'phx.quiet-accept.report.v1', runId, name: spec.name, mode,
      backend: mode === 'editor-real' ? 'real-tauri-backend-isolated-build' : 'renderer-only-ipc-mocked',
      ok, startedAt: startedAt.toISOString(), endedAt: endedAt.toISOString(), durationMs: endedAt.getTime() - startedMs,
      timeoutMs, route: routeRequested, evidenceDir, runnerPid: process.pid,
      boundaries: mode === 'editor-real'
        ? ['Real Tauri page and real Rust backend in an acceptance-only debug build; not evidence about the normal dev build or a release installer.', 'Does not start or modify the game; mutating commands must target the dedicated isolated profile copy prepared by the runner/spec.']
        : ['Renderer-only evidence: headless Edge loading Vite frontend with explicit JS IPC mocks.', 'NOT evidence of real Rust backend data/IPC, Tauri window behavior, or game integration.'],
      input: 'CDP Page/Runtime/Input.dispatch* scoped to owned renderer; no OS keyboard/mouse APIs',
      environment: started?.info || null, display: started?.display || null,
      result: scenarioError || infrastructureError ? null : safeClone(scenarioResult),
      error: errors[0] || null, errors,
      artifacts: ctx?.artifacts || [],
      runtimeProbe: started?.info?.runtimeProbe || null,
      ownership: { file: 'ownership.json', note: 'Owned PIDs recorded when spawned; cleanup outcomes below.', cleanup: { ok: cleanupRecords.every((r) => r.ok), processes: cleanupRecords } },
      foregroundSamples: resources.foregroundSamples,
      foregroundGuard: {
        method: 'read-only GetForegroundWindow samples before/after launch, after CDP attach/document ready/connect, and after scenario; inspect via hidden PowerShell process, never sends focus/input',
        failClosedOnReadError: true, stolen: resources.foregroundSamples.some((s) => s.stolen === true), checkedSamples: resources.foregroundSamples.length
      },
      console: pageLogs.console, exceptions: pageLogs.exceptions, logEntries: pageLogs.logEntries,
      ...extra,
      ...(mode === 'renderer-mock' ? { mockCalls: mockCalls || [] } : {}),
      logFile: 'run.log'
    }
    try {
      writeJson(path.join(evidenceDir, 'ownership.json'), {
        schema: 'phx.quiet-ownership.v1', runId, mode, runnerPid: process.pid, updatedAt: new Date().toISOString(),
        owned: resources.owned, cleanup: cleanupRecords
      })
    } catch (err) { ownershipWriteError = err }
    if (ownershipWriteError) {
      const errRecord = { stage: 'evidence-write', ...serializeError(ownershipWriteError) }
      report.errors.push(errRecord); if (!report.error) report.error = errRecord; report.ok = false
    }
    writeJson(reportFile, report)
    exitCode = report.ok ? 0 : 1
  } catch (err) {
    // Unexpected runner error (for example disk failure). Cleanup still runs in finally.
    infrastructureError = err
    const fallback = {
      schema: 'phx.quiet-accept.report.v1', runId, name: spec.name, mode, ok: false, startedAt: startedAt.toISOString(),
      durationMs: Date.now() - startedMs, evidenceDir, error: { stage: 'runner', ...serializeError(err) },
      note: 'See run.log; final ownership and cleanup records are written by the finally path when possible.'
    }
    try { writeJson(reportFile, fallback) } catch { /* original failure is reported on stderr below */ }
    report = fallback
    exitCode = 1
  } finally {
    let lateCleanup = []
    try {
      if (resources.page || resources.edge || resources.editor || resources.vite) lateCleanup = await cleanupResources(resources, { mode, reportLog })
    } catch (err) { lateCleanup = [{ name: 'finally cleanup', ok: false, error: err.message }] }
    try {
      writeJson(path.join(evidenceDir, 'ownership.json'), {
        schema: 'phx.quiet-ownership.v1', runId, mode, runnerPid: process.pid, updatedAt: new Date().toISOString(),
        owned: resources.owned, cleanup: [...cleanupRecords, ...lateCleanup]
      })
    } catch { /* directory or permission failure already reported */ }
    appendEvidenceLog(reportLog, 'run end exitCode=' + exitCode)
    release()
  }

  if (report) {
    console.log('[quiet] ' + (report.ok ? 'PASS' : 'FAIL') + ' ' + spec.name + ' [' + mode + '] -> ' + reportFile)
    for (const e of report.errors || []) console.error('[quiet] ' + (e.stage || 'error') + ': ' + (e.message || JSON.stringify(e)))
  }
  return { ok: exitCode === 0, exitCode, reportFile, report }
}

async function main() {
  const command = process.argv[2]
  if (!command || command === '--help' || command === '-h') { process.stdout.write(HELP); return }
  let cmdFlags
  try { cmdFlags = parseFlags(process.argv.slice(3)) } catch (err) {
    console.error('[quiet] ' + err.message + '\n\n' + HELP)
    process.exitCode = 2
    return
  }
  if (cmdFlags.help) { process.stdout.write(HELP); return }
  if (command === 'build') {
    try { await commandBuild(cmdFlags); process.exitCode = 0 } catch (err) {
      console.error('[quiet] BUILD FAILED: ' + (err.stack || err))
      process.exitCode = 1
    }
  } else if (command === 'run') {
    try {
      const result = await commandRun(cmdFlags)
      process.exitCode = result.exitCode
    } catch (err) {
      console.error('[quiet] RUN FAILED BEFORE EXECUTION: ' + (err.stack || err))
      process.exitCode = 2
    }
  } else {
    console.error('[quiet] unknown command ' + JSON.stringify(command) + '\n\n' + HELP)
    process.exitCode = 2
  }
}

await main()
