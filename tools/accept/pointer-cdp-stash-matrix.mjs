// Isolated WebView browser-domain pointer-event acceptance for the stash drag branches.
// Input is exclusively CDP Input.dispatchMouseEvent (see pointer-cdp-stash-lib.mjs).
// This is NOT real host/OS pointer evidence, and does not call pointer-inject.ps1, CUA, or DOM dispatch.
import {
  connect, wheel, drag, reload, snap, diskState, restoreBaseline,
  diffStash, evidenceShot, saveJson, sourceHash, profileHash, sleep, now, readJson, PROFILE, V2
} from './pointer-cdp-stash-lib.mjs'
import { writeFileSync } from 'node:fs'
import { resolve } from 'node:path'

const newBackups = (before, after) => {
  const s = new Set(before.map(b => b.path))
  return after.filter(b => !s.has(b.path))
}
const outFile = name => resolve(V2, 'evidence', name)

async function prepare(c) {
  // Always start a named branch from the immutable baseline and verify it through a fresh UI read.
  const h = restoreBaseline()
  const st = await reload(c)
  const before = diskState()
  if (before.profileSha !== h) throw new Error('baseline changed during reload')
  return { baselineSha: h, before, observed: await snap(c), wait: st }
}

async function waitSaved(c, beforeSha, beforeBackups, timeout = 15000) {
  const started = Date.now()
  const samples = []
  let last = ''
  let savedAt = null
  for (;;) {
    const d = diskState()
    const sig = `${d.profileSha}|${d.backups.length}|${snapCache || ''}`
    if (sig !== last) {
      samples.push({ t: Date.now() - started, sha: d.profileSha, backups: d.backups.length })
      last = sig
    }
    if (d.profileSha !== beforeSha) { savedAt = Date.now() - started; break }
    if (Date.now() - started > timeout) break
    await sleep(100)
  }
  // Let dependent save / toast / any duplicate transaction settle before reading or reloading.
  if (savedAt !== null) {
    await sleep(1600)
    const end = Date.now() - started
    const d = diskState()
    samples.push({ t: end, sha: d.profileSha, backups: d.backups.length, settled: true })
  }
  return { savedAt, changed: savedAt !== null, samples, elapsed: Date.now() - started }
}
const snapCache = ''

function summarize(s) {
  if (!s?.ok) return s
  return {
    at: s.at, href: s.href, viewport: s.viewport, stage: s.stage, gridwrap: s.gridwrap,
    toasts: s.toasts, dialog: s.dialog, sel: s.sel, obs: s.obs,
    visible: s.cells.filter(x => x.r.x < 780 && x.r.bottom > 225 && x.r.y < 708).map(x => ({ text: x.text, col: x.col, row: x.row, sw: x.sw, sh: x.sh, r: x.r }))
  }
}
const itemPos = (p, id) => p.characters.pmc.Inventory.items.find(i => i._id === id)
const byId = (d, id) => d.stash.find(i => i._id === id)
const cell = (s, col, row) => s.cells.find(x => x.col === col && x.row === row)
const cellCenter = (s, col, row) => ({ x: s.stage.x + col * 74 + 35.02, y: s.stage.y + row * 74 + 35.02 })
const itemCenter = cell => ({ x: cell.r.x + cell.r.w / 2, y: cell.r.y + cell.r.h / 2 })
const events = c => c.ev('JSON.stringify(window.__pv||[])').then(JSON.parse)
const errors = c => c.ev(`JSON.stringify((()=>{try{return {errs:window.__errs||[],toasts:[...document.querySelectorAll('.toast')].map(x=>x.innerText),spells:[...document.querySelectorAll('[role=status],[role=alert]')].map(x=>x.innerText)}}catch(e){return {probeError:String(e)}}})())`).then(JSON.parse)

