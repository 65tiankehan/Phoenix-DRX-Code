// Real original-page stash acceptance on the disposable isolated fixture only.
// Renderer-scoped mouse events (CDP Input.*) drive the actual pointer handlers; all
// reads/writes go through the freshly built real Tauri backend with isolated appdata.
export default {
  name: 'real fixture stash pointer drag alignment backup restore',
  backend: 'editor-real',
  route: '/stash',
  timeoutMs: 240000,
  async run(ctx) {
    const id = '6b2251434dd54816a8b923e1'
    const q = JSON.stringify
    const invoke = (name, args) => `window.__TAURI_INTERNALS__.invoke(${q(name)}, ${q(args)})`
    const load = () => ctx.evaluate(invoke('stash_load', { id }))
    const backups = () => ctx.evaluate(invoke('backup_list', { id }))
    // The original shell may lazily show one or more startup notices after data loads.
    // They are genuine modal UI: close only through Escape and wait for a quiet interval.
    const dismissAnnouncements = async () => {
      let quiet = 0
      for (let attempt = 0; attempt < 24 && quiet < 4; attempt += 1) {
        const visible = await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"]')`)
        if (visible) {
          await ctx.pressKey('escape')
          await ctx.sleep(550)
          quiet = 0
        } else {
          await ctx.sleep(300)
          quiet += 1
        }
      }
      ctx.check(!(await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"]')`)), '公告弹窗应能通过 Escape 全部关闭')
    }

    await ctx.waitFor(`location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`, { timeoutMs: 30000, description: '真实 Tauri 页面就绪' })
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 10000, description: '欢迎层' })
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* The welcome layer is optional on a relaunch. */ }
    await ctx.waitFor(`!document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 15000, description: '欢迎层退出' })
    await ctx.sleep(900)
    await ctx.waitFor(`document.querySelectorAll('.gstage .gitem').length > 100 && document.querySelectorAll('.gcell').length > 100`, { timeoutMs: 35000, description: '原版仓库网格加载完成' })
    await ctx.sleep(800)
    // On a fresh isolated appdata directory the shell defers its startup notice for
    // several seconds after the grid mounts. Let it actually arrive before first input.
    await ctx.sleep(4200)
    await dismissAnnouncements()
    await ctx.sleep(1200)
    await dismissAnnouncements()

    const readDom = () => ctx.evaluate(`(() => {
      const rr = r => ({ l: r.left, t: r.top, r: r.right, b: r.bottom, w: r.width, h: r.height });
      const wrap = document.querySelector('.gridwrap');
      const stage = document.querySelector('.gstage');
      const items = [...document.querySelectorAll('.gstage .gitem')].map((el, i) => {
        const cs = el.style.gridColumn.split('/'), rs = el.style.gridRow.split('/');
        const span = s => Number((s || '').match(/span\\s+(\\d+)/)?.[1] || 1);
        const r = rr(el.getBoundingClientRect());
        return { i, x: parseInt(cs[0]) - 1, y: parseInt(rs[0]) - 1, sw: span(cs[1]), sh: span(rs[1]), ...r };
      });
      const cells = [...document.querySelectorAll('.gcell')].map(el => rr(el.getBoundingClientRect()));
      return { wrap: rr(wrap.getBoundingClientRect()), scrollTop: wrap.scrollTop, scrollHeight: wrap.scrollHeight, stage: rr(stage.getBoundingClientRect()), layer: rr(document.querySelector('.gitems').getBoundingClientRect()), items, cells };
    })()`)

    // Alignment of every projected item against the bottom-cell geometry in the same real page.
    const measureAlignment = dom => {
      let max = 0
      for (const it of dom.items) {
        const last = dom.cells[(it.y + it.sh - 1) * 10 + it.x + it.sw - 1]
        const first = dom.cells[it.y * 10 + it.x]
        for (const d of [Math.abs(it.l - first.l), Math.abs(it.t - first.t), Math.abs(it.r - last.r), Math.abs(it.b - last.b)]) max = Math.max(max, d)
      }
      return { itemCount: dom.items.length, cellCount: dom.cells.length, maxDeviationPx: Number(max.toFixed(4)), stageEqualsLayer: ['l', 't', 'r', 'b'].every(k => Math.abs(dom.stage[k] - dom.layer[k]) < 0.02) }
    }

    const initialBackups = await backups()
    const initial = await load()
    ctx.check(Array.isArray(initial?.items) && initial.items.length === 231, '真实后端应读出 231 条仓库物品，实际 ' + initial?.items?.length)
    const dom0 = await readDom()
    const align0 = measureAlignment(dom0)
    ctx.check(align0.itemCount === 229 && align0.cellCount === 720, '原版应绘制 229 件网格内物品与 720 个底格')
    ctx.check(align0.stageEqualsLayer, '底格舞台与物品层必须完全重合')
    ctx.check(align0.maxDeviationPx <= 1.25, '全部真实物品四边应贴合底格，最大偏差 ' + align0.maxDeviationPx + 'px')
    await ctx.snapshot('initial-alignment', { alignment: align0, backupCount: initialBackups.length })

    const findCandidate = (dom, sourceW, sourceH, destW, destH) => {
      const cols = 10, rows = dom.cells.length / cols, used = new Set()
      for (const it of dom.items) for (let y = it.y; y < it.y + it.sh; y++) for (let x = it.x; x < it.x + it.sw; x++) used.add(x + ':' + y)
      const free = (x, y, w, h) => {
        if (x < 0 || y < 0 || x + w > cols || y + h > rows) return false
        for (let yy = y; yy < y + h; yy++) for (let xx = x; xx < x + w; xx++) if (used.has(xx + ':' + yy)) return false
        return true
      }
      let best = null
      for (const src of dom.items.filter(i => i.sw === sourceW && i.sh === sourceH)) {
        for (let dy = 0; dy <= rows - destH; dy++) for (let dx = 0; dx <= cols - destW; dx++) {
          if (!free(dx, dy, destW, destH)) continue
          const maxY = Math.max(src.y + src.sh - 1, dy + destH - 1), minY = Math.min(src.y, dy)
          if (maxY - minY > 5) continue
          const score = Math.abs(dy - src.y) + Math.abs(dx - src.x) + minY * 0.02
          if (!best || score < best.score) best = { score, sx: src.x, sy: src.y, sw: src.sw, sh: src.sh, dx, dy, dw: destW, dh: destH, topRow: minY }
        }
      }
      if (!best) throw new Error(`找不到 ${sourceW}x${sourceH} → ${destW}x${destH} 的真实网格用例`)
      return best
    }

    const scrollToRow = async row => {
      await ctx.evaluate(`(() => { const w=document.querySelector('.gridwrap'); const c=document.querySelectorAll('.gcell')[${row * 10}]; w.scrollTop += c.getBoundingClientRect().top - w.getBoundingClientRect().top - 4; return w.scrollTop; })()`)
      await ctx.sleep(180)
    }

    const readRects = c => ctx.evaluate(`(() => {
      const rr = r => ({ l: r.left, t: r.top, r: r.right, b: r.bottom, w: r.width, h: r.height });
      const cells=[...document.querySelectorAll('.gcell')];
      const item=[...document.querySelectorAll('.gstage .gitem')].find(el => { const cs=el.style.gridColumn.split('/'),rs=el.style.gridRow.split('/'); const sp=s=>Number((s||'').match(/span\\s+(\\d+)/)?.[1]||1); return parseInt(cs[0])-1===${c.sx} && parseInt(rs[0])-1===${c.sy} && sp(cs[1])===${c.sw} && sp(rs[1])===${c.sh}; });
      if (!item) return { error:'source DOM not found' };
      const a=rr(item.getBoundingClientRect());
      const first=rr(cells[${c.dy} * 10 + ${c.dx}].getBoundingClientRect());
      const last=rr(cells[(${c.dy} + ${c.dh} - 1) * 10 + ${c.dx} + ${c.dw} - 1].getBoundingClientRect());
      const wrap=rr(document.querySelector('.gridwrap').getBoundingClientRect());
      const target={ l:first.l,t:first.t,r:last.r,b:last.b,w:last.r-first.l,h:last.b-first.t };
      return { source:a,target,wrap };
    })()`)

    const movedEvidence = []
    let current = initial
    let previousBackups = initialBackups
    const created = []
    const scenarios = [
      { key: 'single-1x1-to-empty', sw: 1, sh: 1, dw: 1, dh: 1, rotate: false },
      { key: 'magazine-1x2-to-empty', sw: 1, sh: 2, dw: 1, dh: 2, rotate: false },
      { key: 'wide-2x1-to-empty', sw: 2, sh: 1, dw: 2, dh: 1, rotate: false },
      { key: 'vertical-1x2-rotate-to-2x1', sw: 1, sh: 2, dw: 2, dh: 1, rotate: true }
    ]

    for (const sc of scenarios) {
      const dom = await readDom()
      const cand = findCandidate(dom, sc.sw, sc.sh, sc.dw, sc.dh)
      const srcRow = current.items.find(it => it.x === cand.sx && it.y === cand.sy && (it.rot ? it.h : it.w) === sc.sw && (it.rot ? it.w : it.h) === sc.sh)
      ctx.check(!!srcRow, sc.key + ' 源物品应与真实后端坐标一致')
      if (!srcRow) continue
      await scrollToRow(cand.topRow)
      const rects = await readRects(cand)
      ctx.check(!rects.error && rects.source.t >= rects.wrap.t && rects.source.b <= rects.wrap.b && rects.target.t >= rects.wrap.t && rects.target.b <= rects.wrap.b, sc.key + ' 源和落点应同时在隔离页可视网格区域')
      if (rects.error) continue
      const from = { x: rects.source.l + rects.source.w / 2, y: rects.source.t + rects.source.h / 2 }
      const to = { x: rects.target.l + rects.target.w / 2, y: rects.target.t + rects.target.h / 2 }
      let mid = null
      await ctx.dragPoints(from, to, {
        steps: 22, durationMs: 340, settleMs: 220,
        beforeRelease: async () => {
          if (sc.rotate) { await ctx.pressKey('r'); await ctx.sleep(120) }
          mid = await ctx.evaluate(`(() => { const g=document.querySelector('.gdrag'), d=document.querySelector('.gdrop'), s=document.querySelector('.gstage .gitem.dragging'); const cs=d?.style.gridColumn.split('/'), rs=d?.style.gridRow.split('/'); return { ghost:!!g, sourceDimmed:!!s, drop:!!d, dropBad:d?.classList.contains('bad')||false, dropX:cs?parseInt(cs[0])-1:null, dropY:rs?parseInt(rs[0])-1:null, dropText:cs?.join('/')+' '+rs?.join('/') }; })()`)
        }
      })
      ctx.check(mid?.ghost && mid.sourceDimmed && mid.drop && !mid.dropBad, sc.key + ' 按住时应显示跟随幽灵、源降透明与有效落点预览 ' + q(mid))
      ctx.check(mid?.dropX === cand.dx && mid.dropY === cand.dy, sc.key + ' 松手前落点预览应对准目标格 ' + q(mid))
      const expectRot = sc.rotate ? !srcRow.rot : srcRow.rot
      await ctx.waitFor(`(async () => { const d=await ${invoke('stash_load', { id })}; const it=d?.items?.find(x=>x.id===${q(srcRow.id)}); return it?.x===${cand.dx} && it?.y===${cand.dy} && it?.rot===${expectRot}; })()`, { timeoutMs: 12000, description: sc.key + ' 真实后端落位' })
      await ctx.sleep(250)
      const after = await load()
      const nowBackups = await backups()
      const item = after.items.find(x => x.id === srcRow.id)
      const changed = after.items.filter(x => { const old = current.items.find(o => o.id === x.id); return !old || old.x !== x.x || old.y !== x.y || old.rot !== x.rot })
      const fresh = nowBackups.filter(b => !previousBackups.some(p => p.id === b.id))
      created.push(...fresh)
      ctx.check(item?.x === cand.dx && item?.y === cand.dy && item?.rot === expectRot, sc.key + ' 后端坐标/朝向应确实写回')
      ctx.check(changed.length === 1 && changed[0].id === srcRow.id, sc.key + ' 只应改一件源物品，不能动其他物品，实际变化 ' + changed.length)
      ctx.check(nowBackups.length === previousBackups.length + 1 && fresh.length === 1, sc.key + ' 应新增恰好一份写前备份')
      const afterDom = await readDom()
      const destShown = afterDom.items.find(it => it.x === cand.dx && it.y === cand.dy && it.sw === cand.dw && it.sh === cand.dh)
      const ghostGone = await ctx.evaluate(`!document.querySelector('.gdrag') && !document.querySelector('.gdrop') && !document.querySelector('.gitem.dragging')`)
      ctx.check(!!destShown && ghostGone, sc.key + ' 落位后页面应重读新位置且幽灵清理干净')
      // The real page clears its 700ms move pulse and finally{saving=false} after reload;
      // do not start the next gesture while that just-completed write is still settling.
      await ctx.waitFor(`!document.querySelector('.gitem.pulse') && !document.querySelector('.gdrag') && !document.querySelector('.gdrop') && !document.querySelector('.gitem.dragging')`, { timeoutMs: 4000, description: sc.key + ' 写后界面空闲' })
      await ctx.sleep(250)
      // A successful write can coincide with the shell's delayed startup notice.
      await dismissAnnouncements()
      movedEvidence.push({ key: sc.key, item: { id: srcRow.id, name: srcRow.name, w: srcRow.w, h: srcRow.h, before: { x: srcRow.x, y: srcRow.y, rot: srcRow.rot }, after: { x: item.x, y: item.y, rot: item.rot } }, target: { x: cand.dx, y: cand.dy, w: cand.dw, h: cand.dh }, ghost: { from, to, mid }, changedCount: changed.length, backupCountBefore: previousBackups.length, backupCountAfter: nowBackups.length, newBackup: fresh[0]?.id, destinationShown: !!destShown, ghostGone })
      await ctx.snapshot(sc.key, movedEvidence[movedEvidence.length - 1])
      await ctx.screenshot(sc.key)
      previousBackups = nowBackups
      current = after
    }

    // The first new backup was taken before the first drag: restoring it must undo the whole batch.
    ctx.check(created.length === scenarios.length, '四个真实拖拽场景都应产生独立写前备份')
    const restoreSource = created[0]
    await ctx.evaluate(invoke('backup_restore', { id, backupId: restoreSource.id }))
    const restored = await load()
    const coords = d => d.items.map(i => [i.id, i.x, i.y, i.rot]).sort().join('|')
    ctx.check(coords(restored) === coords(initial), '用首个写前备份回档后，231 条真实仓库坐标与朝向必须全部还原')

    // A normal page navigation must read restored coordinates from Rust, not leftover page state.
    await ctx.navigate('/stash')
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 6000, description: '重载欢迎层' })
      const vp = await ctx.viewport(); await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* A notice is not guaranteed to be present after every save. */ }
    await ctx.waitFor(`document.querySelectorAll('.gstage .gitem').length === 229 && document.querySelectorAll('.gcell').length === 720`, { timeoutMs: 35000, description: '回档后整页重新加载' })
    await ctx.sleep(1200)
    await dismissAnnouncements()
    const domRestored = await readDom()
    const alignRestored = measureAlignment(domRestored)
    ctx.check(alignRestored.itemCount === 229 && alignRestored.maxDeviationPx <= 1.25, '回档后重载的全部物品仍应贴合底格，最大偏差 ' + alignRestored.maxDeviationPx + 'px')
    const currentBack = await backups()
    const evidence = { id, alignmentInitial: align0, alignmentRestored: alignRestored, initialBackupCount: initialBackups.length, afterBackupCount: currentBack.length, restoreSource, moves: movedEvidence, restoredItemCount: restored.items.length, restoredAllCoordinates: coords(restored) === coords(initial) }
    await ctx.snapshot('stash-real-drag-cycle', evidence)
    await ctx.screenshot('stash-restored')
    return evidence
  }
}
