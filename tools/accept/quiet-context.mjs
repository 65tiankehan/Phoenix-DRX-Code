// Per-scenario public context. Wraps only renderer-scoped CDP operations and evidence files.
import fs from 'node:fs'
import path from 'node:path'
import { sleep } from './quiet-cdp.mjs'
import * as input from './quiet-input.mjs'

function artifactPath(evidenceDir, name, ext) {
  if (typeof name !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$/.test(name)) {
    throw new Error(`artifact name must match ^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$ (got ${JSON.stringify(name)})`)
  }
  return path.join(evidenceDir, `${name}${ext}`)
}

export function makeContext({ mode, spec, evidenceDir, page, isActive = () => true }) {
  const artifacts = []
  // A timed-out spec promise cannot be cancelled in JS. This gate stops it from issuing late
  // CDP input/screenshot calls while the runner is already collecting evidence or closing the page.
  const assertActive = () => {
    if (!isActive()) throw new Error('quiet scenario is no longer active (returned, timed out, or cleaning up)')
  }
  const guarded = (fn) => async (...args) => {
    assertActive()
    return fn(...args)
  }
  const ctx = {
    mode,
    backend: mode === 'editor-real' ? 'real-tauri-backend-isolated-build' : 'renderer-only-ipc-mocked',
    specName: spec.name,
    evidenceDir,
    page,
    cdp: page,
    artifacts,
    sleep,
    evaluate: guarded((expression, opts) => page.evaluate(expression, opts)),
    waitFor: guarded((expression, opts) => page.waitFor(expression, opts)),
    navigate: guarded(async (route) => {
      if (typeof route !== 'string' || !route || /^[A-Za-z][A-Za-z0-9+.-]*:/.test(route) || route.startsWith('//')) {
        throw new Error('ctx.navigate(route) needs an origin-relative application route')
      }
      const origin = new URL(await page.href()).origin
      const dest = new URL(route, origin + '/')
      if (dest.origin !== origin) throw new Error('ctx.navigate(route) escapes the owned origin: ' + route)
      await page.navigate(dest.href)
    }),
    href: guarded(() => page.href()),
    viewport: guarded(() => page.viewport()),
    check(condition, message) {
      if (!condition) throw new Error(`check failed: ${message || 'condition is falsy'}`)
    },
    center: guarded((selector, opts) => input.centerOf(page, selector, opts)),
    click: guarded((selector, opts) => input.click(page, selector, opts)),
    doubleClick: guarded((selector, opts) => input.doubleClick(page, selector, opts)),
    clickAt: guarded((x, y, opts) => input.clickAt(page, x, y, opts)),
    mouseMove: guarded((x, y, opts) => input.mouseMove(page, x, y, opts)),
    dragPoints: guarded((from, to, opts) => input.dragPoints(page, from, to, opts)),
    dragSelectors: guarded((from, to, opts) => input.drag(page, from, to, opts)),
    html5DragPoints: guarded((from, to, opts) => input.html5DragPoints(page, from, to, opts)),
    wheelAt: guarded((x, y, deltaY, opts) => input.wheelAt(page, x, y, deltaY, opts)),
    typeText: guarded((text) => input.typeText(page, text)),
    typeInto: guarded((selector, text, opts) => input.typeInto(page, selector, text, opts)),
    pressKey: guarded((key, opts) => input.pressKey(page, key, opts)),
    modifiersFrom: (list) => input.modifiersFrom(list),
    screenshot: guarded(async (name, opts = {}) => {
      assertActive()
      const file = artifactPath(evidenceDir, name, '.png')
      const shot = await page.screenshot(file, opts)
      assertActive()
      const record = { kind: 'screenshot', name, relative: path.basename(file), ...shot }
      artifacts.push(record)
      return record
    }),
    snapshot: guarded(async (name, value) => {
      assertActive()
      const file = artifactPath(evidenceDir, name, '.json')
      fs.writeFileSync(file, JSON.stringify(value ?? null, null, 2) + '\n', 'utf8')
      const record = { kind: 'json', name, relative: path.basename(file), file, bytes: fs.statSync(file).size }
      artifacts.push(record)
      return record
    })
  }
  return ctx
}

export async function withTimeout(promise, timeoutMs, label = 'scenario') {
  let timer
  try {
    return await Promise.race([
      Promise.resolve(promise),
      new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`${label} timed out after ${timeoutMs}ms`)), timeoutMs) })
    ])
  } finally { clearTimeout(timer) }
}

export function safeClone(value) {
  if (value === undefined) return null
  try { return JSON.parse(JSON.stringify(value)) } catch {
    return { unserializableResult: String(value) }
  }
}
