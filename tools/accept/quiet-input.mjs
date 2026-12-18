// Renderer-scoped input helpers. Every function uses CDP Input.* only:
// no PowerShell SendKeys, no Win32 SendInput, no CUA, no OS cursor/keyboard.
import { sleep } from './quiet-cdp.mjs'

export const MODIFIER_BITS = Object.freeze({ alt: 1, ctrl: 2, meta: 4, shift: 8 })
const BUTTON_BITS = Object.freeze({ left: 1, right: 2, middle: 4 })

function assertFinitePoint(p, label = 'point') {
  if (!p || !Number.isFinite(p.x) || !Number.isFinite(p.y)) {
    throw new Error(`${label} needs finite x/y, got ${JSON.stringify(p)}`)
  }
}

export function modifiersFrom(list = []) {
  let bits = 0
  for (const m of list) {
    if (MODIFIER_BITS[m] === undefined) throw new Error(`unknown modifier: ${m}`)
    bits |= MODIFIER_BITS[m]
  }
  return bits
}

/** Measure a real DOM element and scroll it into the renderer viewport. */
export async function centerOf(page, selector, { nth = 0, scroll = true, tag = selector } = {}) {
  const expression = `(() => {
    const nodes = [...document.querySelectorAll(${JSON.stringify(selector)})]
    const el = nodes[${Number(nth)}]
    if (!el) return JSON.stringify({ error: 'no element', tag: ${JSON.stringify(tag)}, count: nodes.length })
    if (${scroll ? 'true' : 'false'}) el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' })
    const r = el.getBoundingClientRect()
    if (!el.isConnected) return JSON.stringify({ error: 'detached', tag: ${JSON.stringify(tag)} })
    if (r.width <= 0 || r.height <= 0) return JSON.stringify({ error: 'zero-size', tag: ${JSON.stringify(tag)}, rect: { x: r.x, y: r.y, width: r.width, height: r.height } })
    return JSON.stringify({
      x: r.x + r.width / 2, y: r.y + r.height / 2, width: r.width, height: r.height,
      left: r.x, top: r.y, right: r.right, bottom: r.bottom, count: nodes.length, tag: ${JSON.stringify(tag)}
    })
  })()`
  let m
  try { m = JSON.parse(await page.evaluate(expression)) } catch (err) {
    throw new Error(`centerOf(${tag}) failed: ${err.message}`)
  }
  if (m.error) throw new Error(`centerOf(${tag}) ${m.error}: ${JSON.stringify(m)}`)
  const vp = await page.viewport()
  if (m.x < 0 || m.y < 0 || m.x > vp.innerWidth || m.y > vp.innerHeight) {
    throw new Error(`centerOf(${tag}) is outside renderer viewport: point=(${m.x},${m.y}) viewport=${vp.innerWidth}x${vp.innerHeight}`)
  }
  return m
}

export async function mouseMove(page, x, y, { modifiers = 0 } = {}) {
  assertFinitePoint({ x, y })
  await page.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none', buttons: 0, modifiers, pointerType: 'mouse' })
}

export async function clickAt(page, x, y, { button = 'left', clickCount = 1, modifiers = 0, holdMs = 40, settleMs = 80 } = {}) {
  assertFinitePoint({ x, y })
  const buttons = BUTTON_BITS[button]
  if (!buttons) throw new Error(`unsupported button: ${button}`)
  await mouseMove(page, x, y, { modifiers })
  await page.send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button, buttons, clickCount, modifiers, pointerType: 'mouse' })
  if (holdMs > 0) await sleep(holdMs)
  await page.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button, buttons: 0, clickCount, modifiers, pointerType: 'mouse' })
  if (settleMs > 0) await sleep(settleMs)
}

export async function click(page, selector, opts = {}) {
  const pt = await centerOf(page, selector, opts)
  await clickAt(page, pt.x, pt.y, opts)
  return pt
}

export async function doubleClick(page, selector, opts = {}) {
  const pt = await centerOf(page, selector, opts)
  await clickAt(page, pt.x, pt.y, { ...opts, clickCount: 1, settleMs: 30 })
  await clickAt(page, pt.x, pt.y, { ...opts, clickCount: 2, settleMs: opts.settleMs ?? 80 })
  return pt
}

export async function mouseButton(page, type, x, y, button, buttons, modifiers = 0) {
  assertFinitePoint({ x, y })
  await page.send('Input.dispatchMouseEvent', {
    type, x, y, button, buttons, clickCount: 1, modifiers, pointerType: 'mouse'
  })
}

/** Real pointer drag: move → press → N moves with button held → optional hook → release. */
export async function dragPoints(page, from, to, {
  button = 'left', steps = 18, durationMs = 260, modifiers = 0, beforeRelease = null, settleMs = 220
} = {}) {
  assertFinitePoint(from, 'drag.from')
  assertFinitePoint(to, 'drag.to')
  if (!Number.isInteger(steps) || steps < 1) throw new Error('drag.steps must be a positive integer')
  const buttons = BUTTON_BITS[button]
  if (!buttons) throw new Error(`unsupported button: ${button}`)
  await mouseMove(page, from.x, from.y, { modifiers })
  let pressed = false
  let released = false
  try {
    await mouseButton(page, 'mousePressed', from.x, from.y, button, buttons, modifiers)
    pressed = true
    await sleep(55)
    for (let i = 1; i <= steps; i += 1) {
      const t = i / steps
      const x = from.x + (to.x - from.x) * t
      const y = from.y + (to.y - from.y) * t
      await page.send('Input.dispatchMouseEvent', {
        type: 'mouseMoved', x, y, button, buttons, modifiers, pointerType: 'mouse'
      })
      if (durationMs > 0) await sleep(durationMs / steps)
    }
    await sleep(45)
    if (beforeRelease) await beforeRelease({ from, to })
    await mouseButton(page, 'mouseReleased', to.x, to.y, button, 0, modifiers)
    released = true
    if (settleMs > 0) await sleep(settleMs)
  } finally {
    // A failed hook or interrupted move must not leave the renderer believing the button is held.
    if (pressed && !released) {
      try { await mouseButton(page, 'mouseReleased', to.x, to.y, button, 0, modifiers) } catch { /* page may already be closing */ }
    }
  }
}

