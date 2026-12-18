// Low-level CDP transport for quiet-accept.mjs. Never touches OS input or windows.
import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

export async function fetchJson(url, { timeoutMs = 1000 } = {}) {
  const ctrl = new AbortController()
  const timer = setTimeout(() => ctrl.abort(), timeoutMs)
  try {
    const res = await fetch(url, { signal: ctrl.signal, cache: 'no-store' })
    if (!res.ok) throw new Error(`HTTP ${res.status} from ${url}`)
    return await res.json()
  } finally {
    clearTimeout(timer)
  }
}

export function assertLoopbackWs(url, port) {
  const u = new URL(url)
  if (u.protocol !== 'ws:') throw new Error(`CDP websocket must be ws:// (got ${u.protocol})`)
  if (!['127.0.0.1', 'localhost', '[::1]'].includes(u.hostname)) {
    throw new Error(`CDP websocket must stay on loopback (got ${u.hostname})`)
  }
  if (Number(u.port) !== Number(port)) {
    throw new Error(`CDP websocket port ${u.port} does not match owned port ${port}`)
  }
  return u.href
}

/** Poll until the owned loopback port exposes a matching page target. */
export async function waitForPageTarget(port, pick, { timeoutMs = 35000, intervalMs = 250 } = {}) {
  const deadline = Date.now() + timeoutMs
  let lastErr = 'no response yet'
  while (Date.now() < deadline) {
    try {
      const [version, targets] = await Promise.all([
        fetchJson(`http://127.0.0.1:${port}/json/version`),
        fetchJson(`http://127.0.0.1:${port}/json/list`)
      ])
      const target = pick(Array.isArray(targets) ? targets : [], version)
      if (target) return { version, target }
      lastErr = `no matching page target (${(targets || []).map((t) => `${t.type}:${t.url}`).join(', ')})`
    } catch (err) {
      lastErr = err?.message || String(err)
    }
    await sleep(intervalMs)
  }
  throw new Error(`CDP target on 127.0.0.1:${port} not ready in ${timeoutMs}ms: ${lastErr}`)
}

export class CdpConnection {
  constructor(ws, wsUrl) {
    this.ws = ws
    this.wsUrl = wsUrl
    this.nextId = 1
    this.pending = new Map()
    this.listeners = new Set()
    this.closed = false
    this.closeError = null
    ws.addEventListener('message', (ev) => { void this._onMessage(ev.data) })
    ws.addEventListener('close', () => {
      this.closed = true
      const err = new Error('CDP websocket closed')
      for (const { reject, timer } of this.pending.values()) {
        clearTimeout(timer)
        reject(err)
      }
      this.pending.clear()
    })
    ws.addEventListener('error', () => {
      this.closeError = new Error('CDP websocket error')
    })
  }

  static async open(wsUrl) {
    const ws = new WebSocket(wsUrl)
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`CDP handshake timeout: ${wsUrl}`)), 8000)
      ws.addEventListener('open', () => { clearTimeout(timer); resolve() }, { once: true })
      ws.addEventListener('error', () => { clearTimeout(timer); reject(new Error(`CDP handshake failed: ${wsUrl}`)) }, { once: true })
    })
    return new CdpConnection(ws, wsUrl)
  }

  async _onMessage(data) {
    let text
    if (typeof data === 'string') text = data
    else if (data instanceof ArrayBuffer) text = Buffer.from(data).toString('utf8')
    else if (ArrayBuffer.isView(data)) text = Buffer.from(data.buffer, data.byteOffset, data.byteLength).toString('utf8')
    else if (typeof data?.text === 'function') text = await data.text()
    else text = String(data)
    let msg
    try { msg = JSON.parse(text) } catch { return }
    if (msg.id !== undefined) {
      const entry = this.pending.get(msg.id)
      if (!entry) return
      this.pending.delete(msg.id)
      clearTimeout(entry.timer)
      if (msg.error) entry.reject(new Error(`${entry.method}: ${msg.error.message || JSON.stringify(msg.error)}`))
      else entry.resolve(msg.result)
      return
    }
    for (const listener of this.listeners) {
      try { listener(msg) } catch { /* observers must not break transport */ }
    }
  }

  onEvent(listener) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  send(method, params = {}, timeoutMs = 15000) {
    if (this.closed) return Promise.reject(new Error(`CDP closed before ${method}`))
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new Error(`CDP timeout after ${timeoutMs}ms: ${method}`))
      }, timeoutMs)
      this.pending.set(id, { resolve, reject, timer, method })
      try { this.ws.send(JSON.stringify({ id, method, params })) } catch (err) {
        clearTimeout(timer)
        this.pending.delete(id)
        reject(err)
      }
    })
  }

  close() {
    if (this.closed) return
    try { this.ws.close() } catch { /* already closing */ }
  }
}

