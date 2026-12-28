<script lang="ts">
  // 03 角色页：基本信息 / 成长 / 外观与装备 / 健康状态，按 docs/prototypes/03 稿图逐项落地
  // 26 稿新增填充：成长经验脚注 / 装备速览（实读仓库装备槽）/ Scav 卡账号 ID 与版本
  import { onMount } from 'svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { beforeNavigate, goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { listen } from '@tauri-apps/api/event'
  import { t, type MessageKey } from '$lib/i18n/i18n.svelte'
  import { toast } from '$lib/toast.svelte'
  import {
    phxChar,
    phxProfile,
    phxStash,
    phxScav,
    type PhxCharHealth,
    type PhxCharOptions,
    type PhxCharSide,
    type PhxStashData,
    type PhxScavData,
    phxClothing,
    type PhxClothingData
  } from '$lib/ipc'
  import PhxDropdown from '$lib/components/PhxDropdown.svelte'
  import PhxSegmented from '$lib/components/PhxSegmented.svelte'
  import PhxSwitch from '$lib/components/PhxSwitch.svelte'
  import PhxDialog from '$lib/components/PhxDialog.svelte'
  import { createSerialSaver } from '$lib/serialSave'

  type Mode = 'pmc' | 'scav'
  /** 页内分区：概览 / 形象服装（稿图 31；导航裁决 2026-10-24） */
  type View = 'overview' | 'clothing'

  /** 骨架镜像占位行序号（boot 层内部件用） */
  const skRows = (n: number) => [...Array(n).keys()]

  let currentId = $state('')
  let meta = $state<{
    side: string
    aid: string
    gameVersion: string
    prestigeMax: number
    prestigeRecords: number
    prestigePending: number | null
  } | null>(null)
  let pmc = $state<PhxCharSide | null>(null)
  let scav = $state<PhxCharSide | null>(null)
  let opts = $state<PhxCharOptions | null>(null)
  let mode = $state<Mode>('pmc')
  let saving = $state(false)
  /** 草稿版本只在用户编辑时推进，保存成功后只确认“实际写出的那一版”。 */
  let editRevision = $state(0)
  let savedRevision = $state(0)
  let clothRevision = $state(0)
  let pendingLeave: string | null = null
  let leaving = false
  let clothTask: Promise<boolean> | undefined
  let overviewTask: Promise<boolean> | undefined
  let refreshRequest = 0
  let clothRequest = 0
  /** 服装读取/保存都必须绑定到这份草稿所属的档案，不能跟随全局 current。 */
  let clothProfileId = ''
  /** 「准备转生」确认弹窗开关与进行中标记 */
  let prepOpen = $state(false)
  let prepBusy = $state(false)
  let booting = $state(true)
  // 26 稿装备速览：PMC 走仓库装备槽，Scav 走侦察兵装备槽
  let pmcStash = $state<PhxStashData | null>(null)
  let scavEquip = $state<PhxScavData | null>(null)
  /** 经验输入框显示文本（千分位） */
  let expText = $state('')

  const cur = $derived(mode === 'pmc' ? pmc : scav)
  const overviewDirty = $derived(editRevision !== savedRevision)

  function markEdited(): void {
    editRevision++
  }

  /** 健康九格：稿图顺序（右腿在前） */
  const HEALTH_CELLS: { key: keyof PhxCharHealth }[] = [
    { key: 'head' },
    { key: 'chest' },
    { key: 'stomach' },
    { key: 'rightArm' },
    { key: 'leftArm' },
    { key: 'rightLeg' },
    { key: 'leftLeg' },
    { key: 'hydration' },
    { key: 'energy' }
  ]

  /** 经验换算（参考 CharacterInfo.cs 实证口径）：expStart(level) = prefix(level) */
  function expStart(level: number): number {
    const table = opts?.expTable ?? []
    let acc = 0
    for (let i = 0; i < level && i < table.length; i++) acc += table[i]
    return acc
  }

  /** expEnd(level) = prefix(level) + table[level]；满级取表尾 +100000（对齐参考实现） */
  function expEnd(level: number): number {
    const table = opts?.expTable ?? []
    if (level < table.length) return expStart(level) + table[level]
    return expStart(table.length) + 100000
  }

  /** 最高等级 = 表长 - 1（80 项经验表 → 最高 79 级） */
  const maxLevel = $derived(Math.max(1, (opts?.expTable.length ?? 2) - 1))

  /** 经验 → 等级（循环口径照搬参考实现；载入 0 级由 normalizeSide 归 1） */
  function levelFromExp(exp: number): number {
    const table = opts?.expTable ?? []
    let acc = 0
    let lvl = 0
    for (let i = 0; i < table.length; i++) {
      if (exp < acc) break
      acc += table[i]
      lvl = i
    }
    return lvl
  }

  /** 数值口径统一：非负整数 */
  function snap(n: number): number {
    const v = Math.trunc(Number(n) || 0)
    return Math.min(Number.MAX_SAFE_INTEGER, Math.max(0, v))
  }

  /**
   * 体征口径：保留小数、只挡负数。
   * EFT 的血量是真小数（如 34.649），按整数截断会让每次保存都把玩家血量改小，
   * 所以这里不做 trunc，显示与写回都按原值走。
   */
  function vitalNum(n: number): number {
    const v = Number(n)
    return Number.isFinite(v) ? Math.max(0, v) : 0
  }

  /** 载入侧归一：0 级显示为 1 级（与稿图语义一致） */
  function normalizeSide(s: PhxCharSide): PhxCharSide {
    s.level = Math.max(1, s.level)
    s.experience = Math.max(0, s.experience)
    const h = s.health
    for (const k of Object.keys(h) as (keyof typeof h)[]) {
      h[k].current = vitalNum(h[k].current)
      h[k].maximum = vitalNum(h[k].maximum)
    }
    return s
  }

  function syncExpText(s: PhxCharSide | null): void {
    expText = s ? s.experience.toLocaleString('en-US') : ''
  }

  /** 全量刷新：当前档案 → 全量角色数据 + 选项（服务器经验表 / 语音 / 头型 / 口袋）。 */
  async function refresh(canCommit: () => boolean = () => true, pinnedId?: string): Promise<boolean> {
    if (!canCommit()) return false
    const request = ++refreshRequest
    const canCommitNow = () => request === refreshRequest && canCommit()
    booting = true
    try {
      const id = (pinnedId ?? (await phxProfile.current())) ?? ''
      if (!canCommitNow()) return false
      if (!id) {
        currentId = ''
        meta = null
        pmc = null
        scav = null
        pmcStash = null
        scavEquip = null
        syncExpText(null)
        return true
      }
      const [data, options, stashData, scavData] = await Promise.all([
        phxChar.load(id),
        phxChar.options(),
        // 装备速览数据（26 稿）：仓库装备槽 + Scav 装备槽，随页签取用
        phxStash.load(id),
        phxScav.load(id)
      ])
      if (!canCommitNow()) return false
      // id 与数据在同一次提交里更新，读取期间旧档仍归旧档，不会拿旧数据写进新档。
      currentId = id
      opts = options
      pmcStash = stashData
      scavEquip = scavData
      if (!data) {
        meta = null
        pmc = null
        scav = null
        syncExpText(null)
        return true
      }
      meta = {
        side: data.side,
        aid: data.aid,
        gameVersion: data.gameVersion,
        prestigeMax: data.prestigeMax ?? 0,
        prestigeRecords: data.prestigeRecords ?? 0,
        prestigePending: data.prestigePending ?? null
      }
      pmc = normalizeSide(data.pmc)
      scav = normalizeSide(data.scav)
      syncExpText(cur)
      return true
    } finally {
      if (request === refreshRequest) booting = false
    }
  }

  /**
   * 经验输入：剥离非数字，同步等级（只升不降怪癖不复刻，直接按表换算）。
   * 清空只是替换文本的中间态，不能把经验写成 0；失焦时还原为最后有效值。
   * 回写 DOM 是必要的：例如旧显示就是 "0" 时，仅再次把 expText 设为 "0"
   * 不会让 Svelte 清掉输入框里残留的非数字文本。
   */
  function onExpInput(e: Event): void {
    if (!cur) return
    const input = e.currentTarget as HTMLInputElement
    const raw = input.value
    const digits = raw.replace(/[^\d]/g, '')
    if (!digits) {
      if (raw !== '') input.value = expText
      return
    }
    const exp = snap(Number(digits))
    if (exp !== cur.experience) {
      cur.experience = exp
      cur.level = Math.max(1, levelFromExp(exp))
      markEdited()
    }
    expText = exp.toLocaleString('en-US')
    input.value = expText
  }

  function onExpBlur(e: FocusEvent): void {
    ;(e.currentTarget as HTMLInputElement).value = expText
  }

  /** 等级步进：钳 1..maxLevel，等级变化时把经验推到新区间起点 */
  function onStep(delta: number): void {
    if (!cur) return
    const next = Math.min(maxLevel, Math.max(1, cur.level + delta))
    if (next === cur.level) return
    cur.level = next
    cur.experience = expStart(next)
    syncExpText(cur)
    markEdited()
  }

  /** 转生等级上限：服务端模板读不到（0）时整行不出现，不猜一个上限出来 */
  const prestigeMax = $derived(meta?.prestigeMax ?? 0)

  /** 转生步进：钳 0..上限；Scav 没有转生，只有 PMC 可改 */
  function onPrestigeStep(delta: number): void {
    if (!cur || mode !== 'pmc' || prestigeMax <= 0) return
    const next = Math.min(prestigeMax, Math.max(0, cur.prestige + delta))
    if (next === cur.prestige) return
    cur.prestige = next
    markEdited()
  }

  /** 经验滑条：映射当前等级区间 [expStart, expEnd) */
  function onSlide(e: PointerEvent): void {
    if (!cur) return
    const el = e.currentTarget as HTMLDivElement
    el.setPointerCapture(e.pointerId)
    const rect = el.getBoundingClientRect()
    const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width))
    const start = expStart(cur.level)
    const end = expEnd(cur.level)
    const next = Math.floor(start + ratio * Math.max(1, end - start - 1))
    if (next !== cur.experience) {
      cur.experience = next
      syncExpText(cur)
      markEdited()
    }
  }

  /** 滑条键盘支持：方向键微调，Home/End 到区间两端 */
  function onSlideKey(e: KeyboardEvent): void {
    if (!cur) return
    const start = expStart(cur.level)
    const end = expEnd(cur.level)
    const span = Math.max(1, end - start - 1)
    let ratio = slideRatio
    if (e.key === 'ArrowRight' || e.key === 'ArrowUp') ratio += 0.01
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') ratio -= 0.01
    else if (e.key === 'Home') ratio = 0
    else if (e.key === 'End') ratio = 1
    else return
    e.preventDefault()
    ratio = Math.min(1, Math.max(0, ratio))
    const next = Math.floor(start + ratio * span)
    if (next !== cur.experience) {
      cur.experience = next
      syncExpText(cur)
      markEdited()
    }
  }

  const slideRatio = $derived.by(() => {
    if (!cur) return 0
    const start = expStart(cur.level)
    const end = expEnd(cur.level)
    const span = Math.max(1, end - start - 1)
    return Math.min(1, Math.max(0, (cur.experience - start) / span))
  })

  /** 成长脚注（26 稿）：本级经验区间 + 距下一级差额；满级时整行换「已达最高等级」 */
  const expFoot = $derived.by(() => {
    if (!cur) return null
    return {
      start: expStart(cur.level),
      end: expEnd(cur.level),
      left: Math.max(0, expEnd(cur.level) - cur.experience),
      maxed: cur.level >= maxLevel
    }
  })

  /** 装备速览三格（26 稿）：主武器/护甲/头盔，随 PMC/Scav 页签实读装备槽；空槽显示「未装备」 */
  const EQ_SLOTS = ['FirstPrimaryWeapon', 'ArmorVest', 'Headwear'] as const
  const eqRows = $derived.by(() => {
    const list = mode === 'pmc' ? pmcStash?.equipment : scavEquip?.equipment
    if (!list) return []
    return EQ_SLOTS.map((slot) => ({
      slot,
      name: list.find((e) => e.slot === slot)?.item?.name ?? ''
    }))
  })

  const metaText = $derived.by(() => {
    if (!meta) return t('char.meta.none')
    const v = meta.gameVersion
    return v ? t('char.meta.loaded', { v }) : t('char.meta.loadedPlain')
  })

  function setVital(
    key: keyof PhxCharHealth,
    part: 'current' | 'maximum',
    e: Event
  ): void {
    if (!cur) return
    const input = e.currentTarget as HTMLInputElement
    const raw = input.value
    // 数字框清空/单独负号是键入中间态；不写入 0，失焦恢复最后有效值。
    if (raw.trim() === '' || !Number.isFinite(Number(raw))) return
    const next = Math.min(Number.MAX_SAFE_INTEGER, Math.max(0, Number(raw)))
    if (next !== cur.health[key][part]) {
      cur.health[key][part] = next
      markEdited()
    }
    if (Number(raw) !== next) input.value = String(next)
  }

  function onVitalBlur(key: keyof PhxCharHealth, part: 'current' | 'maximum', e: Event): void {
    if (!cur) return
    ;(e.currentTarget as HTMLInputElement).value = String(cur.health[key][part])
  }

  const voiceOpts = $derived((opts?.voices ?? []).map((o) => ({ value: o.id, label: o.name })))
  const headOpts = $derived((opts?.heads ?? []).map((o) => ({ value: o.id, label: o.name })))
  const pocketOpts = $derived((opts?.pockets ?? []).map((p) => ({ value: p.id, label: p.name })))

  function vitalPct(value: number, max: number): number {
    return max > 0 ? Math.min(100, (value / max) * 100) : 0
  }

  /** 保存修改：写回前主进程强制自动备份（领域铁律）；数值全部强转非负整数 */
  // —— 形象与服装（稿图 31）：owned 集合与 head/voice 本地编辑，保存走 clothing_save（含备份）——
  let view = $state<View>('overview')
  let cloth = $state<PhxClothingData | null>(null)
  let clothOwned = new SvelteSet<string>()
  let clothHead = $state('')
  let clothVoice = $state('')
  let clothLoaded = $state(false)

  const clothDirty = $derived.by(() => {
    if (!cloth) return false
    const sameOwned =
      clothOwned.size === cloth.ownedCount &&
      cloth.suits.every((s) => clothOwned.has(s.suiteId) === s.owned)
    return !sameOwned || clothHead !== cloth.currentHead || clothVoice !== cloth.currentVoice
  })
  const unlockAll = $derived(cloth ? cloth.suits.length > 0 && clothOwned.size === cloth.suits.length : false)
  const hasUnsavedDrafts = $derived(overviewDirty || Boolean(cloth && clothDirty))

  /** 换档读取前清掉旧档服装；读取失败只留下失败态，绝不让旧档选项继续可编辑。 */
  function resetClothing(loadFailed = false): void {
    cloth = null
    clothProfileId = ''
    clothOwned.clear()
    clothHead = ''
    clothVoice = ''
    clothLoaded = loadFailed
  }

  async function refreshClothing(expectedRevision?: number, profileId?: string): Promise<boolean> {
    const request = ++clothRequest
    const pinned = profileId !== undefined
    try {
      const id = profileId ?? (await phxProfile.current()) ?? ''
      if (request !== clothRequest) return false
      if (!id) {
        if (!pinned) resetClothing(true)
        return false
      }
      // 先撤下别的档案的旧基线；不置失败态，加载中显示等待。
      if (clothProfileId !== id) resetClothing(false)
      const d = await phxClothing.load(id)
      if (request !== clothRequest) return false
      if (expectedRevision !== undefined && expectedRevision !== clothRevision) return false
      cloth = d
      clothProfileId = id
      // SvelteSet 原地变更（重赋值会触发 non_reactive_update 与 no-unnecessary-state-wrap 两规打架）
      clothOwned.clear()
      for (const s of d.suits.filter((x) => x.owned)) clothOwned.add(s.suiteId)
      clothHead = d.currentHead
      clothVoice = d.currentVoice
      clothLoaded = true
      return true
    } catch (e) {
      if (request === clothRequest) {
        // 保存后的固定档读回失败要保留仍可重写的草稿；换档读取失败则不能留下旧档编辑面。
        if (!pinned) resetClothing(true)
        toast.error(String(e))
      }
      return false
    }
  }
  function toggleSuit(id: string): void {
    if (clothOwned.has(id)) clothOwned.delete(id)
    else clothOwned.add(id)
    clothRevision++
  }
  function setAllOwned(on: boolean): void {
    clothOwned.clear()
    if (on && cloth) for (const s of cloth.suits) clothOwned.add(s.suiteId)
    clothRevision++
  }
  function saveClothing(): Promise<boolean> {
    const profileId = clothProfileId
    if (!cloth || saving || prepBusy || !profileId) return Promise.resolve(false)
    const target = cloth
    const revision = clothRevision
    const owned = [...clothOwned]
    const head = clothHead
    const voice = clothVoice
    saving = true
    const work = (async (): Promise<boolean> => {
      try {
        await phxClothing.save(owned, head, voice, profileId)
        toast.success(t('cloth.saved'))
        // 保存期间还可能继续改：先把基线推进到实际写出的版本；只有没有
        // 更新编辑时才重新读取服务端，避免旧响应覆盖新草稿。
        target.currentHead = head
        target.currentVoice = voice
        target.ownedCount = owned.length
        for (const suit of target.suits) suit.owned = owned.includes(suit.suiteId)
        if (clothRevision === revision && clothProfileId === profileId) {
          await refreshClothing(revision, profileId)
        }
        return true
      } catch (e) {
        toast.error(String(e))
        return false
      } finally {
        clothTask = undefined
        saving = false
      }
    })()
    clothTask = work
    return work
  }

  /** 保存实际草稿快照；写入成功后只确认该快照，不覆盖期间的新编辑。 */
  async function saveOnce(): Promise<boolean> {
    const id = currentId
    if (!id || !pmc || !scav) return false
    if (editRevision === savedRevision) return true
    const revision = editRevision
    const payload = { pmc: cleanSide(pmc), scav: cleanSide(scav) }
    try {
      await phxChar.save(id, payload)
      savedRevision = revision
    } catch {
      toast.error(t('char.toast.failed'))
      return false
    }
    toast.success(t('char.toast.saved'))
    if (editRevision === revision && currentId === id) {
      try {
        await refresh(() => editRevision === revision && currentId === id, id)
      } catch {
        // 写入已经成功；读回只更新派生信息，不把保存误报为失败。
      }
    }
    // 切阵营会令后端修正失效外观。仅在没有服装草稿时同步新基线，
    // 不能把用户尚未保存的服装选择刷新掉。
    if (!clothDirty) {
      await refreshClothing(clothRevision, clothProfileId || id)
    }
    return true
  }

  const runSerialSave = createSerialSaver(saveOnce)

  async function requestOverviewSave(): Promise<boolean> {
    if (!pmc || !scav || !currentId || clothTask || prepBusy) return false
    saving = true
    const work = runSerialSave()
    overviewTask = work
    return work.finally(() => {
      if (overviewTask === work) overviewTask = undefined
      if (runSerialSave.idle()) saving = false
    })
  }

  async function onSave(): Promise<void> {
    if (!pmc || !scav || saving || prepBusy || booting) return
    await requestOverviewSave()
  }

  /** 写回前的清洗：等级至少 1、经验取整、体征保留小数（不截断，否则每次保存都掉血） */
  function cleanSide(s: PhxCharSide): PhxCharSide {
    const h = { ...s.health }
    for (const k of Object.keys(h) as (keyof typeof h)[]) {
      h[k] = { current: vitalNum(h[k].current), maximum: vitalNum(h[k].maximum) }
    }
    return {
      ...s,
      level: Math.max(1, snap(s.level)),
      experience: snap(s.experience),
      health: h
    }
  }

  /**
   * 准备转生：先保存当前编辑（拿准当前转生等级），再写 `spt.pendingPrestige`。
   * 真正的清档 / 技能转移 / 奖励发放由服务器在玩家进游戏「重置角色」时执行 —— 编辑器只写标记。
   */
  async function onPreparePrestige(): Promise<void> {
    if (!pmc || !scav || prepBusy || saving || !currentId) return
    const id = currentId
    const revision = editRevision
    prepBusy = true
    try {
      await phxChar.save(id, { pmc: cleanSide(pmc), scav: cleanSide(scav) })
      savedRevision = revision
      const res = await phxChar.prestigePrepare(id, pmc.prestige + 1)
      toast.success(t('char.prestige.prepared', { n: res.level }))
      if (editRevision === revision && currentId === id) {
        await refresh(() => editRevision === revision && currentId === id, id)
      } else if (meta) meta.prestigePending = res.level
    } catch (e) {
      toast.error(String(e))
    } finally {
      prepBusy = false
      prepOpen = false
    }
  }

  /** 取消已准备的转生 */
  async function onCancelPrestige(): Promise<void> {
    if (prepBusy || saving || !currentId) return
    const id = currentId
    const revision = editRevision
    prepBusy = true
    try {
      await phxChar.prestigeCancel(id)
      toast.success(t('char.prestige.cancelled'))
      if (editRevision === revision && !overviewDirty && currentId === id) {
        await refresh(() => editRevision === revision && currentId === id, id)
      } else if (meta) meta.prestigePending = null
    } catch (e) {
      toast.error(String(e))
    } finally {
      prepBusy = false
    }
  }

  /** 离页前把两类草稿都写出；有一笔明确失败就留下并阻止离页。 */
  async function flushDrafts(): Promise<boolean> {
    if (clothTask) await clothTask
    if (overviewDirty || overviewTask) {
      if (clothTask) await clothTask
      if (!(await requestOverviewSave())) return false
    }
    if (cloth && clothDirty) {
      if (!(await saveClothing())) return false
    }
    return !overviewDirty && !clothTask && !(cloth && clothDirty)
  }

  async function leaveAfterFlush(): Promise<void> {
    const target = pendingLeave
    if (!target) return
    try {
      if (!(await flushDrafts())) return
      leaving = true
      await goto(resolve(target as '/'))
    } finally {
      leaving = false
      pendingLeave = null
    }
  }

  beforeNavigate(({ to, cancel, willUnload }) => {
    if (willUnload || !to || leaving || (!hasUnsavedDrafts && !overviewTask && !clothTask)) return
    cancel()
    if (pendingLeave) return
    pendingLeave = `${to.url.pathname}${to.url.search}${to.url.hash}`
    void leaveAfterFlush()
  })

  function onBeforeUnload(e: BeforeUnloadEvent): void {
    if (!hasUnsavedDrafts && !overviewTask && !clothTask) return
    e.preventDefault()
    e.returnValue = ''
  }

  async function onProfileSwitched(): Promise<void> {
    if (!(await flushDrafts())) return
    await refresh()
    await refreshClothing()
  }

  onMount(() => {
    void refresh()
    void refreshClothing()
    // 托盘「切换存档」后刷新角色页（Rust 侧 emit；本页卸载时退订）
    const off = listen('tray:profile-switched', () => void onProfileSwitched())
    return () => {
      void off.then((unlisten) => unlisten())
      // 异步路由切换通常先经过 beforeNavigate；这里兜住由父级直接卸载的情况。
      void flushDrafts()
    }
  })