export async function drag(page, fromSelector, toSelector, opts = {}) {
  const from = await centerOf(page, fromSelector, { ...opts, tag: `drag.from(${fromSelector})` })
  const to = opts.toPoint || await centerOf(page, toSelector, { ...opts, tag: `drag.to(${toSelector})` })
  await dragPoints(page, from, to, opts)
  return { from, to }
}

export async function wheelAt(page, x, y, deltaY, { deltaX = 0, modifiers = 0 } = {}) {
  await page.send('Input.dispatchMouseEvent', {
    type: 'mouseWheel', x, y, deltaX, deltaY, button: 'none', buttons: 0, modifiers, pointerType: 'mouse'
  })
}

/** Real renderer text insertion (supports IME/CJK without synthetic DOM events). */
export async function typeText(page, text) {
  await page.send('Input.insertText', { text: String(text) })
}

export async function typeInto(page, selector, text, opts = {}) {
  const pt = await centerOf(page, selector, opts)
  await clickAt(page, pt.x, pt.y, opts)
  if (opts.clear) await pressKey(page, 'a', { modifiers: ['ctrl'] })
  await typeText(page, text)
  if (opts.enter) await pressKey(page, 'enter')
  return pt
}

const KEYS = {
  enter: { key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r' },
  tab: { key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 },
  escape: { key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 },
  esc: { key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 },
  backspace: { key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 },
  delete: { key: 'Delete', code: 'Delete', windowsVirtualKeyCode: 46 },
  arrowleft: { key: 'ArrowLeft', code: 'ArrowLeft', windowsVirtualKeyCode: 37 },
  arrowup: { key: 'ArrowUp', code: 'ArrowUp', windowsVirtualKeyCode: 38 },
  arrowright: { key: 'ArrowRight', code: 'ArrowRight', windowsVirtualKeyCode: 39 },
  arrowdown: { key: 'ArrowDown', code: 'ArrowDown', windowsVirtualKeyCode: 40 },
  home: { key: 'Home', code: 'Home', windowsVirtualKeyCode: 36 },
  end: { key: 'End', code: 'End', windowsVirtualKeyCode: 35 },
  pageup: { key: 'PageUp', code: 'PageUp', windowsVirtualKeyCode: 33 },
  pagedown: { key: 'PageDown', code: 'PageDown', windowsVirtualKeyCode: 34 }
}

/** Dispatch a renderer keyboard event. modifiers: array of alt/ctrl/meta/shift. */
export async function pressKey(page, rawKey, { modifiers = [] } = {}) {
  const k = rawKey.length === 1 ? rawKey.toLowerCase() : rawKey.toLowerCase()
  let def = KEYS[k]
  if (!def && rawKey.length === 1) {
    const upper = /[a-z]/i.test(rawKey) ? rawKey.toUpperCase() : rawKey
    const isLetter = /[a-z]/i.test(rawKey)
    const isDigit = /[0-9]/.test(rawKey)
    def = {
      key: modifiers.includes('shift') ? upper : rawKey,
      code: isLetter ? `Key${upper}` : isDigit ? `Digit${rawKey}` : '',
      windowsVirtualKeyCode: upper.charCodeAt(0),
      text: modifiers.some((m) => ['ctrl', 'alt', 'meta'].includes(m)) ? undefined : rawKey
    }
  }
  if (!def) throw new Error(`pressKey: unsupported key ${JSON.stringify(rawKey)}`)
  const modBits = modifiersFrom(modifiers)
  const withMod = (extra) => (def.text && !modifiers.some((m) => ['ctrl', 'alt', 'meta'].includes(m)) ? { ...extra, text: def.text } : extra)
  const base = { key: def.key, code: def.code, windowsVirtualKeyCode: def.windowsVirtualKeyCode, nativeVirtualKeyCode: def.windowsVirtualKeyCode, modifiers: modBits }
  await page.send('Input.dispatchKeyEvent', withMod({ type: def.text ? 'keyDown' : 'rawKeyDown', ...base }))
  await sleep(15)
  await page.send('Input.dispatchKeyEvent', { type: 'keyUp', ...base })
  await sleep(25)
}

/** HTML5 drag-and-drop variant only if the component explicitly uses draggable/DragEvents. */
export async function html5DragPoints(page, from, to, { steps = 8, modifiers = 0, settleMs = 200 } = {}) {
  assertFinitePoint(from, 'html5Drag.from')
  assertFinitePoint(to, 'html5Drag.to')
  const data = { items: [], files: [], dragOperationsMask: 1 }
  await mouseMove(page, from.x, from.y, { modifiers })
  await page.send('Input.dispatchDragEvent', { type: 'dragEnter', x: from.x, y: from.y, data, modifiers })
  for (let i = 1; i <= steps; i += 1) {
    const t = i / steps
    await page.send('Input.dispatchDragEvent', {
      type: 'dragOver', x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t, data, modifiers
    })
    await sleep(20)
  }
  await page.send('Input.dispatchDragEvent', { type: 'drop', x: to.x, y: to.y, data, modifiers })
  if (settleMs > 0) await sleep(settleMs)
}

export { sleep }
