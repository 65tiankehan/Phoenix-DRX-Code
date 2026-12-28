// 扩展中心正式验收：专门 Quiet 隔离构建、真实 Tauri IPC、真实 SPT 5.0 夹具。
// UI 操作由 CDP 原生输入完成；磁盘断言只读隔离目录，不调用写入捷径。
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'

const ROOT = path.resolve('src-tauri/target/quiet-accept/appdata')
const PROFILE = path.join(ROOT, 'semantics', 'SPT_Runtime', 'user', 'profiles', '6b238731e798324858b36026.json')
const BACKUPS = path.join(ROOT, 'backups')
const MAX = 2147483647
const NIKITA = '6a4b72f9d3daa2e5f2032bfa'

const assert = (ok, message) => {
  if (!ok) throw new Error(`验收断言失败：${message}`)
}
const sha256 = (bytes) => crypto.createHash('sha256').update(bytes).digest('hex')
const readRaw = () => fs.readFileSync(PROFILE)
const parse = (bytes) => JSON.parse(bytes.toString('utf8'))
const projection = (raw) => ({
  balance: raw.characters?.pmc?.TarCoinBalance,
  purchased: raw.purchasedShopOffers ?? [],
  unlocks: (raw.customisationUnlocks ?? []).map((entry) => ({ id: entry.id, source: entry.source, type: entry.type }))
})
const backupFiles = () => {
  if (!fs.existsSync(BACKUPS)) return []
  const out = []
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name)
      if (entry.isDirectory()) walk(full)
      else if (entry.isFile()) {
        const bytes = fs.readFileSync(full)
        out.push({ name: path.relative(BACKUPS, full), size: bytes.length, sha256: sha256(bytes) })
      }
    }
  }
  walk(BACKUPS)
  return out.sort((a, b) => a.name.localeCompare(b.name))
}
const added = (before, after) => after.filter((item) => !before.includes(item))
const removed = (before, after) => before.filter((item) => !after.includes(item))

