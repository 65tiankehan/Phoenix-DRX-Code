// Stash drag acceptance using ONLY CDP Input.dispatchMouseEvent on our own Vite 1431 / CDP 9261 page.
// This is isolated WebView browser-domain pointer input. It is NOT a real host mouse and never calls
// pointer-inject.ps1, SendInput, CUA, or DOM element.click()/dispatchEvent().
import { readFileSync, writeFileSync, existsSync, readdirSync, statSync, copyFileSync } from 'node:fs'
import { resolve, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createHash } from 'node:crypto'
import { connect as rawConnect, sleep, OUT } from './pointer-stash-lib.mjs'

export { sleep, OUT }
export const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
export const V2 = resolve(ROOT, 'src-tauri/target/pointer-stash-v2')
export const PROFILE = resolve(V2, 'env/server/SPT_Runtime/user/profiles/6b2251434dd54816a8b923e1.json')
export const BASELINE = resolve(OUT, 'baseline-profile.json')
export const SOURCE = resolve(ROOT, 'src/routes/stash/+page.svelte')
export const shaFile = p => createHash('sha256').update(readFileSync(p)).digest('hex')
export const sha = p => existsSync(p) ? shaFile(p) : null
export const readJson = p => JSON.parse(readFileSync(p, 'utf8').replace(/^\uFEFF/, ''))
export const profileHash = () => sha(PROFILE)
export const sourceHash = () => sha(SOURCE)
export const now = () => new Date().toISOString()

export async function connect() {
  const c = await rawConnect(9261, '1431')
  if (!c.t.url.includes(':1431/')) throw new Error('not our isolated page')
  return c
}

// CDP's Input domain delivers browser pointer events directly to this page.
export async function mouse(c, type, x, y, extra = {}) {
  if (!Number.isFinite(x) || !Number.isFinite(y)) throw new Error(`bad mouse coordinate ${x},${y}`)
  return c.send('Input.dispatchMouseEvent', { type, x, y, pointerType: 'mouse', ...extra })
}

export async function click(c, x, y, opts = {}) {
  const button = opts.button || 'left'
  const buttons = button === 'left' ? 1 : button === 'right' ? 2 : 4
  await mouse(c, 'mouseMoved', x, y)
  await sleep(35)
  await mouse(c, 'mousePressed', x, y, { button, buttons, clickCount: 1, ...(opts.modifiers ? { modifiers: opts.modifiers } : {}) })
  await sleep(opts.hold || 70)
  await mouse(c, 'mouseReleased', x, y, { button, buttons: 0, clickCount: 1, ...(opts.modifiers ? { modifiers: opts.modifiers } : {}) })
  await sleep(opts.after ?? 120)
}

export async function wheel(c, x, y, deltaY, deltaX = 0) {
  await mouse(c, 'mouseWheel', x, y, { deltaX, deltaY })
  await sleep(250)
}

// Real CDP mousePressed + stepped mouseMoved(buttons:1) + mouseReleased. No DOM events created.
export async function drag(c, from, to, opts = {}) {
  const steps = opts.steps ?? 12
  const ms = opts.ms ?? 180
  const modifiers = opts.modifiers ?? 0
  const button = opts.button ?? 'left'
  const buttons = button === 'left' ? 1 : button === 'right' ? 2 : 4
  await mouse(c, 'mouseMoved', from[0], from[1])
  await sleep(45)
  await mouse(c, 'mousePressed', from[0], from[1], { button, buttons, clickCount: 1, modifiers })
  await sleep(80)
  for (let i = 1; i <= steps; i++) {
    const t = i / steps
    await mouse(c, 'mouseMoved', from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t, { button, buttons, modifiers })
    await sleep(ms / steps)
  }
  if (opts.beforeRelease) await opts.beforeRelease()
  if (opts.cancel) {
    // CDP has no pointercancel dispatch input; move away and release outside instead for the non-write control.
    await c.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: to[0], y: to[1], button, buttons: 0, clickCount: 1, modifiers })
    return
  }
  await mouse(c, 'mouseReleased', to[0], to[1], { button, buttons: 0, clickCount: 1, modifiers })
  await sleep(opts.after ?? 250)
}

export async function installObserver(c) {
  return c.ev(`(()=>{
    if(window.__pvCdp) return 'already';
    window.__pvCdp=true; window.__pv=[];
    const rec=e=>{let t=e.target;if(!t||!t.closest||!t.closest('.gstage,.box-stage,.gdrag,.box-card'))return; window.__pv.push({type:e.type,trusted:e.isTrusted,id:e.pointerId,x:e.clientX,y:e.clientY,buttons:e.buttons,target:(typeof t.className==='string'?t.className:t.tagName)||t.tagName,ghost:!!document.querySelector('.gdrag'),mini:document.querySelector('.gdrag')?.innerText.trim()});if(window.__pv.length>400)window.__pv.shift()};
    for(let t of ['pointerdown','pointermove','pointerup','pointercancel','mousedown','mouseup','click'])document.addEventListener(t,rec,true);
    return 'installed'})()`)
}