// Scroll with real CDP wheel, then wait for scrollTop to reach the requested position.
async function scrollTo(c, top) {
  const get = async () => JSON.parse(await c.ev(`JSON.stringify((()=>{const g=document.querySelector('.gridwrap');return {top:g.scrollTop,max:g.scrollHeight-g.clientHeight}})())`))
  let x = await get()
  for (let i = 0; i < 35 && Math.abs(x.top - top) > 12; i++) {
    const dy = Math.max(-900, Math.min(900, top - x.top))
    await wheel(c, 400, 480, dy)
    await sleep(320)
    const y = await get()
    if (y.top === x.top && Math.abs(dy) > 8) break
    x = y
  }
  return get()
}
async function installErrors(c) {
  await c.ev(`(()=>{window.__errs=[];window.addEventListener('error',e=>window.__errs.push('error:'+e.message));window.addEventListener('unhandledrejection',e=>window.__errs.push('reject:'+String(e.reason)));return true})()`)
}

async function saveResult(name, r) {
  const p = saveJson(name, r)
  console.log('RESULT', p, JSON.stringify({ case: r.case, sourceBefore: r.sourceBefore?.slice(0,12), sourceAfter: r.sourceAfter?.slice(0,12), raw: r.raw?.map(x => [x.col, x.row, x.text]), rawOk: r.rawOk, saved: r.save, moved: r.diskMoved, reload: r.reload?.cells, backupsNew: r.backupsNew?.map(b => b.name) }))
}

async function runSingle(c) {
  const caseName = '02-single-to-empty'
  const prep = await prepare(c)
  await installErrors(c)
  let s = prep.observed
  const src = cell(s, 4, 0)
  if (!src || Math.abs(src.r.w - 70) > 2) throw new Error('source cell not at expected empty row0 c4; got ' + JSON.stringify(src))
  const from = itemCenter(src), to = cellCenter(s, 3, 0)
  const id = prep.before.stash.find(x => x.location.x === 4 && x.location.y === 0 && x.location.r === 0)._id
  let mid, midShot, midEvents
  const sourceBefore = sourceHash()
  await drag(c, [from.x, from.y], [to.x, to.y], {
    steps: 14, ms: 200, after: 0,
    beforeRelease: async () => { mid = await snap(c); midShot = await evidenceShot(c, 'cdp-10-single-middrag.png'); midEvents = await events(c) }
  })
  const releasedAt = now()
  let early = await errors(c)
  const save = await waitSaved(c, prep.baselineSha, prep.before.backups)
  const after = await snap(c)
  const shotAfter = await evidenceShot(c, 'cdp-11-single-after.png')
  const ev = await events(c)
  const diskAfter = diskState()
  const backupDelta = newBackups(prep.before.backups, diskAfter.backups)
  const diskMoved = diffStash(prep.before, diskAfter)
  const sourceAfter = sourceHash()
  await reload(c)
  const reloadSnap = await snap(c)
  const reloadDisk = diskState()
  const r = {
    case: caseName, method: '隔离 WebView 浏览器域指针事件 / CDP Input.dispatchMouseEvent only', at: now(), releasedAt,
    sourceBefore, sourceAfter, baselineSha: prep.baselineSha, source: { id, tpl: itemPos(readJson(PROFILE), id)._tpl, fromCell: [4, 0], targetCell: [3, 0], from, to },
    before: summarize(prep.observed), mid: summarize(mid), midShot, midEvents, errorsEarly: early,
    after: summarize(after), shotAfter, events: ev, save, diskBefore: summarizeDisk(prep.before), diskAfter: summarizeDisk(diskAfter), diskMoved, backupsNew: backupDelta,
    raw: after.cells.filter(x => x.row === 0 && x.col >= 3 && x.col <= 5).map(x => ({ col: x.col, row: x.row, text: x.text, r: x.r })), rawOk: true,
    reload: { cells: reloadSnap.cells.filter(x => x.row === 0 && x.col >= 3 && x.col <= 5).map(x => ({ col: x.col, row: x.row, text: x.text, r: x.r })), toasts: reloadSnap.toasts, diskSha: reloadDisk.profileSha }
  }
  await saveResult('cdp-result-' + caseName + '.json', r)
}