export default {
  name: '扩展中心正式验收：浏览、草稿、真实写入、备份、收回与塔币边界',
  backend: 'editor-real',
  route: '/expansions',
  timeoutMs: 240000,
  async run(ctx) {
    const checks = []
    const pass = (name, detail = true) => { checks.push({ name, passed: true, detail }); return detail }
    const invoke = (name, args) =>
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`
    const overview = () => ctx.evaluate(invoke('expansions_load', { locale: 'zh-CN' }))
    const offerOf = (o, id) => o.offers.find((x) => x.id === id)
    const sleep = (ms) => ctx.sleep(ms)
    const cssText = (selector) => ctx.evaluate(
      `document.querySelector(${JSON.stringify(selector)})?.innerText?.trim() ?? null`
    )
    const waitText = (selector, includes, description) => ctx.waitFor(
      `document.querySelector(${JSON.stringify(selector)})?.innerText?.includes(${JSON.stringify(includes)}) === true`,
      { timeoutMs: 20000, description }
    )
    const clickDomText = async (selector, text) => {
      const clicked = await ctx.evaluate(`(() => {
        const el = [...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => node.innerText.trim() === ${JSON.stringify(text)})
        if (!el) return false
        el.click()
        return true
      })()`)
      assert(clicked, `找不到可点击项 ${selector} / ${text}`)
      await sleep(180)
    }
    const view = () => ctx.evaluate(`(() => {
      const cards = [...document.querySelectorAll('.grid > .card')]
      const drawer = document.querySelector('aside.drawer')
      const modal = document.querySelector('.dialog[role="dialog"]')
      const active = document.activeElement
      return {
        href: location.href,
        h1: document.querySelector('h1')?.innerText ?? null,
        title: document.querySelector('.result-title h2')?.innerText ?? null,
        count: document.querySelector('.result-title span')?.innerText ?? null,
        cats: [...document.querySelectorAll('.cats .cat')].map((b) => ({ text: b.innerText.trim(), pressed: b.getAttribute('aria-pressed') })),
        seg: [...document.querySelectorAll('.seg button')].map((b) => ({ text: b.innerText.trim(), pressed: b.getAttribute('aria-pressed') })),
        cards: cards.map((c) => ({
          id: c.id,
          category: c.querySelector('.card-cat')?.innerText ?? null,
          name: c.querySelector('.card-name')?.innerText ?? null,
          badgeClass: c.querySelector('.badge')?.className ?? null,
          badge: c.querySelector('.badge')?.innerText ?? null,
          // 只回传前缀：整页内嵌图可能有数千万字符，不能把 113 份 data URL 全搬回 Node。
          background: (c.querySelector('.thumb')?.style.backgroundImage ?? '').slice(0, 48)
        })),
        empty: document.querySelector('.grid .empty')?.innerText ?? null,
        loading: document.querySelector('.expansion-page')?.getAttribute('aria-busy') ?? null,
        wallet: document.querySelector('.wallet strong')?.innerText ?? null,
        drawerOpen: drawer?.getAttribute('aria-hidden') === 'false',
        drawerTitle: drawer?.querySelector('.drawer-title')?.innerText ?? null,
        ownPill: drawer?.querySelector('.own-pill')?.innerText ?? null,
        draft: [...document.querySelectorAll('.drawer .pieces .switch')].map((b) => ({
          label: b.getAttribute('aria-label'), checked: b.getAttribute('aria-checked'), disabled: b.disabled
        })),
        foot: drawer?.querySelector('.foot-info')?.innerText ?? null,
        saveDraft: !!document.querySelector('#exp-save-draft'),
        revoke: !!document.querySelector('#exp-revoke'),
        readout: drawer?.querySelector('.readout')?.innerText ?? null,
        uncertain: drawer?.querySelector('.uncertain')?.innerText ?? null,
        stashFootDisabled: drawer?.querySelector('.drawer-foot .btn.soft')?.disabled ?? null,
        modal: modal ? { title: modal.querySelector('h2')?.innerText, text: modal.innerText } : null,
        balanceInput: document.querySelector('#exp-balance-input')?.value ?? null,
        activeId: active?.id ?? null,
        activeClass: typeof active?.className === 'string' ? active.className : '',
        nativeControls: document.querySelectorAll('select,input[type=checkbox],input[type=radio],dialog').length,
        bodyText: document.body.innerText
      }
    })()`)

    // 启动：仅进入真实页面，不调用写命令。
    await ctx.waitFor(
      `location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,
      { timeoutMs: 30000, description: '真实 Tauri 页面就绪' }
    )
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 8000 })
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* 夹具已标记看过公告 */ }
    await sleep(1600)
    for (let i = 0; i < 3; i += 1) {
      if (await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"]')`)) {
        await ctx.pressKey('escape')
        await sleep(400)
      }
    }
    await ctx.waitFor(`document.querySelectorAll('.grid > .card').length === 113`, { timeoutMs: 30000, description: '真实扩展目录 113 项载入' })
    await ctx.waitFor(
      `(() => { const b = document.querySelector('.thumb'); return !!b && b.style.backgroundImage.includes('data:image/webp') })()`,
      { timeoutMs: 20000, description: '真实商店艺术图已载入' }
    )
    await sleep(800)

    const initialBytes = readRaw()
    const initialSha = sha256(initialBytes)
    const initialRaw = parse(initialBytes)
    const initialProj = projection(initialRaw)
    const initial = await overview()
    const nikita0 = offerOf(initial, NIKITA)
    assert(initial.supported === true && initial.version.includes('5.0.0'), '只读概览识别为已校准 SPT 5.0.0')
    assert(initial.offers.length === 113 && initial.balance === 467330, '实际夹具包含 113 项且余额为 467,330')
    assert(initial.stashRows === 80 && initial.stashMaxRows === 80, '真实仓库容量为 80/80 行')
    assert(nikita0?.category === 'voice' && nikita0.editable && nikita0.pieces.length === 2, '尼基塔语音包有两项可编辑权益')
    const firstPiece = nikita0.pieces[0]
    const secondPiece = nikita0.pieces[1]
    assert(nikita0.pieces.every((p) => !p.owned && p.editable), '初始两项语音权益均未拥有')
    assert(backupFiles().length === 0, '只读浏览后隔离备份池仍为空')
    const v0 = await view()
    assert(v0.href.endsWith('/expansions') && v0.h1 === '扩展中心', '正式原版壳内展示扩展中心')
    assert(v0.count === '113 项' && v0.cards.length === 113 && v0.title === '全部内容', '全部目录展示 113 项')
    assert(v0.wallet === '467,330', '钱包显示格式化余额')
    assert(v0.cats.map((c) => c.text).join('|') === '全部内容|干员外观|藏身处风格|仓库扩容|语音包', '五个分类入口齐全')
    assert(v0.cats[0].pressed === 'true' && v0.seg[0].pressed === 'true', '默认分类与拥有筛选均为全部')
    assert(v0.cards.slice(0, 6).map((c) => c.category).join('|') === '藏身处风格|藏身处风格|藏身处风格|语音包|语音包|语音包', '全部目录先展示造型与语音')
    assert(v0.cards.slice(0, 6).every((c) => c.background.includes('data:image/webp')), '首屏六张卡片艺术图读取成功')
    assert(v0.nativeControls === 0, '页面没有原生 select/复选框/单选/对话框')
    assert(v0.bodyText.includes('安全写入') && v0.bodyText.includes('扩展中心'), '安全写入提示和正式页头可见')
    await ctx.screenshot('accept-01-catalogue')
    pass('初始目录/真实图片/概览稳定性', { offers: initial.offers.length, version: initial.version })

    // 分类计数、拥有筛选、搜索和空态全部只读。
    const categoryExpect = [
      ['干员外观', '101 项'], ['藏身处风格', '3 项'], ['仓库扩容', '6 项'], ['语音包', '3 项'], ['全部内容', '113 项']
    ]
    for (const [label, count] of categoryExpect) {
      await clickDomText('.cats .cat', label)
      await ctx.waitFor(`document.querySelector('.result-title h2')?.innerText === ${JSON.stringify(label)}`, { description: `分类 ${label}` })
      const v = await view()
      assert(v.count === count && v.cards.length === Number(count.split(' ')[0]), `分类 ${label} 展示 ${count}`)
    }
    await clickDomText('.cats .cat', '干员外观')
    await clickDomText('.seg button', '已拥有')
    assert((await view()).cards.length === 40, '干员外观：已拥有 40 项')
    await clickDomText('.seg button', '未拥有')
    assert((await view()).count === '61 项', '干员外观：未完全拥有 61 项（含部分解锁）')
    await clickDomText('.cats .cat', '藏身处风格')
    assert((await view()).count === '2 项', '藏身处风格：未拥有 2 项')
    await clickDomText('.seg button', '已拥有')
    assert((await view()).count === '1 项', '藏身处风格：已拥有 1 项')
    await clickDomText('.cats .cat', '语音包')
    assert((await view()).count === '0 项' && (await view()).empty.includes('没有符合条件的扩展'), '语音包：已拥有为空有提示')
    await ctx.screenshot('accept-02-empty-filter')
    await clickDomText('.seg button', '未拥有')
    assert((await view()).count === '3 项', '语音包：未拥有 3 项')
    await clickDomText('.cats .cat', '仓库扩容')
    await clickDomText('.seg button', '全部')
    let v = await view()
    assert(v.count === '6 项', '仓库扩容共 6 项')
    const stashOwned = v.cards.filter((c) => c.badgeClass.includes('owned'))
    const stashMissing = v.cards.filter((c) => c.badgeClass.includes('missing'))
    assert(stashOwned.length === 4 && stashOwned.every((c) => c.badge.startsWith('已扩容至')), '四款已购仓库礼包显示实际行数')
    assert(stashMissing.length === 2 && stashMissing.every((c) => c.badge === '未拥有'), '可重复购买但未拥有的扩容包不标为已扩容')
    assert(!v.cards.some((c) => c.badge.includes('已扩至')), '旧原型截断文案不出现在正式页面')
    await clickDomText('.seg button', '已拥有')
    assert((await view()).count === '4 项', '仓库扩容：已拥有 4 项')
    await clickDomText('.seg button', '未拥有')
    assert((await view()).count === '2 项', '仓库扩容：未拥有 2 项')
    await clickDomText('.cats .cat', '全部内容')
    await clickDomText('.seg button', '全部')
    await ctx.typeInto('input[type="text"]', '尼基塔', { clear: true })
    await ctx.waitFor(`document.querySelectorAll('.grid > .card').length === 1`, { description: '搜索尼基塔' })
    v = await view()
    assert(v.cards[0].id === `exp-card-${NIKITA}` && v.count === '1 项', '名称/子权益搜索命中尼基塔语音包')
    await ctx.typeInto('input[type="text"]', '不存在的扩展xyz', { clear: true })
    await ctx.waitFor(`document.querySelectorAll('.grid > .card').length === 0`, { description: '无结果空态' })
    v = await view()
    assert(v.count === '0 项' && v.empty.includes('没有符合条件的扩展') && v.empty.includes('换个分类'), '无结果明确提示而不是空白页')
    await ctx.click('input[type="text"]')
    await ctx.pressKey('a', { modifiers: ['ctrl'] })
    await ctx.pressKey('backspace')
    await ctx.waitFor(`document.querySelectorAll('.grid > .card').length === 113`, { description: '清空搜索恢复目录' })
    assert(sha256(readRaw()) === initialSha && backupFiles().length === 0, '浏览/筛选/搜索全程未写档、未产生备份')
    pass('分类/拥有筛选/搜索/空态与实际计数')

    // 语音包：草稿不落盘，撤销，再部分保存、补齐整套、确认收回。
    await ctx.click(`#exp-card-${NIKITA}`)
    await ctx.waitFor(`document.querySelector('aside.drawer')?.getAttribute('aria-hidden') === 'false'`, { description: '打开尼基塔详情抽屉' })
    await sleep(500)
    v = await view()
    assert(v.drawerTitle === '尼基塔 PMC 语音包' && v.ownPill === '未拥有', '抽屉展示正确商品与拥有状态')
    assert(v.draft.length === 2 && v.draft.every((x) => x.checked === 'false' && x.disabled === false), '两项权益可单独切换且初始关闭')
    assert(!v.saveDraft && !v.revoke && !v.foot.includes('有未保存') && v.foot.includes('尚未改动'), '新开抽屉无伪改动')
    // 真实商店标题和状态要留在可读视野内；长介绍默认三行，完整原文可按需展开。
    const longLayout = () => ctx.evaluate(`(() => {
      const box = (selector) => { const el = document.querySelector(selector); const r = el?.getBoundingClientRect(); return r ? { top: r.top, bottom: r.bottom, right: r.right, height: r.height } : null }
      const body = document.querySelector('.drawer-body')
      const pill = box('.drawer .own-pill')
      const sub = document.querySelector('.drawer .drawer-sub')
      return {
        body: box('.drawer-body'), title: box('.drawer .drawer-title'), pill,
        scrollTop: body.scrollTop, scrollHeight: body.scrollHeight, clientHeight: body.clientHeight,
        subHeight: sub.getBoundingClientRect().height, clamped: getComputedStyle(sub).webkitLineClamp,
        toggle: document.querySelector('.desc-toggle')?.innerText.trim() ?? null,
        expanded: document.querySelector('.desc-toggle')?.getAttribute('aria-expanded') ?? null
      }
    })()`)
    let layout = await longLayout()
    const clampedHeight = layout.subHeight
    assert(layout.title.top >= layout.body.top && layout.pill.top >= layout.body.top && layout.pill.right <= layout.body.right, '详情首屏标题与拥有状态完整可见')
    assert(layout.clamped === '3' && layout.expanded === 'false' && layout.toggle === '展开介绍', '数百字真实介绍默认收为三行')
    await ctx.click('.desc-toggle')
    await sleep(220)
    layout = await longLayout()
    assert(layout.expanded === 'true' && layout.toggle === '收起介绍' && layout.subHeight > clampedHeight * 1.5, '可按需展开完整商品介绍')
    await ctx.click('.desc-toggle')
    await sleep(220)
    layout = await longLayout()
    assert(layout.expanded === 'false' && Math.abs(layout.subHeight - clampedHeight) < 1, '可再次收起介绍并恢复紧凑首屏')
    await ctx.click('.drawer .pieces .piece:nth-child(1) .switch')
    await sleep(180)
    v = await view()
    const firstLabel = v.draft.find((x) => x.checked === 'true')?.label
    const secondLabel = v.draft.find((x) => x.checked === 'false')?.label
    assert(firstLabel === firstPiece.name && secondLabel === secondPiece.name, '两个开关按目录顺序对应两项语音权益')
    assert(v.draft.filter((x) => x.checked === 'true').length === 1, '开关只改变选中的第一项草稿')
    layout = await longLayout()
    assert(layout.scrollTop === 0 && layout.title.top >= layout.body.top && layout.pill.right <= layout.body.right, '切换权益后详情仍保留标题与状态，不被自动滚出')
    const saveLook = await ctx.evaluate(`(() => { const el = document.querySelector('#exp-save-draft'); const s = getComputedStyle(el); const r = el.getBoundingClientRect(); return { width: r.width, height: r.height, fontSize: s.fontSize, paddingLeft: s.paddingLeft, paddingRight: s.paddingRight, background: s.backgroundColor } })()`)
    assert(saveLook.fontSize === '12.5px' && saveLook.paddingLeft === '15px' && saveLook.paddingRight === '15px' && saveLook.width > 80 && saveLook.height === 36 && saveLook.background !== 'rgba(0, 0, 0, 0)', '保存按钮保持自绘底色、字号与点击内边距')
    assert(v.saveDraft && v.revoke === false && v.foot.includes('有未保存') && v.foot.includes('1'), '一份未保存改动显示保存/撤销')
    assert(sha256(readRaw()) === initialSha && backupFiles().length === 0, '草稿切换不写档、不产生备份')
    await ctx.screenshot('accept-03-drawer-draft')
    pass('单权益草稿/未保存提示/零写盘', { firstLabel, secondLabel })
    await ctx.click('.drawer .foot-actions .btn.soft')
    await sleep(220)
    v = await view()
    assert(v.draft.every((x) => x.checked === 'false') && !v.saveDraft && v.foot.includes('尚未改动'), '撤销草稿恢复后端拥有状态')
    assert(sha256(readRaw()) === initialSha && backupFiles().length === 0, '撤销草稿同样不触碰存档')

    await ctx.click('.drawer .pieces .piece:nth-child(1) .switch')
    await sleep(150)
    assert((await view()).saveDraft, '再次选择后出现保存更改')
    await ctx.click('#exp-save-draft')
    await waitText('.drawer .own-pill', '已解锁 1/2', '部分保存后抽屉显示 1/2')
    await ctx.waitFor(`!document.querySelector('#exp-save-draft') && document.querySelectorAll('.drawer .switch[aria-checked="true"]').length === 1`, { description: '保存后重新读取真实权益' })
    const ov1 = await overview()
    const nikita1 = offerOf(ov1, NIKITA)
    let raw = readRaw()
    let p1Bytes = raw
    const p1Sha = sha256(p1Bytes)
    let proj = projection(parse(p1Bytes))
    let b = backupFiles()
    assert(nikita1.owned === false && nikita1.ownedUnits === 1 && nikita1.totalUnits === 2, '后端重新读出部分拥有 1/2')
    assert(nikita1.pieces.filter((p) => p.owned).map((p) => p.id).join('|') === firstPiece.id, '只解锁草稿选中的子权益')
    assert(p1Sha !== initialSha && proj.balance === initialProj.balance, '保存仅修改权益，余额保持不变')
    assert(proj.unlocks.some((x) => x.id === firstPiece.id && x.source === 'unlockedInGame'), '存档新增所选权益的解锁记录')
    const bought1 = added(initialProj.purchased, proj.purchased)
    assert(bought1.length > 0 && removed(initialProj.purchased, proj.purchased).length === 0, '部分解锁只追购买记录，不删除原有记录')
    assert(b.length === 1 && b[0].sha256 === initialSha && b[0].size === initialBytes.length, '首次写入前自动备份完整原件，备份哈希等于初始存档')
    const afterPartial = { sha256: p1Sha, ownedUnits: nikita1.ownedUnits, totalUnits: nikita1.totalUnits, addedPurchased: bought1, addedUnlocks: added(initialProj.unlocks.map((x) => x.id), proj.unlocks.map((x) => x.id)), backups: b }
    await ctx.snapshot('accept-partial-evidence', afterPartial)
    await ctx.screenshot('accept-04-partial-owned')
    pass('部分权益保存/回读/写前备份', afterPartial)

    // 无改动时补全剩余权益只是进入草稿，不写档。
    v = await view()
    assert(v.draft.filter((x) => x.checked === 'true').length === 1 && !v.saveDraft, '保存后草稿来自重新读取的拥有状态')
    const footerButton = await cssText('.drawer .foot-actions .btn.primary')
    assert(footerButton === '补全剩余权益', '部分拥有时主按钮是补全剩余权益')
    await ctx.click('.drawer .foot-actions .btn.primary')
    await sleep(220)
    v = await view()
    assert(v.draft.every((x) => x.checked === 'true') && v.saveDraft && v.foot.includes('有未保存'), '补全动作先成为草稿等待保存')
    assert(sha256(readRaw()) === p1Sha && backupFiles().length === 1, '仅点补全按钮没有直接写盘')
    await ctx.click('#exp-save-draft')
    await ctx.waitFor(`document.querySelector('#exp-revoke') !== null && document.querySelector('.drawer .own-pill')?.innerText === '已拥有'`, { timeoutMs: 20000, description: '补齐后整套已拥有' })
    const ov2 = await overview()
    const nikita2 = offerOf(ov2, NIKITA)
    const p2Bytes = readRaw()
    const p2Sha = sha256(p2Bytes)
    proj = projection(parse(p2Bytes))
    b = backupFiles()
    assert(nikita2.owned === true && nikita2.ownedUnits === 2 && nikita2.pieces.every((p) => p.owned), '补齐后后端确认整套拥有')
    assert(p2Sha !== p1Sha && b.length === 2 && b.some((x) => x.sha256 === p1Sha), '第二次写入前备份的是第一次写入后的完整档')
    assert(proj.balance === initialProj.balance && removed(initialProj.purchased, proj.purchased).length === 0, '补齐不改变余额，不删除旧购买记录')
    assert(proj.unlocks.some((x) => x.id === secondPiece.id), '补齐后第二项解锁记录存在')
    await ctx.screenshot('accept-05-complete-owned')
    pass('补全草稿再保存/整套拥有/第二份备份', { ownedUnits: nikita2.ownedUnits, totalUnits: nikita2.totalUnits, backups: b.map((x) => x.sha256.slice(0, 12)) })

    // 收回必须确认；取消不写盘。
    await ctx.click('#exp-revoke')
    await ctx.waitFor(`!!document.querySelector('#exp-revoke-confirm')`, { description: '收回整套弹出自绘确认对话框' })
    await sleep(250)
    v = await view()
    assert(v.modal?.title === '收回这套内容？' && v.nativeControls === 0, '收回使用项目自绘模态确认')
    await ctx.screenshot('accept-06-revoke-confirm')
    assert(sha256(readRaw()) === p2Sha && backupFiles().length === 2, '仅打开确认框不写盘')
    await ctx.click('#exp-revoke-cancel')
    await ctx.waitFor(`document.querySelector('.modal-layer') === null`, { description: '取消收回关闭确认框' })
    assert(sha256(readRaw()) === p2Sha && backupFiles().length === 2 && (await view()).drawerTitle === '尼基塔 PMC 语音包', '取消收回保留权益与已打开详情')
    await ctx.click('#exp-revoke')
    await ctx.waitFor(`!!document.querySelector('#exp-revoke-confirm')`, { description: '再次打开确认框' })
    await ctx.click('#exp-revoke-confirm')
    await ctx.waitFor(`document.querySelector('.modal-layer') === null && document.querySelector('.drawer .own-pill')?.innerText === '未拥有'`, { timeoutMs: 20000, description: '确认收回后回到未拥有' })
    const ov3 = await overview()
    const nikita3 = offerOf(ov3, NIKITA)
    const p3Bytes = readRaw()
    const p3Sha = sha256(p3Bytes)
    proj = projection(parse(p3Bytes))
    b = backupFiles()
    assert(nikita3.owned === false && nikita3.ownedUnits === 0 && nikita3.pieces.every((p) => !p.owned), '收回后后端确认两项均未拥有')
    assert(b.length === 3 && b.some((x) => x.sha256 === p2Sha), '收回前备份的是补齐后的存档')
    assert(JSON.stringify(proj) === JSON.stringify(initialProj), '收回撤销了本次写入的购买/解锁记录，目录与余额恢复初始语义')
    await ctx.screenshot('accept-07-revoked')
    pass('确认/取消/收回整套与备份链', { backups: b.map((x) => x.sha256.slice(0, 12)), restoredProjection: true })

    // Esc 关抽屉并回焦卡片。
    await ctx.pressKey('escape')
    await ctx.waitFor(`document.querySelector('aside.drawer')?.getAttribute('aria-hidden') === 'true'`, { description: 'Esc 关闭详情抽屉' })
    await sleep(260)
    assert((await view()).activeId === `exp-card-${NIKITA}`, '关闭抽屉后键盘焦点回到原卡片')

    // 余额：快捷增加、保存；超上限输入被钳制；恢复原余额。三次均走真实页面。
    await ctx.click('#exp-wallet-edit')
    await ctx.waitFor(`!!document.querySelector('#exp-balance-input')`, { description: '打开发余额弹窗' })
    await sleep(280)
    v = await view()
    assert(v.modal?.title === '调整塔币余额' && v.balanceInput === '467,330' && v.nativeControls === 0, '余额弹窗使用自绘控件并带千分位初始值')
    assert(v.modal.text.includes('不会发起真实付款'), '余额弹窗说明只改当前存档、不会发起真实付款')
    assert(sha256(readRaw()) === p3Sha && backupFiles().length === 3, '打开余额弹窗不改档')
    // .quick 的子元素依次是说明文字、+1,000、+5,000、+10,000；这里验证第二档按钮。
    await ctx.click('.quick button:nth-child(3)')
    await sleep(180)
    assert((await view()).balanceInput === '472,330', '快捷增加 +5,000 实时计算')
    assert(sha256(readRaw()) === p3Sha && backupFiles().length === 3, '未点保存前快捷增加只是草稿')
    await ctx.screenshot('accept-08-balance-draft')
    await ctx.click('#exp-balance-save')
    await ctx.waitFor(`document.querySelector('.modal-layer') === null && document.querySelector('.wallet strong')?.innerText === '472,330'`, { timeoutMs: 20000, description: '余额 472,330 已保存并刷新' })
    await sleep(250)
    let ovB = await overview()
    let b1Bytes = readRaw()
    const b1Sha = sha256(b1Bytes)
    b = backupFiles()
    assert(ovB.balance === 472330 && projection(parse(b1Bytes)).balance === 472330, '界面、后端回读、磁盘余额一致为 472,330')
    assert(b.length === 4 && b.some((x) => x.sha256 === p3Sha), '首次余额写入前备份上一份收回后的存档')
    assert(JSON.stringify({ ...projection(parse(b1Bytes)), balance: initialProj.balance }) === JSON.stringify(initialProj), '余额写入只改变塔币，不改变购买/解锁记录')
    assert((await view()).activeId === 'exp-wallet-edit', '保存余额后焦点回到编辑余额按钮')
    pass('快捷增加与余额真实写入', { balance: ovB.balance, backupCount: b.length })

    await ctx.click('#exp-wallet-edit')
    await ctx.waitFor(`!!document.querySelector('#exp-balance-input')`, { description: '重新打开余额弹窗' })
    await ctx.typeInto('#exp-balance-input', '99999999999', { clear: true })
    await sleep(200)
    v = await view()
    assert(v.balanceInput === '2,147,483,647', '超长超上限输入被界面钳制到 2,147,483,647 并格式化')
    assert(sha256(readRaw()) === b1Sha && backupFiles().length === 4, '输入越界值不直接写盘')
    await ctx.click('#exp-balance-save')
    await ctx.waitFor(`document.querySelector('.modal-layer') === null && document.querySelector('.wallet strong')?.innerText === '2,147,483,647'`, { timeoutMs: 20000, description: '上限余额保存并刷新' })
    ovB = await overview()
    let b2Bytes = readRaw()
    const b2Sha = sha256(b2Bytes)
    b = backupFiles()
    assert(ovB.balance === MAX && projection(parse(b2Bytes)).balance === MAX, '上限 2,147,483,647 后端与磁盘一致')
    assert(b.length === 5 && b.some((x) => x.sha256 === b1Sha), '上限写入前备份的是 472,330 的存档')
    pass('余额上限钳制与真实写入', { balance: ovB.balance, backupCount: b.length })

    await ctx.click('#exp-wallet-edit')
    await ctx.waitFor(`!!document.querySelector('#exp-balance-input')`, { description: '恢复余额前打开弹窗' })
    await ctx.typeInto('#exp-balance-input', '467330', { clear: true })
    await sleep(200)
    assert((await view()).balanceInput === '467,330', '重新键入余额即时格式化')
    await ctx.click('#exp-balance-save')
    await ctx.waitFor(`document.querySelector('.modal-layer') === null && document.querySelector('.wallet strong')?.innerText === '467,330'`, { timeoutMs: 20000, description: '余额恢复 467,330 并刷新' })
    ovB = await overview()
    const finalBytes = readRaw()
    const finalSha = sha256(finalBytes)
    const finalProj = projection(parse(finalBytes))
    b = backupFiles()
    assert(ovB.balance === 467330 && finalProj.balance === 467330, '恢复后的余额界面、后端与磁盘一致')
    assert(b.length === 6 && b.some((x) => x.sha256 === b2Sha), '恢复写入前备份的是上限余额的存档')
    assert(JSON.stringify(finalProj) === JSON.stringify(initialProj), '全部验收后购买记录、解锁记录与塔币均恢复初始语义')
    assert(JSON.stringify(b.map((x) => x.sha256)) === JSON.stringify([initialSha, p1Sha, p2Sha, p3Sha, b1Sha, b2Sha]), '六份备份按时间顺序分别等于每次写入前的完整档')
    await ctx.screenshot('accept-09-restored')
    pass('塔币恢复原值/全部记录复原/六次写前备份链', { finalBalance: ovB.balance, rawIdenticalToInitial: finalSha === initialSha, backups: b.length })

    const finalView = await view()
    assert(finalView.cards.length === 113 && finalView.wallet === '467,330' && finalView.drawerOpen === false && finalView.modal === null, '结束状态：目录可浏览、余额恢复、无残留遮罩')
    assert(finalView.activeId === 'exp-wallet-edit', '最后一次弹窗关闭后焦点回到触发按钮')
    const summary = {
      passed: true, version: initial.version, checks, hashes: { initialSha, p1Sha, p2Sha, p3Sha, b1Sha, b2Sha, finalSha },
      finalBalance: ovB.balance, backups: b, restoredSemantically: JSON.stringify(finalProj) === JSON.stringify(initialProj)
    }
    await ctx.snapshot('accept-summary', summary)
    return summary
  }
}
