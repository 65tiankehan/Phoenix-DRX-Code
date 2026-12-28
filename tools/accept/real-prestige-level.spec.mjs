// 专职转生档案页收口验收：quiet 隔离构建、真实 Tauri IPC/WebView2、真实 SPT 5 夹具。
// 用真实指针走草稿、确认、保存、撤销、过期冲突和离页保护；只在隔离夹具外部改写一次以模拟另一程序。
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'

const ROOT = path.resolve('src-tauri/target/quiet-accept/appdata')
const RUNTIME = path.join(ROOT, 'semantics', 'SPT_Runtime')
const PROFILE_ID = '6b238731e798324858b36026'
const PROFILE = path.join(RUNTIME, 'user', 'profiles', `${PROFILE_ID}.json`)
const BACKUPS = path.join(ROOT, 'backups')
const LEVEL_PATH = '/characters/pmc/Info/PrestigeLevel'
const assert = (ok, message) => { if (!ok) throw new Error(`验收断言失败：${message}`) }
const sha256 = (bytes) => crypto.createHash('sha256').update(bytes).digest('hex')
const readProfile = () => fs.readFileSync(PROFILE)
const clone = (value) => JSON.parse(JSON.stringify(value))
const diffPaths = (before, after, at = '', out = []) => {
  if (JSON.stringify(before) === JSON.stringify(after)) return out
  const obj = (v) => v !== null && typeof v === 'object'
  if (!obj(before) || !obj(after) || Array.isArray(before) !== Array.isArray(after)) { out.push({ path: at, before, after }); return out }
  const keys = new Set([...Object.keys(before), ...Object.keys(after)])
  for (const key of keys) {
    if (!(key in before) || !(key in after)) out.push({ path: `${at}/${key}`, before: before[key], after: after[key] })
    else diffPaths(before[key], after[key], `${at}/${key}`, out)
  }
  return out
}
const backups = () => {
  if (!fs.existsSync(BACKUPS)) return []
  const out = []
  const walk = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, e.name)
      if (e.isDirectory()) walk(full)
      else if (e.isFile()) { const bytes = fs.readFileSync(full); out.push({ name: path.relative(BACKUPS, full), size: bytes.length, sha256: sha256(bytes) }) }
    }
  }
  walk(BACKUPS)
  return out.sort((a, b) => a.name.localeCompare(b.name))
}
const added = (before, after) => after.filter((x) => !before.some((y) => y.name === x.name && y.sha256 === x.sha256))
const sameList = (a, b) => JSON.stringify(a) === JSON.stringify(b)