// One reusable drag transaction. Coordinates always come from freshly observed DOM rects;
// release is offset by the same grab delta as mousePressed, as a real pointer would be.
async function runMove(c, spec) {
  const {
    caseName, source: [sc, sr], target: [tc, tr], scrollTop = 0,
    expect = 'accept', steps = 16, ms = 240, shotId = 'move'
  } = spec
  const prep = await prepare(c)
  await installErrors(c)
  await c.ev(`(()=>{window.__be=[];for(const t of ['pointerover','pointerenter','mouseover','pointerdown','pointermove','pointerup','click'])document.addEventListener(t,e=>{if(e.target?.closest?.('.box-stage'))window.__be.push({t:e.type,trusted:e.isTrusted,x:e.clientX,y:e.clientY,target:e.target.getAttribute?.('aria-label')||e.target.className})},true);return true})()`)
  const scrolled = await scrollTo(c, scrollTop)
  const beforeSnap = await snap(c)
  // Use the browser's actual rendered target cells. Do not model the grid from a guessed pitch:
  // both the cells and the items participate in the same CSS grid, so measuring them exposes
  // any layout drift that a hard-coded coordinate calculation would hide.
  const gcells = JSON.parse(await c.ev(`JSON.stringify([...document.querySelectorAll('.gstage .gcell')].map(e=>{const m=e.getAttribute('style')?.match(/grid-area:\\s*(\\d+)\\s*\\/\\s*(\\d+)/);const r=e.getBoundingClientRect();return m?{row:+m[1]-1,col:+m[2]-1,x:r.x,y:r.y,w:r.width,h:r.height,style:e.getAttribute('style')}:null}).filter(Boolean))`))
  const dest = gcells.find(x => x.col === tc && x.row === tr)
  if (!dest) throw new Error(`visible target cell ${tc},${tr} absent; DOM cells ${gcells.length}`)
  const sourceBefore = sourceHash()
  const src = cell(beforeSnap, sc, sr)
  if (!src) throw new Error(`source ${sc},${sr} absent after scroll ${JSON.stringify(scrolled)}`)
  // A user can start from the visible centre even if an intrinsically tall item is partly clipped.
  const srcCenter = itemCenter(src)
  const w = beforeSnap.gridwrap
  if (srcCenter.x < w.x + 1 || srcCenter.x > w.right - 1 || srcCenter.y < w.y + 1 || srcCenter.y > w.bottom - 1) throw new Error(`source centre not inside visible grid ${JSON.stringify({ srcCenter, wrap: w, src: src.r })}`)
  const raw = readJson(PROFILE)
  const id = prep.before.stash.find(x => x.location.x === sc && x.location.y === sr && Number(x.location.r || 0) === 0)?._id
  if (!id) throw new Error(`source disk item missing at ${sc},${sr}`)
  const original = raw.characters.pmc.Inventory.items.find(x => x._id === id)
  const from = itemCenter(src)
  const grab = { dx: from.x - src.r.x, dy: from.y - src.r.y }
  // Align the grabbed visual centre with the same point on the real destination footprint.
  // src.r and dest include the internal gaps for multi-cell footprints.
  const targetPoint = { x: dest.x + grab.dx, y: dest.y + grab.dy }
  if (targetPoint.x < w.x + 1 || targetPoint.x > w.right - 1 || targetPoint.y < w.y + 1 || targetPoint.y > w.bottom - 1) throw new Error(`release point outside visible grid ${JSON.stringify({ targetPoint, dest, wrap: w })}`)
  // Mirror the inspected endDrag() arithmetic to record what the current product predicts
  // for this natural visible-cell drop. This is only a prediction; file/UI evidence decides the verdict.
  const codeStep = (beforeSnap.stage.w - 4 * 9) / 10 + 4
  const predicted = { x: Math.round((targetPoint.x - grab.dx - beforeSnap.stage.x) / codeStep), y: Math.round((targetPoint.y - grab.dy - beforeSnap.stage.y) / codeStep), r: 0 }
  // Compute logical occupancy of the intended destination from baseline DOM, not from assumptions.
  const occupied = Array.from({ length: 80 }, () => Array(10).fill(null))
  for (const i of beforeSnap.cells) for (let y = 0; y < i.sh; y++) for (let x = 0; x < i.sw; x++) if (occupied[i.row + y] && i.col + x < 10) occupied[i.row + y][i.col + x] = { col: i.col, row: i.row, text: i.text }
  const targetFootprint = []
  for (let y = 0; y < src.sh; y++) for (let x = 0; x < src.sw; x++) targetFootprint.push({ col: tc + x, row: tr + y, existing: occupied[tr + y]?.[tc + x] || null })
  if (expect === 'accept' && targetFootprint.some(x => x.existing)) throw new Error('destination not fully empty ' + JSON.stringify(targetFootprint))
  if (expect === 'reject-partial' && (!targetFootprint.some(x => x.existing) || targetFootprint.every(x => x.existing))) throw new Error('partial-overlap fixture is not a mixed occupancy target ' + JSON.stringify(targetFootprint))
  let mid, midShot, midEvents
  await drag(c, [from.x, from.y], [targetPoint.x, targetPoint.y], {
    steps, ms, after: 0,
    beforeRelease: async () => {
      mid = await snap(c)
      midShot = await evidenceShot(c, `cdp-${shotId}-middrag.png`)
      midEvents = await events(c)
    }
  })
  const releasedAt = new Date().toISOString()
  let early = await errors(c)
  let save, after, afterFeedback
  if (expect === 'accept') {
    save = await waitSaved(c, prep.baselineSha, prep.before.backups, 18000)
    after = await snap(c)
  } else {
    // Rejections do not change the profile: wait for a visible error/selection or enough time to rule out a delayed write.
    const t0 = Date.now(); const fb = []
    for (;;) {
      after = await snap(c)
      const err = await errors(c)
      fb.push({ t: Date.now() - t0, toasts: after.toasts, sel: after.sel, errs: err })
      if (after.toasts.length || err.toasts?.length || Date.now() - t0 > 8500) break
      await sleep(220)
    }
    afterFeedback = fb
    save = { changed: profileHash() !== prep.baselineSha, samples: [], elapsed: Date.now() - t0 }
    await sleep(800)
  }
  const shotAfter = await evidenceShot(c, `cdp-${shotId}-after.png`)
  const ev = await events(c)
  const boxEvents = JSON.parse(await c.ev('JSON.stringify(window.__be||[])'))
  const diskAfter = diskState()
  const backupDelta = newBackups(prep.before.backups, diskAfter.backups)
  const diskMoved = diffStash(prep.before, diskAfter)
  const diskItem = byId(diskAfter, id)
  const sourceAfter = sourceHash()
  await reload(c)
  const reloadSnap = await snap(c)
  const r = {
    case: caseName, method: '隔离 WebView 浏览器域指针事件 / CDP Input.dispatchMouseEvent only', at: now(), releasedAt,
    expectation: expect, sourceBefore, sourceAfter, baselineSha: prep.baselineSha,
    viewport: beforeSnap.viewport, scroll: scrolled, source: { id, tpl: original._tpl, text: src.text, footprint: [src.sw, src.sh], fromCell: [sc, sr], targetCell: [tc, tr], from, grab, targetPoint },
    layoutMapping: { stage: beforeSnap.stage, sourceRect: src.r, targetCellRect: dest, targetCellStyle: dest.style, codeStep, predicted, targetDeltaFromCode: { x: dest.x - (beforeSnap.stage.x + tc * codeStep), y: dest.y - (beforeSnap.stage.y + tr * codeStep) } },
    destinationCheck: targetFootprint, before: summarize(beforeSnap), mid: summarize(mid), midShot, midEvents, errorsEarly: early,
    after: summarize(after), afterFeedback, shotAfter, events: ev, boxEvents, save, diskMoved, backupsNew: backupDelta,
    rotated: original.location?.r ?? 0,
    reload: { at: now(), visible: reloadSnap.cells.filter(x => x.r.bottom > reloadSnap.gridwrap.y && x.r.y < reloadSnap.gridwrap.bottom).map(x => ({ text: x.text, col: x.col, row: x.row, sw: x.sw, sh: x.sh })), toasts: reloadSnap.toasts, diskSha: diskState().profileSha }
  }
  r.assertions = expect === 'accept'
    ? { saved: save.changed, oneItemChanged: diskMoved.moved.length === 1, landedAtRequested: JSON.stringify({ x: tc, y: tr, r: original.location?.r ?? 0 }) === JSON.stringify({ x: diskItem?.location?.x, y: diskItem?.location?.y, r: diskItem?.location?.r ?? 0 }), landedAtPredicted: JSON.stringify(predicted) === JSON.stringify({ x: diskItem?.location?.x, y: diskItem?.location?.y, r: diskItem?.location?.r ?? 0 }), uiReloadContains: reloadSnap.cells.some(x => x.col === tc && x.row === tr) }
    : { rejectedNoDiskChange: diskAfter.profileSha === prep.baselineSha && diskMoved.moved.length === 0, sourceStillOnDisk: !!diskItem, uiStillAtSource: after.cells.some(x => x.col === sc && x.row === sr && x.text === src.text) }
  await saveResult('cdp-result-' + caseName + '.json', r)
  return r
}
function summarizeDisk(d) { return { at: d.at, profileSha: d.profileSha, rows: d.rows, backups: d.backups.map(b => ({ name: b.name, size: b.size, sha: b.sha, mtime: b.mtime })) } }