export class CdpPage {
  constructor(conn, target, version) {
    this.conn = conn
    this.target = target
    this.version = version
    this.console = []
    this.exceptions = []
    this.logEntries = []
    conn.onEvent((msg) => this._collect(msg))
  }

  _collect(msg) {
    if (msg.method === 'Runtime.consoleAPICalled') {
      const text = (msg.params.args || []).map((a) => a.value ?? a.description ?? a.type).join(' ')
      this.console.push({ type: msg.params.type, text, at: Date.now() })
    } else if (msg.method === 'Runtime.exceptionThrown') {
      const d = msg.params.exceptionDetails || {}
      this.exceptions.push({ text: d.exception?.description || d.text || 'exception', url: d.url, line: d.lineNumber })
    } else if (msg.method === 'Log.entryAdded') {
      const e = msg.params.entry || {}
      this.logEntries.push({ level: e.level, text: e.text, url: e.url, line: e.lineNumber })
    }
  }

  async enableDomains() {
    await this.conn.send('Page.enable')
    await this.conn.send('Runtime.enable')
    try { await this.conn.send('Log.enable') } catch { /* optional domain */ }
  }

  send(method, params, timeoutMs) { return this.conn.send(method, params, timeoutMs) }

  async evaluate(expression, { timeoutMs = 15000 } = {}) {
    const res = await this.conn.send('Runtime.evaluate', {
      expression, awaitPromise: true, returnByValue: true, userGesture: false
    }, timeoutMs)
    if (res.exceptionDetails) {
      const d = res.exceptionDetails
      const text = d.exception?.description || d.exception?.value || d.text || 'evaluate threw'
      throw new Error(`Renderer evaluate failed: ${text}`)
    }
    return res.result?.value
  }

  async waitFor(expression, { timeoutMs = 15000, intervalMs = 100, description = expression } = {}) {
    const deadline = Date.now() + timeoutMs
    let lastErr
    while (Date.now() < deadline) {
      try {
        const value = await this.evaluate(expression, { timeoutMs: 3000 })
        if (value) return value
      } catch (err) { lastErr = err }
      await sleep(intervalMs)
    }
    throw new Error(`waitFor timeout after ${timeoutMs}ms: ${description}${lastErr ? ` (last: ${lastErr.message})` : ''}`)
  }

  async navigate(url, { timeoutMs = 20000 } = {}) {
    const res = await this.conn.send('Page.navigate', { url }, timeoutMs)
    if (res?.errorText) throw new Error(`Page.navigate(${url}) failed: ${res.errorText}`)
    await this.waitFor('document.readyState === "complete"', { timeoutMs, description: `document ready at ${url}` })
  }

  async href() { return this.evaluate('location.href') }

  async viewport() {
    return JSON.parse(await this.evaluate(`JSON.stringify({
      innerWidth, innerHeight, devicePixelRatio,
      scrollWidth: document.documentElement.scrollWidth,
      scrollHeight: document.documentElement.scrollHeight,
      visibility: document.visibilityState, hasFocus: document.hasFocus()
    })`))
  }

  async screenshot(filePath, { timeoutMs = 15000 } = {}) {
    fs.mkdirSync(path.dirname(filePath), { recursive: true })
    let res
    try {
      res = await this.conn.send('Page.captureScreenshot', {
        format: 'png', fromSurface: true, captureBeyondViewport: false
      }, timeoutMs)
    } catch (err) {
      throw new Error(`screenshot failed (${path.basename(filePath)}): ${err.message}; hidden/occluded WebView2 targets may not produce frames`)
    }
    const buf = Buffer.from(res.data, 'base64')
    if (buf.length < 100 || buf.subarray(0, 8).toString('hex') !== '89504e470d0a1a0a') {
      throw new Error(`screenshot did not return a valid PNG (${buf.length} bytes)`)
    }
    fs.writeFileSync(filePath, buf)
    return { file: filePath, bytes: buf.length, sha256: crypto.createHash('sha256').update(buf).digest('hex') }
  }

  close() { this.conn.close() }
}

export async function openPage(port, pick, opts = {}) {
  const { version, target } = await waitForPageTarget(port, pick, opts)
  const wsUrl = assertLoopbackWs(target.webSocketDebuggerUrl, port)
  const conn = await CdpConnection.open(wsUrl)
  const page = new CdpPage(conn, target, version)
  await page.enableDomains()
  return page
}