export async function waitGrid(c, timeout = 12000) {
  const until = Date.now() + timeout
  for (;;) {
    try {
      const state = JSON.parse(await c.ev(`JSON.stringify({href:location.href,grid:!!document.querySelector('.gstage'),rows:document.querySelectorAll('.gstage .gitem').length,text:document.body.innerText.replace(/\\s+/g,' ').slice(0,140)})`))
      if (state.href.includes(':1431/stash') && state.grid && state.rows > 0) { await sleep(200); await installObserver(c); return state }
    } catch {
      // The page can be between navigation contexts while reloading; retry until the deadline.
    }
    if (Date.now() > until) throw new Error('grid not ready within timeout')
    await sleep(250)
  }
}

export async function reload(c) {
  await c.send('Page.reload', { ignoreCache: false })
  await sleep(400)
  return waitGrid(c, 16000)
}

export async function snap(c) {
  const data = JSON.parse(await c.ev(`JSON.stringify((()=>{
    const st=document.querySelector('.gstage'); if(!st)return {ok:false,body:document.body.innerText.replace(/\\s+/g,' ').slice(0,220)};
    const R=e=>{let r=e.getBoundingClientRect();return {x:r.x,y:r.y,w:r.width,h:r.height,right:r.right,bottom:r.bottom}};
    const gw=document.querySelector('.gridwrap');
    const items=[...st.querySelectorAll('.gitem')].map((e,i)=>{let r=R(e);return {i,text:e.innerText.replace(/\\s+/g,' ').trim(),cls:e.className,style:e.getAttribute('style'),r}});
    return {ok:true,href:location.href,stage:R(st),gridwrap:{...R(gw),scrollTop:gw.scrollTop,clientHeight:gw.clientHeight,scrollHeight:gw.scrollHeight},cols:st.querySelectorAll('.gcell').length,items,toasts:[...document.querySelectorAll('.toast')].map(e=>e.innerText.trim()),dialog:!!document.querySelector('.box-card'),sel:[...st.querySelectorAll('.gitem')].filter(e=>/selected|sel\\b/.test(e.className)).map(e=>e.innerText.replace(/\\s+/g,' ').trim()),bodyScrollY:window.scrollY,viewport:{w:innerWidth,h:innerHeight,dpr:devicePixelRatio},obs:window.__pvCdp===true};})())`))
  if (data.ok) {
    data.at = now()
    data.cells = data.items.map(i => ({ ...i, col: Math.round((i.r.x - data.stage.x) / 74), row: Math.round((i.r.y - data.stage.y) / 74), sw: Math.round((i.r.w + 4) / 74), sh: Math.round((i.r.h + 4) / 74) }))
  }
  return data
}

export function diskState() {
  const p = readJson(PROFILE)
  const inv = p.characters.pmc.Inventory
  const stash = inv.items.filter(i => i.parentId === inv.stash && i.location && typeof i.location === 'object')
  const bp = resolve(V2, 'env/roaming/backups')
  let backups = []
  const walk = d => {
    if (!existsSync(d)) return
    for (const n of readdirSync(d)) {
      const f = join(d, n)
      // The product atomically stages then renames backups. An acceptance observer must
      // tolerate a staging entry disappearing between readdir and stat, and only count
      // completed JSON files (temporary names include the writer pid after .tmp-).
      try {
        const st = statSync(f)
        if (st.isDirectory()) { walk(f); continue }
        if (n.endsWith('.json')) backups.push({ path: f, name: n, size: st.size, sha: shaFile(f), mtime: st.mtime.toISOString() })
      } catch (e) {
        if (e.code !== 'ENOENT') throw e
      }
    }
  }
  walk(bp)
  backups.sort((a, b) => a.mtime.localeCompare(b.mtime) || a.name.localeCompare(b.name))
  return { at: now(), profileSha: profileHash(), rows: stash.length, stash, backups, roamingBackupsExists: existsSync(bp) }
}

export function restoreBaseline() {
  copyFileSync(BASELINE, PROFILE)
  const h = profileHash()
  if (h !== shaFile(BASELINE)) throw new Error('rollback hash mismatch')
  return h
}

export function diffStash(before, after) {
  const b = new Map(before.stash.map(i => [i._id, i])), a = new Map(after.stash.map(i => [i._id, i]))
  const moved = []
  for (const [id, bi] of b) {
    const ai = a.get(id)
    if (!ai) { moved.push({ id, old: bi.location, new: null }); continue }
    const loc = x => JSON.stringify({ x: x.x, y: x.y, r: x.r ?? 0 })
    if (loc(bi.location) !== loc(ai.location)) moved.push({ id, old: bi.location, new: ai.location })
  }
  return { counts: [before.rows, after.rows], moved }
}

export async function evidenceShot(c, name) {
  try { return await c.shot(name) } catch (e) { return `capture failed:${e.message}` }
}

export function saveJson(name, value) {
  const p = resolve(OUT, name)
  writeFileSync(p, JSON.stringify(value, null, 2))
  return p
}
