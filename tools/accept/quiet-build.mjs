// Build/warm-up an acceptance-only debug binary with isolated app directories.
// Product source/config/tests are never modified; all generated files live under target/quiet-accept.
import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

export const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
export const RUNTIME = path.join(REPO_ROOT, 'src-tauri', 'target', 'quiet-accept')
export const APP_DATA_DIR = path.join(RUNTIME, 'appdata')
export const GENERATED_CONFIG = path.join(RUNTIME, 'tauri.quiet.generated.json')
export const BUILD_MANIFEST = path.join(RUNTIME, 'build.json')
export const CARGO_TARGET_DIR = path.join(RUNTIME, 'cargo-target')
export const TEMPLATE_CONFIG = path.join(REPO_ROOT, 'tools', 'accept', 'tauri.quiet.config.json')
export const EVIDENCE_ROOT = path.join(RUNTIME, 'evidence')
export const WEBVIEW2_DIR = path.join(RUNTIME, 'webview2')
export const QUIET_CDP_PORT = 9477

// wry 0.57 calls ICoreWebView2EnvironmentOptions::SetAdditionalBrowserArguments with its own
// defaults and does not merge WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS. The acceptance overlay
// must therefore set window.additionalBrowserArgs at compile time.
export function editorBrowserArgs(port = QUIET_CDP_PORT) {
  return [
    '--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection',
    '--remote-debugging-port=' + port,
    '--remote-debugging-address=127.0.0.1',
    '--remote-allow-origins=http://127.0.0.1:' + port,
    '--disable-background-timer-throttling',
    '--disable-renderer-backgrounding',
    '--disable-backgrounding-occluded-windows'
  ].join(' ')
}

export function ensureRuntime() {
  fs.mkdirSync(RUNTIME, { recursive: true })
  return RUNTIME
}

export function assertInsideRuntime(p, label = p) {
  const rel = path.relative(RUNTIME, path.resolve(p))
  if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
    throw new Error(`refusing to touch ${label}: outside dedicated runtime ${RUNTIME}`)
  }
  return path.resolve(p)
}

export function sha256File(file) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex')
}

export function generateConfig() {
  ensureRuntime()
  const template = JSON.parse(fs.readFileSync(TEMPLATE_CONFIG, 'utf8'))
  if (!Array.isArray(template.app?.windows) || template.app.windows.length !== 1) {
    throw new Error('quiet template must declare exactly one app.windows entry')
  }
  const windows = template.app.windows.map((win, index) => index === 0
    ? { ...win, additionalBrowserArgs: editorBrowserArgs() }
    : win)
  const config = { ...template, app: { ...(template.app || {}), appDirectoriesOverride: APP_DATA_DIR, windows } }
  fs.writeFileSync(GENERATED_CONFIG, JSON.stringify(config, null, 2) + '\n', 'utf8')
  return config
}

export function loadBuild() {
  if (!fs.existsSync(BUILD_MANIFEST)) {
    throw new Error(`no quiet acceptance build manifest at ${BUILD_MANIFEST}; run: node tools/accept/quiet-accept.mjs build`)
  }
  const manifest = JSON.parse(fs.readFileSync(BUILD_MANIFEST, 'utf8'))
  if (!manifest.binary || !fs.existsSync(manifest.binary)) {
    throw new Error(`quiet acceptance binary missing (${manifest.binary || 'no path in manifest'}); run build again`)
  }
  if (sha256File(manifest.binary) !== manifest.sha256) {
    throw new Error('quiet acceptance binary hash no longer matches build manifest; run build again')
  }
  if (!fs.existsSync(GENERATED_CONFIG)) throw new Error('generated quiet config missing; run build again')
  const generated = JSON.parse(fs.readFileSync(GENERATED_CONFIG, 'utf8'))
  if (generated.app?.appDirectoriesOverride !== APP_DATA_DIR) {
    throw new Error('generated config does not point at dedicated runtime appdata; run build again')
  }
  if (manifest.configSha256 && sha256File(GENERATED_CONFIG) !== manifest.configSha256) {
    throw new Error('generated quiet config changed after the build; run build again')
  }
  if (generated.app?.windows?.[0]?.additionalBrowserArgs !== editorBrowserArgs()) {
    throw new Error('generated config lacks the acceptance WebView2 CDP arguments; run build again')
  }
  return manifest
}

export function buildQuietEditor() {
  ensureRuntime()
  generateConfig()
  const cli = path.join(REPO_ROOT, 'node_modules', '@tauri-apps', 'cli', 'tauri.js')
  if (!fs.existsSync(cli)) throw new Error(`Tauri CLI not found at ${cli}; run npm install first`)
  console.log('[quiet-build] building acceptance-only debug editor (-no-bundle); no GUI is launched')
  console.log(`[quiet-build] isolated app directories: ${APP_DATA_DIR}`)
  console.log(`[quiet-build] isolated cargo target: ${CARGO_TARGET_DIR}`)
  const result = spawnSync(process.execPath, [cli, 'build', '--debug', '--no-bundle', '--config', GENERATED_CONFIG], {
    cwd: REPO_ROOT,
    env: { ...process.env, CARGO_TARGET_DIR },
    stdio: 'inherit',
    windowsHide: true
  })
  if (result.error) throw result.error
  if (result.status !== 0) throw new Error(`tauri build failed with exit code ${result.status}`)
  const binary = path.join(CARGO_TARGET_DIR, 'debug', 'phoenix-drx.exe')
  if (!fs.existsSync(binary)) {
    throw new Error(`tauri build exited 0 but expected binary was not produced: ${binary}`)
  }
  const stat = fs.statSync(binary)
  const manifest = {
    schema: 'phx.quiet-build.v1',
    builtAt: new Date().toISOString(),
    binary,
    bytes: stat.size,
    sha256: sha256File(binary),
    config: GENERATED_CONFIG,
    configSha256: sha256File(GENERATED_CONFIG),
    runtime: RUNTIME,
    appDataDir: APP_DATA_DIR,
    cargoTargetDir: CARGO_TARGET_DIR,
    webview2Dir: WEBVIEW2_DIR,
    cdpPort: QUIET_CDP_PORT,
    note: 'Acceptance-only Tauri debug build; appDirectoriesOverride and window.additionalBrowserArgs are compiled into this binary. WebView2 data directory is left unset so Tauri uses the overridden app local data directory; WEBVIEW2_USER_DATA_FOLDER is set to webview2Dir as an additional loader-level isolation hint.'
  }
  fs.writeFileSync(BUILD_MANIFEST, JSON.stringify(manifest, null, 2) + '\n', 'utf8')
  console.log(`[quiet-build] ready: ${binary}`)
  console.log(`[quiet-build] sha256: ${manifest.sha256}`)
  return manifest
}

// Exposed for static self-checks only; never launches anything.
export function internalBuildConfigForCheck() {
  return generateConfig()
}