const mode = process.argv[2] || 'single'
const c = await connect()
let exitCode = 0
const cases = {
  vertical: { caseName: '03-vertical-1x2-MRE', source: [0, 30], target: [5, 27], scrollTop: 1930, shotId: '30-vertical' },
  horizontal: { caseName: '04-horizontal-2x1-pistol', source: [8, 23], target: [2, 23], scrollTop: 1450, shotId: '40-horizontal' },
  helmet: { caseName: '05-large-2x2-helmet', source: [0, 33], target: [4, 28], scrollTop: 2150, shotId: '50-helmet' },
  overlap: { caseName: '06-horizontal-partial-overlap-reject', source: [8, 23], target: [5, 23], scrollTop: 1450, expect: 'reject-partial', shotId: '60-overlap' }
}
try {
  if (mode === 'single') await runSingle(c)
  else if (cases[mode]) {
    await runMove(c, cases[mode])
    const h = restoreBaseline()
    const st = await reload(c)
    const clean = { at: now(), expectedSha: h, diskSha: profileHash(), restored: profileHash() === h, source: sourceHash(), grid: st.rows }
    writeFileSync(outFile('cdp-cleanup-' + mode + '.json'), JSON.stringify(clean, null, 2))
    console.log('CLEANUP', JSON.stringify(clean))
  }
  else throw new Error('unknown mode ' + mode)
} catch (e) {
  console.error('MATRIX_ERROR', e.stack || e)
  exitCode = 1
  try {
    await sleep(1200)
    const h = restoreBaseline()
    await reload(c)
    console.error('CLEANUP_AFTER_ERROR', h === profileHash())
  } catch (cleanupError) { console.error('CLEANUP_FAILED', cleanupError.stack || cleanupError) }
} finally {
  try { c.close() } catch { /* the debugger socket may already be closed */ }
  await sleep(350)
  process.exit(exitCode)
}