</script>

<svelte:window onbeforeunload={onBeforeUnload} />

<div class="page" inert={booting}>
  <svg class="sprite" width="0" height="0" aria-hidden="true"><defs>
    <symbol id="ci-user" viewBox="0 0 24 24"><circle cx="12" cy="8" r="3.4"/><path d="M5 20c1.4-3.6 4-5.2 7-5.2s5.6 1.6 7 5.2"/></symbol>
    <symbol id="ci-spark" viewBox="0 0 24 24"><path d="M12 3.2l2.2 6.4 6.4 2.2-6.4 2.2L12 20.4l-2.2-6.4-6.4-2.2 6.4-2.2z"/></symbol>
    <symbol id="ci-fork" viewBox="0 0 24 24"><circle cx="12" cy="12" r="2.2"/><path d="M12 4v4.2M12 15.8V20M4 12h4.2M15.8 12H20"/><circle cx="12" cy="12" r="7.8"/></symbol>
    <symbol id="ci-heart" viewBox="0 0 24 24"><path d="M12 20s-7.6-4.4-7.6-10A4.2 4.2 0 0 1 12 7.5 4.2 4.2 0 0 1 19.6 10c0 5.6-7.6 10-7.6 10z"/><path d="M7.8 12h2.1l1.2-2.2 1.9 4.3 1.2-2.1h2.1"/></symbol>
    <symbol id="ci-layers" viewBox="0 0 24 24"><path d="M12 3.5l9 4.7-9 4.7-9-4.7z"/><path d="M3 12l9 4.7 9-4.7M3 15.8l9 4.7 9-4.7"/></symbol>
    <symbol id="ci-pencil" viewBox="0 0 24 24"><path d="M4 20h4l11-11-4-4L4 16zM13.5 6.5l4 4"/></symbol>
    <symbol id="ci-check" viewBox="0 0 24 24"><path d="M5 12.5l4.2 4L19 6.8"/></symbol>
    <symbol id="ci-chev" viewBox="0 0 24 24"><path d="M6 9l6 6 6-6"/></symbol>
    <symbol id="ci-gun" viewBox="0 0 24 24"><path d="M3 8h17v4h-7l-1 3H9l1-3H7l-2 1H3z"/><path d="M11 12v3M6 12l-1 4"/></symbol>
    <symbol id="ci-vest" viewBox="0 0 24 24"><path d="M8 3.5h8l2 4v12H6v-12z"/><path d="M8 3.5l4 3 4-3M6 11h12M10 14h4"/></symbol>
    <symbol id="ci-helmet" viewBox="0 0 24 24"><path d="M4 14a8 8 0 0116 0v3H4z"/><path d="M7 14h10M8 17v3M16 17v3"/></symbol>
  </defs></svg>

  <header class="head">
    <div class="head-copy">
      <div class="eyebrow"><i></i>{t('char.brief.kicker')}<span> · OPERATOR DOSSIER</span></div>
      <h1>{#if cur && cur.nickname}{cur.nickname}{/if}<em>{t('char.brief.tagline')}</em></h1>
      <div class="sub">{metaText}<span class="sub-dot">·</span>{t('char.brief.lead')}</div>
    </div>
    <div class="head-actions">
      <PhxSegmented
        size="md"
        role="tablist"
        ariaLabel={t('char.view.aria')}
        bind:value={view}
        options={[
          { value: 'overview', label: t('char.view.overview') },
          { value: 'clothing', label: t('char.view.clothing') }
        ]}
      />
      {#if view === 'overview'}
        <PhxSegmented
          size="md"
          role="tablist"
          ariaLabel={t('char.mode.aria')}
          bind:value={mode}
          onchange={() => syncExpText(cur)}
          options={[
            { value: 'pmc', label: t('char.mode.pmc') },
            { value: 'scav', label: t('char.mode.scav') }
          ]}
        />
      {/if}
      {#if view === 'clothing'}
        <button type="button" class="btn primary" disabled={!cloth || saving || prepBusy || booting || !clothDirty} onclick={() => void saveClothing()}>
          <svg class="ico ico-sm"><use href="#ci-check"/></svg>{t('char.act.save')}
        </button>
      {:else}
        <button type="button" class="btn primary" disabled={!cur || saving || prepBusy || booting} onclick={() => void onSave()}>
          <svg class="ico ico-sm"><use href="#ci-check"/></svg>{t('char.act.save')}
        </button>
      {/if}
    </div>
  </header>

  {#if view === 'clothing'}
    <!-- ===== 形象与服装（稿图 31）：保留原有真实读取、勾选、解锁与保存链 ===== -->
    <div class="cloth-scroll">
      {#if cloth}
        <div class="cloth-wrap phx-fade-in">
          <div class="cloth-look">
            <div class="cloth-avatar">P</div>
            <div class="cloth-look-meta">
              <div class="cloth-look-name">{(cloth.heads.find((h) => h.id === clothHead)?.name ?? clothHead) || t('cloth.look.unset')}</div>
              <div class="cloth-look-sub">
                {t('cloth.look.sub', {
                  head: cloth.heads.find((h) => h.id === clothHead)?.name ?? clothHead,
                  voice: cloth.voices.find((v) => v.id === clothVoice)?.name ?? clothVoice
                })}
              </div>
            </div>
            <div class="cloth-look-dd">
              <span class="cloth-dd-l">{t('cloth.head')}</span>
              <PhxDropdown value={clothHead} options={cloth.heads.map((h) => ({ value: h.id, label: h.name }))} onchange={(v) => { clothHead = v; clothRevision++ }} />
              <span class="cloth-dd-l">{t('cloth.voice')}</span>
              <PhxDropdown value={clothVoice} options={cloth.voices.map((v) => ({ value: v.id, label: v.name }))} onchange={(v) => { clothVoice = v; clothRevision++ }} />
            </div>
          </div>
          <div class="cloth-sec-h">
            <span>{t('cloth.suits', { owned: clothOwned.size, total: cloth.suits.length })}</span>
            <span class="cloth-all">{t('cloth.unlockAll')}<PhxSwitch checked={unlockAll} label={t('cloth.unlockAll')} onchange={setAllOwned} /></span>
          </div>
          {#if cloth.suits.length === 0}
            <div class="cloth-empty">{t('cloth.empty')}</div>
          {:else}
            <div class="cloth-grid">
              {#each cloth.suits as suit (suit.suiteId)}
                <div class="cloth-card" class:owned={clothOwned.has(suit.suiteId)}>
                  <div class="cloth-thumb">
                    <svg viewBox="0 0 96 96" fill="none"><path class="art-body" d="M30 24 Q36 14 48 14 Q60 14 66 24 L74 36 L64 40 L64 82 Q48 88 32 82 L32 40 L22 36 Z"/><path class="art-line" d="M48 20 L48 82"/></svg>
                    <span class="cloth-st" class:on={clothOwned.has(suit.suiteId)}>{clothOwned.has(suit.suiteId) ? t('cloth.state.owned') : t('cloth.state.locked')}</span>
                  </div>
                  <div class="cloth-card-body">
                    <div class="cloth-n">{suit.name}</div>
                    <button class="cloth-btn" type="button" onclick={() => toggleSuit(suit.suiteId)}>{clothOwned.has(suit.suiteId) ? t('cloth.act.lock') : t('cloth.act.unlock')}</button>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        </div>
      {:else if clothLoaded}
        <div class="cloth-empty">{t('cloth.loadFail')}</div>
      {:else}
        <div class="cloth-empty">{t('cloth.loading')}</div>
      {/if}
    </div>
  {:else}
    <div class="overview">
      {#if booting}
        <div class="boot phx-boot" class:gone={!booting} aria-hidden="true">
          <div class="boot-grid">
            <div class="sk-card identity"><i class="phx-sk" style="width:44%;height:22px"></i><div class="sk-circle phx-sk"></div><i class="phx-sk slim" style="width:65%"></i><i class="phx-sk slim" style="width:82%"></i></div>
            <div class="sk-card grow"><i class="phx-sk" style="width:30%;height:22px"></i><div class="sk-big phx-sk"></div><div class="sk-lines"><i class="phx-sk slim"></i><i class="phx-sk" style="height:8px"></i><i class="phx-sk slim" style="width:62%"></i></div></div>
            <div class="sk-card"><i class="phx-sk" style="width:38%;height:22px"></i><i class="phx-sk" style="width:43%;height:42px"></i><i class="phx-sk slim"></i><i class="phx-sk slim" style="width:74%"></i></div>
            <div class="sk-card wide"><i class="phx-sk" style="width:24%;height:22px"></i>{#each skRows(3) as r (r)}<div class="sk-hrow"><i class="phx-sk slim"></i><i class="phx-sk" style="height:5px"></i><i class="phx-sk" style="height:5px"></i><i class="phx-sk" style="height:5px"></i></div>{/each}</div>
            <div class="sk-card full"><i class="phx-sk" style="width:20%;height:22px"></i><div class="sk-gear"><i class="phx-sk slim"></i><i class="phx-sk slim"></i><i class="phx-sk slim"></i></div></div>
          </div>
        </div>
      {/if}

      {#if cur}
        <div class="dash phx-fade-in" class:scav={mode === 'scav'}>
          <!-- 01 基本信息：暖金身份卡 -->
          <section class="panel card identity" data-mark={(cur.nickname.trim().charAt(0) || 'P').toUpperCase()}>
            <div class="card-head">
              <div class="card-title"><span class="title-ic tint-violet"><svg class="ico ico-lg"><use href="#ci-user"/></svg></span><h2>{t('char.panel.basic')}</h2></div>
              <span class="meta">{t('char.panel.basicNote')}</span>
            </div>
            <div class="id-main">
              <div class="medallion" aria-hidden="true"><b>{(cur.nickname.trim().charAt(0) || 'P').toUpperCase()}</b></div>
              <div class="id-name">
                <small>{t('char.brief.current')}</small>
                <div class="name-edit">
                  <input class="name-input" type="text" value={cur.nickname} aria-label={t('char.f.nickname')} oninput={(e) => { if (cur && cur.nickname !== e.currentTarget.value) { cur.nickname = e.currentTarget.value; markEdited() } }} />
                  <span class="edit-ic" aria-hidden="true"><svg class="ico ico-sm"><use href="#ci-pencil"/></svg></span>
                </div>
                {#if mode === 'pmc'}
                  <div class="faction">
                    <PhxSegmented size="md" role="radiogroup" ariaLabel={t('char.f.side')} value={cur.side} onchange={(v) => { if (cur && cur.side !== v) { cur.side = v; markEdited() } }} options={[{ value: 'Bear', label: 'BEAR' }, { value: 'Usec', label: 'USEC' }]} />
                  </div>
                {/if}
              </div>
            </div>
            <div class="id-fields">
              <div class="id-row"><span class="k">{t('char.f.aid')}</span><span class="v">{meta?.aid ?? '—'}</span><span class="tag">{t('char.ro')}</span></div>
              <div class="id-row"><span class="k">{t('char.f.version')}</span><span class="v">{meta?.gameVersion ?? '—'}</span><span class="tag">{t('char.ro')}</span></div>
            </div>
          </section>

          <!-- 02 成长：等级主视觉与可编辑经验仪表 -->
          <section class="panel card growth" data-level={cur.level}>
            <div class="card-head">
              <div class="card-title"><span class="title-ic tint-gold"><svg class="ico ico-lg"><use href="#ci-spark"/></svg></span><h2>{t('char.panel.growth')}</h2></div>
              <span class="meta">{t('char.panel.growthNote')}</span>
            </div>
            <div class="grow-body">
              <div class="level-wrap">
                <button type="button" class="step" aria-label="-1" onclick={() => onStep(-1)}>−</button>
                <div class="level-emblem">
                  <small>{t('char.brief.levelNow')}</small>
                  <div class="level-big"><b>{cur.level}</b><span>/ {maxLevel}</span></div>
                  <span class="level-range">1 – {maxLevel}</span>
                </div>
                <button type="button" class="step" aria-label="+1" onclick={() => onStep(1)}>+</button>
              </div>
              <div class="level-divider" aria-hidden="true"></div>
              <div class="exp-zone">
                <div class="exp-top">
                  <span class="exp-label">{t('char.f.exp')}</span>
                  <span class="exp-input"><svg class="ico ico-sm"><use href="#ci-pencil"/></svg><input type="text" inputmode="numeric" aria-label={t('char.f.exp')} value={expText} oninput={onExpInput} onblur={onExpBlur} /></span>
                </div>
                <div class="exp-rail">
                  <div class="exp-track">
                    <i class="exp-fill" style={`width:${slideRatio * 100}%`}></i>
                    <i class="exp-thumb" style={`left:${slideRatio * 100}%`}></i>
                  </div>
                </div>
                <div
                  class="slider-hit"
                  role="slider"
                  tabindex="0"
                  aria-label={t('char.f.exp')}
                  aria-valuemin={expStart(cur.level)}
                  aria-valuemax={expEnd(cur.level)}
                  aria-valuenow={cur.experience}
                  onpointerdown={onSlide}
                  onkeydown={onSlideKey}
                ></div>
                {#if expFoot}
                  <div class="exp-foot">
                    {#if expFoot.maxed}
                      <span class="foot-range">{t('char.exp.maxed')}</span>
                    {:else}
                      <span class="foot-range">{t('char.exp.range', { range: `${expFoot.start.toLocaleString('en-US')} – ${expFoot.end.toLocaleString('en-US')}` })}</span>
                      <span class="left">{t('char.exp.left', { n: expFoot.left.toLocaleString('en-US') })}</span>
                    {/if}
                  </div>
                {/if}
                <div class="hint"><svg class="ico ico-sm"><use href="#ci-spark"/></svg>{t('char.exp.hint')}</div>
              </div>
            </div>
          </section>

          {#if mode === 'pmc' && prestigeMax > 0}
            <!-- 03 转生印记：只改档内标记；真正转生由服务器执行 -->
            <section class="panel card prestige">
              <div class="card-head">
                <div class="card-title"><span class="title-ic tint-violet"><svg class="ico ico-lg"><use href="#ci-fork"/></svg></span><h2>{t('char.f.prestige')}</h2></div>
                <span class="meta">{t('char.mode.pmc')}</span>
              </div>
              <div class="pr-top">
                <div class="pr-score"><b>{cur.prestige}</b><span>/ {prestigeMax}</span></div>
                <div class="pr-ctrl">
                  <button type="button" class="step" aria-label="-1" onclick={() => onPrestigeStep(-1)}>−</button>
                  <button type="button" class="step" aria-label="+1" onclick={() => onPrestigeStep(1)}>+</button>
                </div>
              </div>
              <div class="pips" aria-hidden="true">{#each skRows(prestigeMax) as i (i)}<i class:on={i < cur.prestige}></i>{/each}</div>
              <p class="pr-note">{t('char.prestige.hint', { n: meta?.prestigeRecords ?? 0 })}</p>
              <div class="pr-bottom">
                {#if meta?.prestigePending}
                  <span class="prep-badge">{t('char.prestige.pendingBadge', { n: meta.prestigePending })}</span>
                  <div class="hint strong">{t('char.prestige.pendingHint')}</div>
                  <button type="button" class="prep-btn ghost" disabled={prepBusy || saving} onclick={onCancelPrestige}>{t('char.prestige.cancelBtn')}</button>
                {:else if cur.prestige < prestigeMax}
                  <button type="button" class="prep-btn" disabled={prepBusy || saving || booting} onclick={() => (prepOpen = true)}>
                    <svg class="ico ico-sm"><use href="#ci-fork"/></svg>{t('char.prestige.prepareBtn', { n: cur.prestige + 1 })}
                  </button>
                {:else}
                  <div class="hint strong">{t('char.prestige.atTop')}</div>
                {/if}
              </div>
            </section>
          {/if}

          <!-- 04 健康：九项指标，当前/最大仍可直接编辑 -->
          <section class="panel card health" class:wide={!(mode === 'pmc' && prestigeMax > 0)}>
            <div class="card-head">
              <div class="card-title"><span class="title-ic tint-green"><svg class="ico ico-lg"><use href="#ci-heart"/></svg></span><h2>{t('char.panel.health')}</h2></div>
              <span class="meta"><i></i>{t('char.panel.healthNote')}</span>
            </div>
            <div class="hgrid">
              {#each HEALTH_CELLS as cell (cell.key)}
                {@const v = cur.health[cell.key]}
                <div class="hcell" class:hydra={cell.key === 'hydration'} class:energy={cell.key === 'energy'}>
                  <div class="hn"><i></i>{t(`char.health.${cell.key}` as MessageKey)}</div>
                  <span class="hp">
                    <input type="number" step="any" min="0" aria-label={`${t(`char.health.${cell.key}` as MessageKey)} ${t('char.panel.healthNote')}`} value={v.current} oninput={(e) => setVital(cell.key, 'current', e)} onblur={(e) => onVitalBlur(cell.key, 'current', e)} />
                    <span class="sep">/</span>
                    <input type="number" step="any" min="0" value={v.maximum} oninput={(e) => setVital(cell.key, 'maximum', e)} onblur={(e) => onVitalBlur(cell.key, 'maximum', e)} />
                  </span>
                  <div class="bar"><div class="bfill" style={`width:${vitalPct(v.current, v.maximum)}%`}></div></div>
                </div>
              {/each}
            </div>
          </section>

          <!-- 05 外观与装备：三组真实下拉 + 实读装备槽 -->
          <section class="panel card gear">
            <div class="card-head">
              <div class="card-title"><span class="title-ic tint-violet"><svg class="ico ico-lg"><use href="#ci-layers"/></svg></span><h2>{t('char.panel.gear')}</h2></div>
              <span class="meta">{t('char.panel.gearNote')}</span>
            </div>
            <div class="gear-body" class:no-eq={eqRows.length === 0}>
              <div class="opts">
                <div class="opt-row"><span class="k">{t('char.f.voice')}</span><span class="fsel"><PhxDropdown value={cur.voice} options={voiceOpts} onchange={(v) => { if (cur.voice !== v) { cur.voice = v; markEdited() } }} /></span></div>
                <div class="opt-row"><span class="k">{t('char.f.head')}</span><span class="fsel"><PhxDropdown value={cur.head} options={headOpts} onchange={(v) => { if (cur.head !== v) { cur.head = v; markEdited() } }} /></span></div>
                <div class="opt-row"><span class="k">{t('char.f.pocket')}</span><span class="fsel"><PhxDropdown value={cur.pocketsTpl} options={pocketOpts} onchange={(v) => { if (cur.pocketsTpl !== v) { cur.pocketsTpl = v; markEdited() } }} /></span></div>
              </div>
              {#if eqRows.length > 0}
                <div class="vdivider" aria-hidden="true"></div>
                <div class="equip">
                  <div class="equip-head"><span>{t('char.eq.title')}</span><button type="button" class="go" onclick={() => goto(resolve('/stash'))}>{t('char.eq.gostash')} ›</button></div>
                  <div class="slots">
                    {#each eqRows as eq (eq.slot)}
                      <div class="slot">
                        <span class="slot-ic"><svg class="ico ico-lg"><use href={eq.slot === 'FirstPrimaryWeapon' ? '#ci-gun' : eq.slot === 'ArmorVest' ? '#ci-vest' : '#ci-helmet'}/></svg></span>
                        <div class="slot-copy"><small>{t(`stash.slot.${eq.slot}` as MessageKey)}</small><b>{eq.name || t('char.eq.empty')}</b></div>
                      </div>
                    {/each}
                  </div>
                </div>
              {/if}
            </div>
          </section>
        </div>
      {:else if !booting}
        <div class="empty">{t('char.empty.none')}</div>
      {/if}
    </div>
  {/if}
</div>

<PhxDialog
  bind:open={prepOpen}
  heading={t('char.prestige.dlgHead', { n: (cur?.prestige ?? 0) + 1 })}
  text={t('char.prestige.dlgText')}
  confirmText={t('char.prestige.dlgOk')}
  cancelText={t('dlg.cancel')}
  danger
  onconfirm={onPreparePrestige}
/>

<style>
  /* 稿图 38「行动者档案」：暖金身份、紫色转生、绿色生命体征。只消费全局 --phx-* token。 */
  .page {
    position: relative;
    z-index: 1;
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 8px 24px 86px;
    overflow-x: hidden;
    overflow-y: auto;
    scrollbar-width: thin;
    scrollbar-color: var(--phx-sep-strong) transparent;
  }
  .sprite { position: absolute; width: 0; height: 0; overflow: hidden; }
  .ico { width: 15px; height: 15px; fill: none; stroke: currentColor; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; flex: none; }
  .ico-sm { width: 13px; height: 13px; }
  .ico-lg { width: 17px; height: 17px; }

  /* ---------- 页首：标题在左，原功能（视图、PMC/Scav、保存）在右 ---------- */
  .head { flex: none; display: flex; align-items: flex-end; justify-content: space-between; gap: 18px; padding: 0 2px; }
  .head-copy { min-width: 0; }
  .eyebrow { display: flex; align-items: center; gap: 8px; color: var(--phx-orange); font-size: 9.5px; font-weight: 750; letter-spacing: .19em; line-height: 1.2; }
  .eyebrow i { width: 18px; height: 1px; background: var(--phx-orange); opacity: .7; }
  .eyebrow span { color: var(--phx-text-3); font-weight: 650; }
  h1 { margin: 3px 0 0; font-size: 28px; line-height: 1.12; letter-spacing: -.6px; font-weight: 730; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  h1 em { font-family: Georgia, "Times New Roman", serif; font-weight: 400; font-style: italic; font-size: 32px; letter-spacing: -.4px; color: var(--phx-accent); margin-left: 5px; text-shadow: 0 0 24px color-mix(in srgb, var(--phx-accent) 24%, transparent); }
  .sub { margin: 5px 0 0; color: var(--phx-text-2); font-size: 11.5px; letter-spacing: .12px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sub-dot { margin: 0 7px; color: var(--phx-text-3); }
  .head-actions { flex: none; display: flex; align-items: center; gap: 7px; padding-bottom: 3px; }
  .head-actions :global(.seg) { background: var(--phx-fill-tertiary); box-shadow: inset 0 0 0 1px var(--phx-sep); border-radius: 9px; }
  .head-actions :global(.seg button) { font-size: 11px; padding-left: 12px; padding-right: 12px; }
  .head-actions :global(.seg.md .ind) { background: color-mix(in srgb, var(--phx-fill-quaternary) 90%, var(--phx-accent) 10%); }
  .btn { height: 34px; padding: 0 13px; border-radius: 9px; display: inline-flex; align-items: center; justify-content: center; gap: 6px; border: 1px solid transparent; font: 650 11.5px/1 var(--phx-font-sans); cursor: pointer; transition: filter var(--phx-dur-fast) var(--phx-ease-out), opacity var(--phx-dur-fast) var(--phx-ease-out); }
  .btn.primary { color: var(--skin-accent-ink); -webkit-text-fill-color: var(--skin-accent-ink); background: linear-gradient(180deg, color-mix(in srgb, var(--phx-accent) 86%, var(--phx-text)), var(--phx-accent)); border-color: color-mix(in srgb, var(--phx-accent) 72%, var(--phx-text)); box-shadow: 0 6px 18px color-mix(in srgb, var(--phx-accent) 16%, transparent), inset 0 1px 0 color-mix(in srgb, var(--phx-text) 42%, transparent); }
  .btn.primary:hover:not(:disabled) { filter: brightness(1.06); }
  .btn:disabled { opacity: .42; cursor: default; }
  .btn:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--phx-win-bg), 0 0 0 4px var(--phx-accent); }

  /* ---------- 总览骨架：行高按真实外部视口给足可读空间 ---------- */
  .overview { position: relative; flex: 1; min-height: 0; min-width: 0; display: flex; flex-direction: column; }
  .dash { flex: 1; min-height: 0; min-width: 0; display: grid; grid-template-columns: repeat(12, minmax(0, 1fr)); grid-template-rows: minmax(0, 1.06fr) minmax(0, .87fr) minmax(0, .93fr); gap: 10px; }
  .card { position: relative; min-width: 0; min-height: 0; overflow: hidden; border-radius: var(--phx-r-card); border: 1px solid var(--phx-sep); background: linear-gradient(155deg, color-mix(in srgb, var(--phx-surface-2) 94%, var(--phx-surface)) 0%, var(--phx-surface-2) 48%, color-mix(in srgb, var(--phx-surface-2) 88%, var(--phx-win-bg)) 100%); box-shadow: 0 8px 24px color-mix(in srgb, var(--phx-win-bg) 30%, transparent), inset 0 1px 0 var(--phx-fill-tertiary); }
  .card-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .card-title { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .card-title h2 { margin: 0; font-size: 13px; font-weight: 680; letter-spacing: .3px; white-space: nowrap; }
  .title-ic { width: 25px; height: 25px; display: grid; place-items: center; border-radius: 7px; flex: none; }
  .tint-gold, .tint-violet, .tint-green { color: var(--phx-accent); background: var(--phx-accent-dim); box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--phx-accent) 22%, transparent); }
  .meta { font-size: 10px; color: var(--phx-text-3); white-space: nowrap; }
  .tag { display: inline-flex; align-items: center; height: 18px; padding: 0 6px; border-radius: 6px; font-size: 9px; font-weight: 650; color: var(--phx-text-3); background: var(--phx-fill-tertiary); border: 1px solid var(--phx-sep); white-space: nowrap; }

  /* 01 基本信息 */
  .identity { grid-column: span 4; padding: 14px 18px 12px; display: flex; flex-direction: column; background: radial-gradient(320px 220px at 10% 18%, color-mix(in srgb, var(--phx-accent) 14%, transparent), transparent 72%), radial-gradient(330px 230px at 100% 0%, color-mix(in srgb, var(--phx-orange) 15%, transparent), transparent 70%), linear-gradient(150deg, color-mix(in srgb, var(--phx-surface-2) 92%, var(--phx-accent) 8%) 0%, var(--phx-surface-2) 56%, var(--phx-surface) 100%); border-color: color-mix(in srgb, var(--phx-accent) 18%, var(--phx-sep)); }
  .identity::before { content: attr(data-mark); position: absolute; right: 0; top: 14px; font: italic 800 170px/1 Georgia, "Times New Roman", serif; color: var(--phx-fill-tertiary); transform: rotate(5deg); pointer-events: none; }
  .identity::after { content: ""; position: absolute; right: -34px; top: -70px; width: 185px; height: 185px; border-radius: 50%; border: 1px solid color-mix(in srgb, var(--phx-orange) 20%, transparent); box-shadow: 0 0 0 18px color-mix(in srgb, var(--phx-orange) 3%, transparent), 0 0 0 36px color-mix(in srgb, var(--phx-orange) 2%, transparent); pointer-events: none; }
  .identity > * { position: relative; z-index: 1; }
  .id-main { display: flex; align-items: center; gap: 14px; margin-top: 8px; }
  .medallion { position: relative; width: 82px; height: 82px; padding: 2px; border-radius: 50%; flex: none; background: conic-gradient(from 210deg, var(--phx-accent), color-mix(in srgb, var(--phx-accent) 35%, var(--phx-orange)) 28%, color-mix(in srgb, var(--phx-accent) 50%, var(--phx-surface)) 48%, var(--phx-orange) 72%, var(--phx-accent)); box-shadow: 0 0 26px color-mix(in srgb, var(--phx-accent) 18%, transparent); transform: rotate(-2deg); }
  .medallion::before { content: ""; position: absolute; inset: -5px; border-radius: 50%; border: 1px dashed color-mix(in srgb, var(--phx-accent) 30%, transparent); }
  .medallion b { display: grid; place-items: center; width: 100%; height: 100%; border-radius: 50%; background: radial-gradient(circle at 32% 25%, color-mix(in srgb, var(--phx-accent) 17%, var(--phx-surface-2)) 0%, var(--phx-win-bg) 66%); font: italic 400 42px/1 Georgia, "Times New Roman", serif; letter-spacing: -2px; color: var(--phx-accent); transform: rotate(2deg); text-shadow: 0 4px 12px var(--phx-win-bg); }
  .id-name { min-width: 0; flex: 1; position: relative; z-index: 2; }
  .id-name small { display: block; color: var(--phx-text-3); font-size: 9.5px; letter-spacing: .12em; margin-bottom: 2px; }
  .name-edit { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .name-input { width: 116px; max-width: calc(100% - 34px); padding: 0 2px; margin: 0; border: 1px solid transparent; border-radius: 5px; background: transparent; color: var(--phx-text); font: 600 29px/1.22 Georgia, "Times New Roman", serif; letter-spacing: -.3px; outline: none; }
  .name-edit:hover .name-input { border-bottom-color: var(--phx-sep-strong); }
  .name-input:focus { border-color: color-mix(in srgb, var(--phx-accent) 50%, transparent); background: color-mix(in srgb, var(--phx-win-bg) 42%, transparent); }
  .edit-ic { width: 23px; height: 23px; border-radius: 7px; display: grid; place-items: center; color: var(--phx-text-2); background: var(--phx-fill-tertiary); border: 1px solid var(--phx-sep); flex: none; }
  .faction { display: flex; gap: 5px; margin-top: 5px; }
  .faction :global(.seg) { padding: 2px; border-radius: 8px; background: var(--phx-fill-tertiary); }
  .faction :global(.seg button) { height: 23px; padding: 0 12px; font-size: 9.5px; letter-spacing: .08em; }
  .faction :global(.seg button.on) { color: var(--phx-accent); font-weight: 700; }
  .faction :global(.seg .ind) { background: var(--phx-fill-quaternary); }
  .id-fields { margin-top: auto; padding-top: 8px; border-top: 1px solid var(--phx-sep); display: flex; flex-direction: column; gap: 4px; }
  .id-row { display: flex; align-items: center; gap: 7px; min-height: 20px; font-size: 10px; }
  .id-row .k { width: 54px; color: var(--phx-text-3); flex: none; }
  .id-row .v { color: var(--phx-text-2); font-family: var(--phx-font-mono); font-size: 10px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .id-row .tag { margin-left: auto; }

  /* 02 成长轨迹 */
  .growth { grid-column: span 8; padding: 14px 20px 12px; display: flex; flex-direction: column; background: radial-gradient(460px 230px at 88% 6%, color-mix(in srgb, var(--phx-accent) 11%, transparent), transparent 72%), linear-gradient(150deg, color-mix(in srgb, var(--phx-surface-2) 93%, var(--phx-accent) 7%) 0%, var(--phx-surface-2) 52%, var(--phx-surface) 100%); border-color: color-mix(in srgb, var(--phx-accent) 16%, var(--phx-sep)); }
  .growth::before { content: attr(data-level); position: absolute; right: 19%; bottom: -30px; font: 800 145px/1 Georgia, "Times New Roman", serif; letter-spacing: -10px; color: var(--phx-fill-tertiary); pointer-events: none; }
  .grow-body { position: relative; z-index: 1; display: grid; grid-template-columns: 184px 1px minmax(0, 1fr); gap: 16px; flex: 1; min-height: 0; margin-top: 2px; align-items: center; }
  .level-wrap { display: flex; align-items: center; gap: 5px; }
  .step { width: 28px; height: 28px; padding: 0; border-radius: 8px; display: grid; place-items: center; color: var(--phx-accent); background: var(--phx-fill-tertiary); border: 1px solid var(--phx-sep-strong); font: 500 17px/1 var(--phx-font-sans); cursor: pointer; flex: none; }
  .step:hover { background: var(--phx-accent-dim); border-color: color-mix(in srgb, var(--phx-accent) 32%, transparent); }
  .step:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--phx-surface-2), 0 0 0 4px var(--phx-accent); }
  .level-emblem { flex: 1; min-width: 0; display: flex; flex-direction: column; align-items: center; position: relative; }
  .level-emblem small { color: var(--phx-text-3); font-size: 9px; letter-spacing: .14em; }
  .level-big { display: flex; align-items: baseline; gap: 4px; height: 62px; }
  .level-big b { font: 600 62px/66px Georgia, "Times New Roman", serif; letter-spacing: -3px; color: var(--phx-accent); text-shadow: 0 0 34px color-mix(in srgb, var(--phx-accent) 18%, transparent); }
  .level-big span { font: 600 11px/1 var(--phx-font-mono); color: var(--phx-text-3); }
  .level-range { font: 500 9px/1 var(--phx-font-mono); color: var(--phx-text-3); margin-top: 1px; }
  .level-divider { width: 1px; height: 84px; background: linear-gradient(180deg, transparent, var(--phx-sep-strong), transparent); }
  .exp-zone { position: relative; min-width: 0; display: flex; flex-direction: column; justify-content: center; gap: 5px; }
  .exp-top { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  .exp-label { color: var(--phx-text-2); font-size: 10.5px; letter-spacing: .04em; }
  .exp-input { display: inline-flex; align-items: center; gap: 6px; height: 29px; padding: 0 9px; border-radius: 8px; background: var(--phx-win-bg); border: 1px solid var(--phx-sep-strong); color: var(--phx-text); box-shadow: inset 0 1px 5px color-mix(in srgb, var(--phx-win-bg) 65%, transparent); }
  .exp-input:focus-within { border-color: color-mix(in srgb, var(--phx-accent) 50%, transparent); }
  .exp-input svg { color: var(--phx-text-3); }
  .exp-input input { width: 98px; padding: 0; margin: 0; border: 0; outline: none; background: transparent; color: var(--phx-text); font: 600 13px/1 var(--phx-font-mono); letter-spacing: -.2px; }
  .exp-rail { pointer-events: none; }
  .exp-track { position: relative; height: 5px; width: 100%; border-radius: 4px; background: var(--phx-fill-tertiary); box-shadow: inset 0 0 0 1px var(--phx-sep); }
  .exp-fill { position: absolute; left: 0; top: 0; bottom: 0; min-width: 8px; max-width: 100%; border-radius: 4px; background: linear-gradient(90deg, var(--phx-accent), var(--phx-yellow)); box-shadow: 0 0 9px color-mix(in srgb, var(--phx-accent) 38%, transparent); }
  .exp-thumb { position: absolute; top: 50%; width: 13px; height: 13px; transform: translate(-50%, -50%); border-radius: 50%; background: var(--phx-text); box-shadow: 0 2px 7px var(--phx-win-bg), 0 0 0 3px color-mix(in srgb, var(--phx-accent) 20%, transparent); }
  .slider-hit { position: absolute; left: 0; right: 0; bottom: 35px; height: 22px; cursor: ew-resize; touch-action: none; border-radius: 6px; }
  .slider-hit:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--phx-surface-2), 0 0 0 4px var(--phx-accent); }
  .exp-foot { display: flex; justify-content: space-between; align-items: center; gap: 8px; min-height: 22px; font-size: 9.5px; color: var(--phx-text-2); }
  .foot-range { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-family: var(--phx-font-mono); font-size: 9px; }
  .exp-foot .left { flex: none; display: inline-flex; align-items: center; height: 22px; padding: 0 8px; border-radius: 6px; background: var(--phx-accent-dim); border: 1px solid color-mix(in srgb, var(--phx-accent) 18%, transparent); color: var(--phx-accent); white-space: nowrap; }
  .hint { display: flex; align-items: center; gap: 5px; color: var(--phx-text-3); font-size: 9.5px; line-height: 1.45; }
  .hint svg { opacity: .75; }
  .hint.strong { color: var(--phx-accent); }

  /* 03 转生印记 */
  .prestige { grid-column: span 4; padding: 13px 18px 12px; display: flex; flex-direction: column; background: radial-gradient(300px 180px at 95% 0%, color-mix(in srgb, var(--phx-orange) 14%, transparent), transparent 72%), linear-gradient(150deg, color-mix(in srgb, var(--phx-surface-2) 90%, var(--phx-orange) 10%) 0%, var(--phx-surface-2) 60%, var(--phx-surface) 100%); border-color: color-mix(in srgb, var(--phx-orange) 18%, var(--phx-sep)); }
  .prestige > * { position: relative; z-index: 1; }
  .prestige .meta { color: color-mix(in srgb, var(--phx-orange) 55%, var(--phx-text-3)); }
  .pr-top { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-top: 4px; }
  .pr-score { display: flex; align-items: baseline; gap: 4px; }
  .pr-score b { font: 600 39px/.95 Georgia, "Times New Roman", serif; letter-spacing: -1.2px; color: var(--phx-orange); text-shadow: 0 0 20px color-mix(in srgb, var(--phx-orange) 24%, transparent); }
  .pr-score span { font: 600 11px/1 var(--phx-font-mono); color: var(--phx-text-3); }
  .pr-ctrl { display: flex; align-items: center; gap: 5px; }
  .pr-ctrl .step { width: 25px; height: 25px; font-size: 14px; color: var(--phx-orange); }
  .pips { display: flex; align-items: center; gap: 4px; margin-top: 5px; }
  .pips i { height: 4px; flex: 1; border-radius: 2px; background: var(--phx-fill-secondary); }
  .pips i.on { background: linear-gradient(90deg, var(--phx-orange), var(--phx-accent)); box-shadow: 0 0 8px color-mix(in srgb, var(--phx-orange) 35%, transparent); }
  .pr-note { margin: 6px 0 0; color: var(--phx-text-3); font-size: 9.5px; line-height: 1.45; }
  .pr-bottom { margin-top: auto; display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; min-height: 25px; }
  .prep-badge { display: inline-flex; align-items: center; height: 23px; padding: 0 8px; border-radius: 6px; color: var(--phx-warn); background: var(--phx-warn-bg); border: 1px solid color-mix(in srgb, var(--phx-warn) 22%, transparent); font-size: 9.5px; font-weight: 650; white-space: nowrap; }
  .prep-btn { display: inline-flex; align-items: center; justify-content: center; gap: 5px; height: 26px; padding: 0 10px; border-radius: 7px; cursor: pointer; background: var(--phx-accent-dim); border: 1px solid color-mix(in srgb, var(--phx-accent) 26%, transparent); color: var(--phx-accent); font: 650 10px/1 var(--phx-font-sans); white-space: nowrap; }
  .prep-btn:hover:not(:disabled) { background: color-mix(in srgb, var(--phx-accent-dim) 78%, var(--phx-accent) 12%); }
  .prep-btn.ghost { color: var(--phx-text-2); background: var(--phx-fill-tertiary); border-color: var(--phx-sep-strong); }
  .prep-btn:disabled { opacity: .45; cursor: default; }
  .prep-btn:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--phx-surface-2), 0 0 0 4px var(--phx-accent); }

  /* 04 健康状态 */
  .health { grid-column: span 8; padding: 13px 18px 10px; display: flex; flex-direction: column; background: radial-gradient(360px 180px at 95% 0%, color-mix(in srgb, var(--phx-green) 8%, transparent), transparent 72%), linear-gradient(150deg, var(--phx-surface-2), color-mix(in srgb, var(--phx-surface-2) 88%, var(--phx-win-bg))); }
  .health.wide { grid-column: span 12; }
  .health .meta { display: inline-flex; align-items: center; gap: 6px; }
  .health .meta i { width: 5px; height: 5px; border-radius: 50%; background: var(--phx-green); box-shadow: 0 0 7px var(--phx-green-dim); }
  .hgrid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 3px 18px; margin-top: 4px; flex: 1; min-height: 0; }
  .hcell { display: grid; grid-template-columns: minmax(0, 1fr) auto; grid-template-rows: auto auto; align-items: center; gap: 4px 6px; align-content: center; padding: 2px 0; min-height: 0; }
  .hcell .hn { grid-column: 1; grid-row: 1; display: flex; align-items: center; gap: 5px; color: var(--phx-text-2); font-size: 10px; white-space: nowrap; }
  .hcell .hn i { width: 4px; height: 4px; border-radius: 50%; background: var(--phx-green); }
  .hcell.hydra .hn i { background: var(--phx-accent); }
  .hcell.energy .hn i { background: var(--phx-warn); }
  .hcell .hp { grid-column: 2; grid-row: 1; display: inline-flex; align-items: baseline; gap: 4px; font: 600 10px/1 var(--phx-font-mono); color: var(--phx-text); }
  .hcell .hp input { width: 4.3ch; padding: 0; margin: 0; border: 0; outline: none; background: transparent; color: inherit; font: inherit; text-align: right; appearance: textfield; -moz-appearance: textfield; }
  .hcell .hp input::-webkit-inner-spin-button, .hcell .hp input::-webkit-outer-spin-button { appearance: none; -webkit-appearance: none; margin: 0; }
  .hcell .hp input:focus { background: var(--phx-accent-dim); border-radius: 3px; box-shadow: 0 0 0 1px color-mix(in srgb, var(--phx-accent) 32%, transparent); }
  .hcell .hp .sep { color: var(--phx-text-3); font-weight: 500; }
  .hcell .bar { grid-column: 1 / -1; grid-row: 2; height: 4px; border-radius: 2px; background: var(--phx-fill-tertiary); overflow: hidden; }
  .hcell .bfill { display: block; height: 100%; border-radius: inherit; background: linear-gradient(90deg, color-mix(in srgb, var(--phx-green) 68%, var(--phx-accent)), var(--phx-green)); transition: width var(--phx-dur-fast) var(--phx-ease-out); }
  .hcell.hydra .bfill { background: linear-gradient(90deg, color-mix(in srgb, var(--phx-accent) 68%, var(--phx-orange)), var(--phx-accent)); }
  .hcell.energy .bfill { background: linear-gradient(90deg, color-mix(in srgb, var(--phx-warn) 65%, var(--phx-orange)), var(--phx-warn)); }

  /* 05 外观与装备 */
  .gear { grid-column: span 12; padding: 12px 18px 10px; display: flex; flex-direction: column; background: radial-gradient(340px 170px at 4% 0%, color-mix(in srgb, var(--phx-orange) 8%, transparent), transparent 72%), linear-gradient(150deg, var(--phx-surface-2), color-mix(in srgb, var(--phx-surface-2) 88%, var(--phx-win-bg))); }
  .gear-body { display: grid; grid-template-columns: minmax(0, .82fr) 1px minmax(0, 1.18fr); gap: 18px; align-items: center; flex: 1; min-height: 0; margin-top: 4px; }
  .gear-body.no-eq { grid-template-columns: minmax(0, 1fr); }
  .opts { min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  .opt-row { display: grid; grid-template-columns: 46px minmax(0, 1fr); align-items: center; gap: 8px; min-height: 28px; }
  .opt-row .k { color: var(--phx-text-3); font-size: 10px; white-space: nowrap; }
  .fsel { display: block; min-width: 0; }
  .fsel :global(.dd) { display: block; width: 100%; }
  .fsel :global(.dd-btn) { width: 100%; min-width: 0; height: 27px; padding: 0 9px 0 11px; border-radius: 7px; background: var(--phx-win-bg); box-shadow: inset 0 0 0 1px var(--phx-sep-strong); font-size: 10.5px; }
  .fsel :global(.dd-btn:hover:not(:disabled)) { background: var(--phx-surface-2); }
  .vdivider { width: 1px; height: 92%; max-height: 102px; background: var(--phx-sep); align-self: center; }
  .equip { min-width: 0; }
  .equip-head { display: flex; align-items: center; justify-content: space-between; margin-bottom: 5px; }
  .equip-head > span { color: var(--phx-text-3); font-size: 9.5px; letter-spacing: .05em; }
  .go { padding: 0; border: 0; background: transparent; color: var(--phx-orange); font: 500 9.5px/1.3 var(--phx-font-sans); cursor: pointer; }
  .go:hover { filter: brightness(1.15); }
  .go:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--phx-surface-2), 0 0 0 4px var(--phx-accent); border-radius: 3px; }
  .slots { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 7px; }
  .slot { display: flex; align-items: center; gap: 7px; min-width: 0; padding: 6px 7px; border-radius: 8px; background: color-mix(in srgb, var(--phx-win-bg) 60%, transparent); border: 1px solid var(--phx-sep); }
  .slot-ic { width: 27px; height: 27px; border-radius: 7px; display: grid; place-items: center; flex: none; color: var(--phx-text-2); background: var(--phx-fill-tertiary); }
  .slot-ic .ico { width: 15px; height: 15px; }
  .slot-copy { min-width: 0; flex: 1; }
  .slot small { display: block; color: var(--phx-text-3); font-size: 8px; line-height: 1.3; letter-spacing: .06em; white-space: nowrap; }
  .slot b { display: block; margin-top: 1px; color: var(--phx-text); font-size: 9.5px; line-height: 1.3; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  /* 骨架与空态 */
  .boot { padding: 0; background: transparent; pointer-events: none; }
  .boot-grid { height: 100%; min-height: 420px; display: grid; grid-template-columns: repeat(12, minmax(0, 1fr)); grid-template-rows: 1.06fr .87fr .93fr; gap: 10px; }
  .sk-card { border-radius: var(--phx-r-card); border: 1px solid var(--phx-sep); background: var(--phx-surface-2); padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; min-height: 0; overflow: hidden; }
  .sk-card.identity { grid-column: span 4; }
  .sk-card.grow { grid-column: span 8; flex-direction: row; flex-wrap: wrap; align-content: flex-start; gap: 14px; }
  .sk-card:not(.identity):not(.grow):not(.wide):not(.full) { grid-column: span 4; }
  .sk-card.wide { grid-column: span 8; gap: 8px; }
  .sk-card.full { grid-column: span 12; }
  .sk-circle { width: 72px; height: 72px; border-radius: 50%; margin-top: 4px; }
  .sk-big { width: 116px; height: 62px; border-radius: 12px; }
  .sk-lines { flex: 1; min-width: 160px; display: flex; flex-direction: column; gap: 10px; padding-top: 18px; }
  .sk-lines .phx-sk { width: 100%; }
  .sk-hrow { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 18px; align-items: center; flex: 1; }
  .sk-hrow .phx-sk:first-child { display: none; }
  .sk-gear { display: flex; flex-direction: column; gap: 10px; flex: 1; justify-content: center; }
  .sk-gear .phx-sk { width: 100%; height: 24px; border-radius: 7px; }
  .empty { flex: 1; display: grid; place-items: center; color: var(--phx-text-3); font-size: 12px; }

  /* 宽窗舒展版：更接近已确认稿图的呼吸感 */
  @media (min-width: 1320px) and (min-height: 880px) {
    .page { gap: 15px; padding: 14px 32px 100px; }
    .head { gap: 24px; padding: 0 2px; }
    .eyebrow { font-size: 10.5px; }
    h1 { margin-top: 6px; font-size: 34px; }
    h1 em { font-size: 39px; margin-left: 4px; }
    .sub { margin-top: 7px; font-size: 12.5px; }
    .head-actions { gap: 10px; padding-bottom: 3px; }
    .head-actions :global(.seg button) { font-size: 12px; padding-left: 16px; padding-right: 16px; }
    .btn { height: 36px; padding: 0 16px; font-size: 12px; }
    .dash { gap: 16px; grid-template-rows: minmax(0, 1.05fr) minmax(0, .84fr) minmax(0, .87fr); }
    .card-head .title-ic { width: 28px; height: 28px; }
    .card-title { gap: 9px; }
    .card-title h2 { font-size: 14px; letter-spacing: .35px; }
    .meta { font-size: 10.5px; }
    .identity { padding: 18px 22px 15px; }
    .identity::before { right: -4px; top: 22px; font-size: 220px; }
    .identity::after { right: -42px; top: -76px; width: 250px; height: 250px; box-shadow: 0 0 0 22px color-mix(in srgb, var(--phx-orange) 3%, transparent), 0 0 0 44px color-mix(in srgb, var(--phx-orange) 2%, transparent); }
    .id-main { gap: 18px; margin-top: 12px; }
    .medallion { width: 100px; height: 100px; }
    .medallion b { font-size: 52px; }
    .id-name small { font-size: 10px; }
    .name-input { width: 132px; font-size: 34px; }
    .edit-ic { width: 25px; height: 25px; }
    .faction { margin-top: 7px; }
    .faction :global(.seg button) { height: 26px; padding: 0 13px; font-size: 10px; }
    .id-fields { padding-top: 10px; gap: 6px; }
    .id-row { min-height: 22px; font-size: 10.5px; gap: 8px; }
    .id-row .k { width: 62px; }
    .id-row .v { font-size: 10.5px; }
    .id-row .tag { height: 20px; font-size: 9.5px; padding: 0 7px; }
    .growth { padding: 18px 24px 15px; }
    .growth::before { right: 24%; bottom: -34px; font-size: 180px; letter-spacing: -12px; }
    .grow-body { grid-template-columns: 235px 1px minmax(0, 1fr); gap: 24px; margin-top: 4px; }
    .level-wrap { gap: 8px; }
    .step { width: 32px; height: 32px; font-size: 18px; }
    .level-emblem small { font-size: 9.5px; }
    .level-big { height: 82px; }
    .level-big b { font-size: 82px; line-height: 82px; letter-spacing: -4px; }
    .level-big span { font-size: 13px; }
    .level-range { font-size: 9.5px; margin-top: 2px; }
    .level-divider { height: 92px; }
    .exp-zone { gap: 8px; }
    .exp-label { font-size: 11px; }
    .exp-input { height: 34px; padding: 0 11px; gap: 8px; }
    .exp-input input { width: 112px; font-size: 15px; }
    .exp-track { height: 6px; }
    .exp-thumb { width: 15px; height: 15px; }
    .slider-hit { bottom: 47px; height: 30px; }
    .exp-foot { font-size: 10.5px; gap: 10px; min-height: 24px; }
    .foot-range { font-size: 10px; }
    .exp-foot .left { height: 24px; font-size: 10.5px; padding: 0 9px; }
    .hint { font-size: 10px; gap: 6px; }
    .prestige { padding: 16px 22px 14px; }
    .pr-top { margin-top: 5px; }
    .pr-score b { font-size: 46px; }
    .pr-score span { font-size: 13px; }
    .pr-ctrl .step { width: 27px; height: 27px; font-size: 15px; }
    .pips { gap: 5px; margin-top: 7px; }
    .pr-note { margin-top: 7px; font-size: 10px; }
    .pr-bottom { min-height: 28px; gap: 10px; }
    .prep-badge { height: 25px; font-size: 10px; padding: 0 10px; }
    .prep-btn { height: 28px; padding: 0 12px; font-size: 10.5px; gap: 6px; }
    .health { padding: 16px 22px 12px; }
    .hgrid { gap: 6px 20px; margin-top: 7px; }
    .hcell { gap: 4px 8px; padding: 3px 0; }
    .hcell .hn { font-size: 10.5px; gap: 6px; }
    .hcell .hp { font-size: 10.5px; }
    .hcell .hp input { width: 4.6ch; }
    .hcell .bar { height: 5px; }
    .gear { padding: 13px 22px 12px; }
    .gear-body { gap: 20px; margin-top: 6px; }
    .opt-row { grid-template-columns: 50px minmax(0, 1fr); gap: 10px; min-height: 32px; }
    .opt-row .k { font-size: 10.5px; }
    .fsel :global(.dd-btn) { height: 30px; padding: 0 10px 0 12px; font-size: 11px; border-radius: 8px; }
    .vdivider { max-height: 112px; }
    .equip-head { margin-bottom: 7px; }
    .equip-head > span, .go { font-size: 10px; }
    .slots { gap: 8px; }
    .slot { padding: 7px 9px; gap: 8px; border-radius: 9px; }
    .slot-ic { width: 30px; height: 30px; border-radius: 8px; }
    .slot-ic .ico { width: 16px; height: 16px; }
    .slot small { font-size: 8.5px; }
    .slot b { font-size: 10px; }
    .sk-card, .boot-grid { gap: 16px; }
    .boot-grid { grid-template-rows: 1.05fr .84fr .87fr; }
  }
  @media (max-height: 700px) {
    .page { gap: 8px; padding-top: 4px; }
    .head-actions { padding-bottom: 1px; }
    .dash { gap: 8px; }
    .card { overflow-y: auto; scrollbar-width: none; }
    .dash { grid-template-rows: auto auto auto; flex: none; }
    .overview { overflow-y: auto; padding-bottom: 2px; }
    .dash .card { min-height: 170px; }
    .dash .identity, .dash .growth { min-height: 210px; }
  }

  /* ---------- 形象与服装：沿用原版真实功能与样式 ---------- */
  .cloth-scroll { flex: 1; min-height: 0; overflow-y: auto; padding-bottom: 2px; scrollbar-width: thin; scrollbar-color: var(--phx-sep-strong) transparent; }
  .cloth-wrap { width: 100%; }
  .cloth-look { display: flex; align-items: center; gap: 16px; flex: none; background: var(--phx-surface); border-radius: var(--phx-r-card); padding: 18px; }
  .cloth-avatar { width: 96px; height: 96px; border-radius: 18px; flex: none; display: flex; align-items: center; justify-content: center; font-family: fantasy; font-style: italic; font-weight: 700; font-size: 44px; background: var(--phx-accent-dim); color: var(--phx-accent); }
  .cloth-look-meta { min-width: 0; flex: 1; }
  .cloth-look-name { font-size: 16px; font-weight: 700; }
  .cloth-look-sub { font-size: 12px; color: var(--phx-text-2); margin-top: 4px; line-height: 1.6; }
  .cloth-look-dd { display: flex; flex-direction: column; gap: 10px; flex: 1; }
  .cloth-look-dd .cloth-dd-l { font-size: 12px; font-weight: 600; color: var(--phx-text-2); }
  .cloth-sec-h { margin: 22px 0 10px; font-size: 15px; font-weight: 700; display: flex; align-items: center; justify-content: space-between; }
  .cloth-all { display: flex; align-items: center; gap: 10px; font-size: 12.5px; font-weight: 400; color: var(--phx-text-2); }
  .cloth-empty { margin-top: 24px; font-size: 13px; color: var(--phx-text-3); }
  .cloth-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: 12px; }
  .cloth-card { background: var(--phx-surface); border-radius: var(--phx-r-card); overflow: hidden; position: relative; box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong); }
  .cloth-card.owned .cloth-thumb .art-body { fill: color-mix(in srgb, var(--phx-accent) 18%, transparent); stroke: color-mix(in srgb, var(--phx-accent) 62%, transparent); }
  .cloth-card.owned .cloth-thumb .art-line { stroke: color-mix(in srgb, var(--phx-accent) 45%, transparent); }
  .cloth-card:not(.owned) .cloth-thumb .art-body { fill: var(--phx-fill-tertiary); stroke: var(--phx-sep-strong); }
  .cloth-card:not(.owned) .cloth-thumb .art-line { stroke: var(--phx-sep); }
  .cloth-thumb { height: 96px; display: flex; align-items: center; justify-content: center; position: relative; background: var(--phx-surface-2); }
  .cloth-thumb svg { width: 64px; height: 64px; display: block; }
  .cloth-thumb .art-body { stroke-width: 2; }
  .cloth-thumb .art-line { stroke-width: 1.6; fill: none; }
  .cloth-st { position: absolute; top: 8px; left: 8px; font-size: 10.5px; font-weight: 700; padding: 2px 8px; border-radius: 5px; background: var(--phx-win-bg); color: var(--phx-text-3); }
  .cloth-st.on { background: var(--phx-green-dim); color: var(--phx-green); }
  .cloth-card-body { padding: 10px 12px 12px; min-height: 46px; display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .cloth-n { font-size: 12.5px; font-weight: 600; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .cloth-btn { height: 26px; padding: 0 10px; border: none; border-radius: 7px; flex: none; cursor: pointer; font-size: 11.5px; font-weight: 600; font-family: inherit; background: var(--phx-accent-dim); color: var(--phx-accent); }
</style>
