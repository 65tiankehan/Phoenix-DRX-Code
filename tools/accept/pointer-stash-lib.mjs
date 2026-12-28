// Shared transport helpers for isolated real-desktop-pointer acceptance.
// CDP is used ONLY for observation/screenshots/navigation; pointer input goes through pointer-inject.ps1 -> Win32 SendInput.
import { spawnSync } from 'node:child_process'
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createHash } from 'node:crypto'
const HERE = dirname(fileURLToPath(import.meta.url))
export const sleep = ms => new Promise(r => setTimeout(r, ms))
export const OUT = resolve(HERE, '../../src-tauri/target/pointer-stash-v2/evidence')
mkdirSync(OUT, { recursive: true })
export async function connect(port = 9261, urlpart = '1431') {
  for (let i = 0; i < 60; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()
      const t = list.find(x => x.type === 'page' && x.url.includes(`:${urlpart}/`) && !x.url.includes('/tray'))
      if (!t) { await sleep(500); continue }
      const ws = new WebSocket(t.webSocketDebuggerUrl)
      await new Promise((res, rej) => { ws.addEventListener('open', res, { once: true }); ws.addEventListener('error', rej, { once: true }) })
      let n = 1; const pending = new Map()
      ws.addEventListener('message', ev => {
        const m = JSON.parse(ev.data); if (!m.id) return
        const p = pending.get(m.id); if (!p) return
        pending.delete(m.id)
        if (m.error) p.rej(new Error(JSON.stringify(m.error)))
        else p.res(m.result)
      })
      const send = (method, params = {}, timeout = 60000) => new Promise((res, rej) => { const id = n++; const timer = setTimeout(() => { pending.delete(id); rej(new Error('CDP timeout ' + method)) }, timeout); pending.set(id, { res, rej, timer }); ws.send(JSON.stringify({ id, method, params })) })
      const ev = async expression => { const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: false }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text); return r.result?.value }
      const shot = async name => { const r = await send('Page.captureScreenshot', { format: 'png' }); const path = resolve(OUT, name); writeFileSync(path, Buffer.from(r.data, 'base64')); return path }
      return { t, send, ev, shot, close: () => ws.close() }
    } catch (e) { if (i === 59) throw e; await sleep(500) }
  }
  throw new Error('no editor page')
}
export function sha(path) { return createHash('sha256').update(readFileSync(path)).digest('hex') }
export async function readProfile(ctx, profilePath) { return JSON.parse(readFileSync(profilePath, 'utf8').replace(/^\uFEFF/, '')) }
export function pidFrom(file) { return Number(readFileSync(resolve(OUT, file), 'utf8').trim()) }
export async function pointer(c, actions, logName) {
  const info = await c.ev(`JSON.stringify({dpr:window.devicePixelRatio,w:innerWidth,h:innerHeight,sx:screenX,sy:screenY,outerW:outerWidth,outerH:outerHeight})`)
  const g = JSON.parse(info)
  if (!logName) {
    const r = spawnSync('pwsh', ['-NoProfile', '-File', resolve(HERE, 'pointer-inject.ps1'), '-ProcessId', String(pidFrom('editor.pid'))], { env: { ...process.env, PHX_POINTER_ACTIONS: JSON.stringify(actions), PHX_POINTER_DPR: String(g.dpr) }, encoding: 'utf8', timeout: 45000 })
    if (r.status !== 0) throw new Error('pointer-inject failed ' + r.stderr + r.stdout)
    return { viewport: g, input: JSON.parse(r.stdout.trim()) }
  }
  const r = spawnSync('pwsh', ['-NoProfile', '-File', resolve(HERE, 'pointer-inject.ps1'), '-ProcessId', String(pidFrom('editor.pid'))], { env: { ...process.env, PHX_POINTER_ACTIONS: JSON.stringify(actions), PHX_POINTER_DPR: String(g.dpr) }, encoding: 'utf8', timeout: 45000 })
  if (r.status !== 0) throw new Error('pointer-inject failed ' + r.stderr + r.stdout)
  const row = { at: new Date().toISOString(), viewport: g, actions, input: JSON.parse(r.stdout.trim()) }
  writeFileSync(resolve(OUT, logName), JSON.stringify(row, null, 2))
  return row
}
export const settle = async (c, ms = 500) => { await sleep(ms); return c.ev('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(location.href))))') }