export default {
  name: '专职转生档案页：档内转生等级草稿、确认、真实窄写、自动备份、冲突拒绝、撤销重读与离页保护',
  backend: 'editor-real',
  route: '/prestige',
  timeoutMs: 240000,
  async run(ctx) {
    const checks = []
    const pass = (name, detail = true) => { checks.push({ name, passed: true, detail }); return detail }
    const sleep = (ms) => ctx.sleep(ms)
    const waitFor = (expr, description, timeoutMs = 20000) => ctx.waitFor(expr, { timeoutMs, description })
    await waitFor(`location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`, '真实 Tauri 页面就绪', 30000)
    try {
      await waitFor(`document.body?.innerText?.includes('点击任意处进入')`, '启动公告', 5000)
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* 夹具已标记公告已读 */ }
    await sleep(1400)
    const dismissNotice = async () => {
      // 公告与只读体检可能异步晚到；连续安静一段时间后才算关闭完毕。
      let quiet = 0
      for (let i = 0; i < 24 && quiet < 4; i += 1) {
        const open = await ctx.evaluate(`!!document.querySelector('[role="alertdialog"][aria-modal="true"], [role="dialog"][aria-modal="true"]')`)
        if (!open) { await sleep(300); quiet += 1; continue }
        await ctx.pressKey('escape')
        await sleep(350)
        quiet = 0
      }
      assert(await ctx.evaluate(`!document.querySelector('[role="alertdialog"][aria-modal="true"], [role="dialog"][aria-modal="true"]')`), '原版公告与只读体检均可用 Escape 关闭')
    }
    await dismissNotice()

    const view = () => ctx.evaluate(`(() => {
      const card = document.querySelector('.level-card')
      const page = document.querySelector('.prestige-page')
      const dlg = document.querySelector('[role="alertdialog"]')
      if (!card) return { ready: false, path: location.pathname, title: document.querySelector('h1')?.innerText ?? null }
      const b = [...card.querySelectorAll('.level-stepper .step-btn')]
      return {
        ready: true, path: location.pathname, title: document.querySelector('h1')?.innerText?.replace(/\\s+/g, '') ?? null,
        badge: document.querySelector('.page-head .readonly')?.innerText.trim() ?? null,
        cardTitle: card.querySelector('.level-title')?.innerText.trim() ?? null,
        draft: Number(card.querySelector('.level-value b')?.innerText.trim()),
        of: card.querySelector('.level-of')?.innerText.trim() ?? null,
        disabled: b.map((x) => x.disabled), pipsOn: card.querySelectorAll('.pip.on').length,
        pill: card.querySelector('.level-status > span')?.innerText.trim() ?? null,
        pillClass: card.querySelector('.level-status > span')?.className ?? null,
        save: !!card.querySelector('.level-actions .btn-primary, .btn-primary'),
        undo: !!card.querySelector('.btn-ghost'),
        lead: card.querySelector('.level-lead')?.innerText.trim() ?? null,
        note: card.querySelector('.level-note')?.innerText.trim() ?? null,
        error: card.querySelector('.level-foot[role="alert"]')?.innerText.trim() ?? null,
        dialog: dlg ? { title: dlg.querySelector('h3')?.innerText.trim(), text: dlg.innerText } : null,
        saveDialogOpen: [...document.querySelectorAll('[role="alertdialog"]')].some((x) => x.querySelector('h3')?.innerText.trim() === '只保存档内转生等级？'),
        active: document.activeElement?.innerText?.trim() ?? '',
        nativeDialogs: document.querySelectorAll('dialog').length,
        saveToast: [...document.querySelectorAll('.toast-region *')].map((x) => x.innerText.trim()).filter(Boolean).join(' '),
        pageBusy: page?.getAttribute('aria-busy') ?? null
      }
    })()`)
    const waitState = (draft, cls, description = `草稿 ${draft} / ${cls}`) => waitFor(
      `(() => { const c = document.querySelector('.level-card'); return c?.querySelector('.level-value b')?.innerText.trim() === ${JSON.stringify(String(draft))} && c?.querySelector('.level-status > span')?.classList.contains(${JSON.stringify(cls)}) === true })()`,
      description,
    )
    // 原版只读体检会异步晚到，可能恰好落在一个指针动作之前。只关闭不是本页的弹窗；
    // 本页自己的保存／离页确认框保持打开，由被测按钮正常关闭。
    const clickOwn = async (selector) => {
      for (let i = 0; i < 5; i += 1) {
        const foreign = await ctx.evaluate(`(() => {
          const ds = [...document.querySelectorAll('[role="alertdialog"][aria-modal="true"], [role="dialog"][aria-modal="true"]')]
          const own = ['只保存档内转生等级？', '还有尚未保存的调整']
          const d = ds.find((x) => !own.includes(x.querySelector('h3')?.innerText.trim()))
          return d ? (d.querySelector('h3')?.innerText.trim() || d.innerText.trim().slice(0, 24)) : ''
        })()`)
        if (!foreign) break
        await ctx.pressKey('escape')
        await sleep(400)
      }
      await ctx.click(selector)
    }
    const clickPlus = () => clickOwn('.level-stepper .step-btn:nth-child(3)')
    const clickMinus = () => clickOwn('.level-stepper .step-btn:nth-child(1)')
    const clickSave = () => clickOwn('.level-card .btn.btn-primary')
    const clickUndo = () => clickOwn('.level-card .btn.btn-ghost')
    const readBackend = () => ctx.evaluate(`window.__TAURI_INTERNALS__.invoke('prestige_load')`)
    // 整页重载会重放启动层；启动层退场后原版公告还可能延迟弹出。与 real-fixture-health 相同，
    // 先等它退场、再关公告，之后才发送验收指针，避免把启动层的正确拦截误判成按钮无效。
    const reloadPrestige = async () => {
      await ctx.navigate('/prestige')
      await waitFor(`!document.querySelector('.sp')`, '重载后的原版启动层退场', 15000)
      await sleep(1600)
      await dismissNotice()
      await waitFor(`!document.querySelector('[role="dialog"][aria-modal="true"], [role="alertdialog"][aria-modal="true"]')`, '重载后的公告已关闭')
    }

    // 1. 真实夹具、初始只读态与导航壳
    const raw0 = readProfile()
    const json0 = JSON.parse(raw0.toString('utf8'))
    assert(json0.spt?.version?.startsWith('5.0.0'), '隔离夹具应为 SPT 5.0.0')
    assert(json0.characters?.pmc?.Info?.PrestigeLevel === 0, '夹具初始档内转生等级为 0')
    const overview0 = await readBackend()
    assert(overview0.supported === true && overview0.prestigeLevel === 0 && overview0.prestigeMax === 6, '真实后端读回 0，上限 6')
    const backup0 = backups()
    const files0 = fs.readdirSync(path.dirname(PROFILE)).sort()
    await waitState(0, 'clean', '页面载入真实 0 / 6')
    const v0 = await view()
    assert(v0.path === '/prestige' && v0.title === '转生档案', '原版转生档案整页在正式路由')
    assert(v0.badge === '档案概览' && v0.cardTitle === '档内转生等级', '只读徽标改为档案概览，并出现独立等级卡')
    assert(v0.of === '/ 6' && v0.pipsOn === 0 && v0.disabled.join(',') === 'true,false', '显示 0 / 6，起点禁用减、可用加')
    assert(v0.pill === '已与存档同步' && !v0.save && !v0.undo && v0.nativeDialogs === 0, '初始干净、无保存控件、无原生弹窗')
    assert(v0.note.includes('不执行转生') && v0.note.includes('不发奖励'), '卡片常驻说明编辑边界')
    assert(sameList(files0, fs.readdirSync(path.dirname(PROFILE)).sort()) && readProfile().equals(raw0) && sameList(backup0, backups()), '只读初始不写盘不备份')
    await ctx.screenshot('prestige-01-initial')
    pass('真实 SPT 5 夹具初始为 0/6，档案概览与编辑边界可见，只读无写盘', { title: v0.title, badge: v0.badge, draft: v0.draft, of: v0.of })

    // 2. 真实指针步进上下界和撤销；只改草稿
    for (let i = 1; i <= 6; i += 1) { await clickPlus(); await waitState(i, 'dirty', `加到草稿 ${i}`) }
    const vmax = await view()
    assert(vmax.draft === 6 && vmax.of === '/ 6' && vmax.pipsOn === 6 && vmax.disabled.join(',') === 'false,true', '加到 6 后封顶禁用加')
    assert(vmax.pill === '尚未保存的调整' && vmax.lead.includes('草稿已改为 6') && vmax.save && vmax.undo, '上限草稿明确未保存且可撤销保存')
    assert(readProfile().equals(raw0) && sameList(backup0, backups()), '只点加号绝不写档或增备份')
    await ctx.screenshot('prestige-02-max-draft')
    for (let i = 5; i >= 2; i -= 1) { await clickMinus(); await waitState(i, 'dirty', `减到草稿 ${i}`) }
    const v2 = await view()
    assert(v2.draft === 2 && v2.pill === '尚未保存的调整' && readProfile().equals(raw0), '步进回 2 仍是草稿')
    await pass('加号可到上限 6、减号可回 2，边界禁用，磁盘与备份池未变', { max: vmax.draft, draft: 2 })
    await clickUndo()
    await waitState(0, 'clean', '撤销草稿回已保存 0')
    const vu = await view()
    assert(vu.pipsOn === 0 && !vu.save && !vu.undo && readProfile().equals(raw0), '撤销只还原草稿，不写盘')
    pass('撤销草稿还原 0 并回到已同步')

    // 3. 保存确认框：焦点、Esc 取消、不改任何数据
    await clickPlus(); await waitState(1, 'dirty')
    await clickPlus(); await waitState(2, 'dirty')
    await clickSave()
    await waitFor(`document.querySelector('[role="alertdialog"] h3')?.innerText.trim() === '只保存档内转生等级？'`, '打开保存确认框')
    await waitFor(`document.activeElement?.classList.contains('btn-wide') === true`, '确认按钮接管焦点')
    const confirm = await view()
    const confirmText = confirm.dialog.text.replace(/\s+/g, ' ')
    assert(confirmText.includes('只修改当前存档里 PMC 的档内转生等级标记') && confirmText.includes('不执行转生') && confirmText.includes('不发放奖励') && confirmText.includes('不改写晋升记录') && confirmText.includes('写前自动备份当前存档'), '确认框写清只改 PMC 标记、不转生、不发奖、不改晋升记录、自动备份')
    assert(confirmText.includes('保存为 2'), '确认框展示目标值 2')
    assert(readProfile().equals(raw0) && sameList(backup0, backups()), '确认前未写盘未备份')
    await ctx.screenshot('prestige-03-save-confirm')
    await ctx.pressKey('escape')
    await waitFor(`!document.querySelector('[role="alertdialog"]')`, 'Esc 关闭保存确认')
    const canceled = await view()
    assert(canceled.draft === 2 && canceled.pill === '尚未保存的调整' && readProfile().equals(raw0) && sameList(backup0, backups()), '取消保留草稿，仍不写盘')
    pass('保存先自绘确认，焦点在确认按钮；Esc 只关框保留 2 草稿')

    // 4. 确认保存：真实窄写、写前备份等于原档、唯一业务字段变化（附记重序列化尾差）、回包/复读与持久化
    await clickSave()
    await waitFor(`!!document.querySelector('[role="alertdialog"] .btn-wide')`, '再次打开确认框')
    await clickOwn('[role="alertdialog"] .btn-wide')
    await waitState(2, 'saved', '真实窄写成功回读 2')
    await sleep(350)
    const savedView = await view()
    await ctx.screenshot('prestige-04-saved')
    await ctx.snapshot('prestige-04-saved-observation', savedView)
    assert(savedView.pill === '已保存 · 已自动备份' && savedView.of === '/ 6' && savedView.pipsOn === 2 && !savedView.save && !savedView.undo, '成功回包更新已保存基线，仅剩已备份提示')
    assert(savedView.lead.includes('已保存为 2') && savedView.saveToast.includes('档内转生等级已保存为 2，写前已自动备份') && !savedView.saveDialogOpen, '保存反馈与成功提示真实出现，保存确认框关闭')
    await dismissNotice()
    const raw1 = readProfile()
    const json1 = JSON.parse(raw1.toString('utf8'))
    const changed = diffPaths(json0, json1)
    const levelChange = changed.filter((d) => d.path === LEVEL_PATH)
    // 真实夹具原本由 .NET 写盘；经 serde_json 整档重序列化时，IEEE-754 小数可能只变最后一位。
    // 这不是业务字段改动，但也不隐去：逐条记录差异，只放行同为双精度、相对差 < 1e-14 的数。
    const roundTrip = changed.filter((d) => d.path !== LEVEL_PATH)
    assert(levelChange.length === 1 && levelChange[0].before === 0 && levelChange[0].after === 2, `唯一业务变化应为 PrestigeLevel 0→2，实际=${JSON.stringify(levelChange)}`)
    assert(roundTrip.every((d) => typeof d.before === 'number' && typeof d.after === 'number' && Math.abs(d.before - d.after) <= Math.max(Math.abs(d.before), Math.abs(d.after), 1) * 1e-14), `除档内等级外只允许浮点重序列化尾差，实际=${JSON.stringify(roundTrip)}`)
    assert(json1.characters.pmc.Info.PrestigeLevel === 2 && JSON.stringify(json0.characters.pmc.Prestige) === JSON.stringify(json1.characters.pmc.Prestige), '档内等级 0→2；晋升完成记录对象结构、字符串与整数原样不变')
    assert(json1.spt?.pendingPrestige === undefined ? json0.spt?.pendingPrestige === undefined : JSON.stringify(json1.spt.pendingPrestige) === JSON.stringify(json0.spt.pendingPrestige), '待执行转生不改')
    const backup1 = backups()
    const newBackups = added(backup0, backup1)
    assert(newBackups.length >= 1 && newBackups.every((b) => b.sha256 === sha256(raw0)), '写前新增备份内容逐字节等于原档')
    assert(sameList(files0, fs.readdirSync(path.dirname(PROFILE)).sort()), '原子替换后无遗留临时文件')
    const overview1 = await readBackend()
    assert(overview1.prestigeLevel === 2 && overview1.prestigeMax === 6 && JSON.stringify(overview1.claims) === JSON.stringify(overview0.claims), '真实后端复读为 2/6，晋升记录不变')
    await reloadPrestige()
    await waitState(2, 'clean', '重新载入页面仍读到已保存 2')
    const reloaded = await view()
    assert(reloaded.draft === 2 && reloaded.of === '/ 6' && readProfile().equals(raw1), '重新从磁盘载入确认持久化 2')
    pass('真实确认保存 0→2：唯一业务变化为 PrestigeLevel，其余仅记录到浮点重序列化尾差；写前备份逐字节等于原档，刷新后仍为 2', { levelChange, roundTrip, backupsAdded: newBackups.map((b) => b.name), bytesBefore: raw0.length, bytesAfter: raw1.length })

    // 5. 模拟另一个程序改盘：过期期望必须拒绝、不覆盖不增备份、草稿保留，撤销重读实际值
    const external = clone(json1)
    external.characters.pmc.Info.PrestigeLevel = 4
    const externalBytes = Buffer.from(JSON.stringify(external, null, 2), 'utf8')
    fs.writeFileSync(PROFILE, externalBytes)
    await clickPlus(); await waitState(3, 'dirty', '已保存 2 上改草稿到 3')
    await clickSave()
    await waitFor(`!!document.querySelector('[role="alertdialog"] .btn-wide')`, '打开 2→3 确认框')
    await clickOwn('[role="alertdialog"] .btn-wide')
    await waitFor(`!!document.querySelector('.level-foot[role="alert"]')`, '过期期望被后端拒绝并显示真实错误')
    const failed = await view()
    assert(failed.draft === 3 && failed.error.includes('不一致') && failed.error.includes('未写入'), '失败保留草稿 3，展示冲突未写入原因')
    assert(readProfile().equals(externalBytes) && sameList(backup1, backups()), '冲突拒绝不覆盖外部 4，不多做备份')
    await ctx.screenshot('prestige-05-stale-conflict')
    await clickUndo()
    await waitState(4, 'clean', '失败后撤销重读外部实际值 4')
    const recovered = await view()
    assert(recovered.draft === 4 && recovered.pipsOn === 4 && recovered.error === null && readProfile().equals(externalBytes) && sameList(backup1, backups()), '撤销重新读取实际存档 4，无新写盘')
    pass('另一程序改为 4 后，旧页 2→3 保存被拒：无覆盖、无新增备份、草稿保留；撤销重读到 4', { error: failed.error, recovered: recovered.draft })

    // 6. 离页保护：未保存时拦截真实导航，留下/放弃都符合承诺
    await clickPlus(); await waitState(5, 'dirty', '在已同步 4 上改草稿到 5')
    const leaveHref = await ctx.evaluate(`(() => {
      const v = document.querySelector('nav.dock .nav-viewport')
      if (!v) return null
      const vr = v.getBoundingClientRect()
      const a = [...v.querySelectorAll('a')].find((node) => {
        const href = node.getAttribute('href')
        if (!href || href === '/prestige' || node.classList.contains('on')) return false
        const r = node.getBoundingClientRect()
        return r.width > 0 && r.left >= vr.left + 1 && r.right <= vr.right - 1
      })
      return a?.getAttribute('href') ?? null
    })()`)
    assert(typeof leaveHref === 'string' && leaveHref.startsWith('/'), '底部正式导航存在可见的其他入口')
    const navSelector = `nav.dock .nav-viewport a[href="${leaveHref}"]`
    await clickOwn(navSelector)
    await waitFor(`document.querySelector('[role="alertdialog"] h3')?.innerText.trim() === '还有尚未保存的调整'`, '脏稿离页被自绘确认框拦截')
    const leaving = await view()
    assert(leaving.path === '/prestige' && leaving.draft === 5 && leaving.dialog.text.includes('放弃调整并离开'), '离页框：仍在原页，草稿保留')
    assert(leaving.active === '留在这里' && readProfile().equals(externalBytes) && sameList(backup1, backups()), '焦点在留下，磁盘/备份未变')
    await ctx.screenshot('prestige-06-leave-confirm')
    await ctx.pressKey('escape')
    await waitFor(`!document.querySelector('[role="alertdialog"]')`, 'Esc 留下关闭确认框')
    assert((await view()).draft === 5 && (await view()).pillClass.includes('dirty'), '留下后草稿 5 仍在')
    await clickOwn(navSelector)
    await waitFor(`document.querySelector('[role="alertdialog"] h3')?.innerText.trim() === '还有尚未保存的调整'`, '再次尝试离页仍拦截')
    await clickOwn('[role="alertdialog"] .btn.btn-danger')
    await waitFor(`location.pathname === ${JSON.stringify(leaveHref)}`, '确认放弃后真正切到目标页', 30000)
    await sleep(350)
    assert(readProfile().equals(externalBytes) && sameList(backup1, backups()), '放弃草稿离开不会写档或备份')
    pass('未保存草稿离开被拦，Esc 留下保留 5；再次导航确认放弃后离开，磁盘保持外部 4', { target: leaveHref })
    await reloadPrestige()
    await waitState(4, 'clean', '回到转生页仍读实际 4')
    const finalRaw = readProfile()
    assert(finalRaw.equals(externalBytes) && sameList(backup1, backups()) && sameList(files0, fs.readdirSync(path.dirname(PROFILE)).sort()), '整场结束：磁盘最终为外部 4，备份池只新增原档 0 的那一次备份，无临时残留')
    pass('整场真实编辑器验收结束，最终状态与备份可审计', { finalLevel: 4, backupHashes: backup1.map((b) => b.sha256), initialHash: sha256(raw0) })
    const trace = { checks, initial: { sha256: sha256(raw0), backups: backup0 }, afterSave: { sha256: sha256(raw1), changed, backupsAdded: newBackups }, conflict: { error: failed.error }, final: { sha256: sha256(finalRaw), backups: backup1 } }
    await ctx.snapshot('prestige-trace', trace)
    return trace
  }
}
