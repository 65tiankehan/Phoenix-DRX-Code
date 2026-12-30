<script lang="ts">
  // 02b 首页：hero 单行 + 4 列便当网格（六路数据 tile）+ 四组入口，按 docs/prototypes/02b 稿图逐项落地
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { listen } from '@tauri-apps/api/event'
  import { t, type MessageKey } from '$lib/i18n/i18n.svelte'
  import { toast } from '$lib/toast.svelte'
  import { navIntent } from '$lib/nav'
  import {
    phxProfile,
    phxIssues,
    phxSettings,
    phxQuests,
    phxHideout,
    phxStash,
    phxTraders,
    phxSkills,
    phxHealth,
    type PhxProfileHero,
    type PhxProfileMeta,
    type PhxIssueRow,
    type PhxQuestsData,
    type PhxHideoutData,
    type PhxStashData,
    type PhxTradersData,
    type PhxSkillsData,
    type PhxHealthData,
    type PhxHealthSide
  } from '$lib/ipc'
  import PhxDropdown from '$lib/components/PhxDropdown.svelte'
  import PhxIcon from '$lib/components/PhxIcon.svelte'
  import PhxIssueSheet from '$lib/components/PhxIssueSheet.svelte'
  import PhxHomeFeed from '$lib/components/PhxHomeFeed.svelte'

  /** 入口图标：02 稿同款 svg inner markup（wrapper 统一由模板提供） */
  const ICON = {
    info: '<circle cx="12" cy="8" r="3.6"/><path d="M5 20c1.4-3.6 4-5 7-5s5.6 1.4 7 5"/>',
    skills: '<path d="M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2Z"/>',
    mastery: '<circle cx="12" cy="12" r="7"/><path d="M12 3v4M12 17v4M3 12h4M17 12h4"/>',
    health:
      '<path d="M12 20s-7-4.5-7-9.5C5 7.5 7 6 9 6c1.4 0 2.4.7 3 1.7C12.6 6.7 13.6 6 15 6c2 0 4 1.5 4 4.5 0 5-7 9.5-7 9.5Z"/>',
    clothes:
      '<path d="M8.5 4 4 7l2 3 2-1v11h8V9l2 1 2-3-4.5-3c-1 1.4-2 2-3.5 2s-2.5-.6-3.5-2Z"/>',
    scav:
      '<circle cx="9" cy="8.5" r="3"/><path d="M3.5 19c1-3 3-4.5 5.5-4.5s4.5 1.5 5.5 4.5"/><path d="M15.5 5.6a3 3 0 1 1 1.5 5.7"/><path d="M16.5 14.8c2.2.5 3.7 1.9 4.4 4.2"/>',
    traders: '<path d="M6 8h12l-1 12H7L6 8Z"/><path d="M9 8V6.5a3 3 0 0 1 6 0V8"/>',
    stash:
      '<path d="M3.5 8.5 12 4l8.5 4.5v7L12 20l-8.5-4.5v-7Z"/><path d="M3.5 8.5 12 13l8.5-4.5M12 13v7"/>',
    pockets:
      '<rect x="3.5" y="6" width="17" height="13" rx="2.5"/><path d="M15.5 11.5h5v3h-5a1.5 1.5 0 1 1 0-3Z"/>',
    encyclopedia:
      '<path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2Z"/>',
    inspect: '<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5"/>',
    dataDir: '<path d="M3.5 7.5c0-1.1.9-2 2-2h4l2 2.5h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7.5Z"/>',
    issues: '<path d="M12 4 2.5 20h19L12 4Z"/><path d="M12 10v4M12 16.8v.2"/>',
    backup:
      '<rect x="4" y="5" width="16" height="4" rx="1"/><path d="M6 9v9a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1V9"/><path d="M12 12v4M10 14l2 2 2-2"/>',
    settings:
      '<circle cx="12" cy="12" r="3"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M18.7 5.3l-2.1 2.1M7.4 16.6l-2.1 2.1"/>',
    quests:
      '<rect x="5" y="4" width="14" height="17" rx="2"/><path d="M9 4.5V3h6v1.5"/><path d="m9.5 13 2 2 3.5-3.5"/>',
    hideout: '<path d="M3.5 19h17L12 5 3.5 19Z"/><path d="m9.5 19 2.5-5 2.5 5"/>',
    presets:
      '<path d="M5 6h14M5 12h14M5 18h14"/><circle cx="9" cy="6" r="1.8"/><circle cx="15" cy="12" r="1.8"/><circle cx="8" cy="18" r="1.8"/>'
  } as const

  /** 入口可达路由（resolve 强类型要求字面量） */
  type EntryRoute =
    | '/character'
    | '/skills'
    | '/health'
    | '/traders'
    | '/stash'
    | '/inspect'
    | '/issues'
    | '/backup'
    | '/settings'
    | '/quests'
    | '/hideout'
    | '/presets'
    | '/encyclopedia'
    /** 仓库页带分栏参数：口袋在「装备」栏 */
    | '/stash?tab=equip'

  interface DashEntry {
    key: keyof typeof ICON
    to?: EntryRoute
    /** 无落地屏的入口：点击提示将在后续版本提供 */
    soon?: boolean
  }

  /** 02b 入口四组：每组一个 2 列 chip 行 */
  const ENTRY_GROUPS: Array<{ titleKey: MessageKey; items: DashEntry[] }> = [
    {
      titleKey: 'home.panel.character',
      items: [
        { key: 'info', to: '/character' },
        { key: 'skills', to: '/skills' },
        { key: 'mastery', to: '/skills' },
        { key: 'health', to: '/health' },
        { key: 'clothes', to: '/character' },
        { key: 'scav', to: '/character' }
      ]
    },
    {
      titleKey: 'home.panel.economy',
      items: [
        { key: 'traders', to: '/traders' },
        { key: 'stash', to: '/stash' },
        { key: 'pockets', to: '/stash' },
        { key: 'encyclopedia', to: '/encyclopedia' },
        { key: 'inspect', to: '/inspect' },
        { key: 'dataDir' }
      ]
    },
    {
      titleKey: 'home.panel.progress',
      items: [
        { key: 'quests', to: '/quests' },
        { key: 'hideout', to: '/hideout' },
        { key: 'presets', to: '/presets' }
      ]
    },
    {
      titleKey: 'home.panel.maintain',
      items: [
        // 问题检测红徽章：计数由 refresh() 实算（issues_scan），0 时隐藏（02 稿注 6）
        { key: 'issues', to: '/issues' },
        { key: 'backup', to: '/backup' },
        { key: 'settings', to: '/settings' }
      ]
    }
  ]

  let profiles = $state<PhxProfileMeta[]>([])
  let currentId = $state('')
  let hero = $state<PhxProfileHero | null>(null)
  let saving = $state(false)
  let booting = $state(true)
  // 每次重读或切换递增；晚到的旧档案回包不得写入当前页。
  let epoch = 0
  // 问题检测实算计数（02 稿注 6：红徽章，0 时隐藏）
  let issueCount = $state(0)
  // 保存拦截弹窗（13 稿）：ask 偏好下 scan 出问题时弹出
  let sheetOpen = $state(false)
  let sheetIssues = $state<PhxIssueRow[]>([])
  let sheetProfileId = $state('')
  // 02b 六路 tile 数据（单路失败置 null，对应 tile 显示空态「—」）
  let quests = $state<PhxQuestsData | null>(null)
  let hideout = $state<PhxHideoutData | null>(null)
  let stash = $state<PhxStashData | null>(null)
  let traders = $state<PhxTradersData | null>(null)
  let skills = $state<PhxSkillsData | null>(null)
  let health = $state<PhxHealthData | null>(null)

  const ddOptions = $derived(
    profiles.map((p) => ({
      value: p.id,
      label: p.nickname ? `${p.nickname} · ${t('tray.meta', { n: p.level, side: p.side })}` : p.id
    }))
  )

  const metaText = $derived.by(() => {
    if (!hero) return t('home.meta.none')
    const v = hero.gameVersion
    return v ? t('home.meta.loaded', { v }) : t('home.meta.loadedPlain')
  })

  function clearTiles(): void {
    quests = null
    hideout = null
    stash = null
    traders = null
    skills = null
    health = null
  }

  async function loadHeroData(id = currentId, token = epoch): Promise<void> {
    const next = id ? await phxProfile.load(id) : null
    if (token !== epoch || id !== currentId) return
    hero = next
  }

  // —— 任务五段聚合（前端口径：Success→已完成 / AvailableForFinish→可交付 /
  //    Started→进行中 / AvailableForStart→可开始 / 其余→锁定，总和恒等 rows.length）——
  const qData = $derived.by(() => {
    const rows = quests?.rows ?? []
    const total = rows.length
    let done = 0
    let fin = 0
    let run = 0
    let ava = 0
    let lock = 0
    for (const r of rows) {
      if (r.status === 'Success') done++
      else if (r.status === 'AvailableForFinish') fin++
      else if (r.status === 'Started') run++
      else if (r.status === 'AvailableForStart') ava++
      else lock++
    }
    // 零段跳过：避免分段条 gap 画出空气隙
    const segs =
      total > 0
        ? [
            { cls: 'q-done', w: (done / total) * 100, n: done },
            { cls: 'q-fin', w: (fin / total) * 100, n: fin },
            { cls: 'q-run', w: (run / total) * 100, n: run },
            { cls: 'q-ava', w: (ava / total) * 100, n: ava },
            { cls: 'q-lock', w: (lock / total) * 100, n: lock }
          ].filter((s) => s.n > 0)
        : []
    // 可交付引导行：最早一条可交付任务名（rows 顺序即存档内顺序）
    const finFirst = rows.find((r) => r.status === 'AvailableForFinish')?.questName ?? ''
    return { total, done, fin, run, ava, lock, segs, finFirst }
  })

  // 藏身处前 6 行（pips 预计算：'on' 已点亮 / 'max' 满级 / '' 未点亮）
  const hideoutRows = $derived.by(() => {
    if (!hideout) return []
    return hideout.areas.slice(0, 6).map((a) => ({
      name: a.name,
      level: a.level,
      maxLevel: a.maxLevel,
      pips: Array.from({ length: a.maxLevel }, (_, k) =>
        a.level >= a.maxLevel ? 'max' : k < a.level ? 'on' : ''
      )
    }))
  })
  const hideoutMaxed = $derived.by(() => {
    if (!hideout) return { done: 0, total: 0 }
    return {
      total: hideout.areas.length,
      done: hideout.areas.filter((a) => a.maxLevel > 0 && a.level >= a.maxLevel).length
    }
  })
  // 下一处可升级：第一个未满级区域名（t-foot 右项引导）
  const hideoutNext = $derived.by(() => {
    if (!hideout) return ''
    return hideout.areas.find((a) => a.maxLevel > 0 && a.level < a.maxLevel)?.name ?? ''
  })

  // 仓库（02b 稿注 ③：无上限数据，不画占用率；25 稿补身上装备/口袋两行）
  const stashStats = $derived.by(() => {
    if (!stash) return null
    return {
      count: stash.items.length,
      bonus: stash.bonusRows,
      weapons: stash.items.filter((i) => i.isWeapon).length,
      modded: stash.items.filter((i) => i.modded).length,
      // 身上装备：装备槽非空计数 / 总槽数
      equip: stash.equipment.filter((e) => e.item).length,
      equipTotal: stash.equipment.length,
      pockets: stash.pockets.length
    }
  })

  // 商人前 5 行（pips 满级点亮全段）
  const traderRows = $derived.by(() => {
    if (!traders) return []
    return traders.traders.slice(0, 5).map((tr) => ({
      nickname: tr.nickname,
      level: tr.loyaltyLevel,
      maxLevel: tr.maxLevel,
      pips: Array.from({ length: tr.maxLevel }, (_, k) =>
        tr.loyaltyLevel >= tr.maxLevel ? 'max' : k < tr.loyaltyLevel ? 'on' : ''
      )
    }))
  })
  // 技能前三（重设计 37 稿：只保留 tops3 的快速读数；过滤 bot 内部技能；cap 防除零）
  const skillRows = $derived.by(() => {
    if (!skills) return []
    return skills.pmc.common
      .filter((s) => !s.bot)
      .map((s) => ({
        name: s.name,
        pct: s.cap > 0 ? Math.min(100, Math.round((s.progress / s.cap) * 100)) : 0
      }))
      .sort((a, b) => b.pct - a.pct)
      .slice(0, 3)
  })
  const skillAvg = $derived.by(() => {
    if (!skills) return null
    const rows = skills.pmc.common.filter((s) => !s.bot && s.cap > 0)
    if (rows.length === 0) return 0
    const sum = rows.reduce((acc, s) => acc + Math.min(100, (s.progress / s.cap) * 100), 0)
    return Math.round(sum / rows.length)
  })

  // 健康 PMC 九部位（左右腿分开；<15% 红 / <35% 黄）
  const hpRows = $derived.by(() => {
    const p = health?.pmc
    if (!p) return []
    const defs: Array<{ key: MessageKey; part: PhxHealthSide['head'] }> = [
      { key: 'char.health.head', part: p.head },
      { key: 'char.health.chest', part: p.chest },
      { key: 'char.health.stomach', part: p.stomach },
      { key: 'char.health.leftArm', part: p.leftArm },
      { key: 'char.health.rightArm', part: p.rightArm },
      { key: 'char.health.leftLeg', part: p.leftLeg },
      { key: 'char.health.rightLeg', part: p.rightLeg },
      { key: 'char.health.hydration', part: p.hydration },
      { key: 'char.health.energy', part: p.energy }
    ]
    return defs.map(({ key, part }) => {
      const pct = part.maximum > 0 ? Math.round((part.current / part.maximum) * 100) : 0
      return {
        key,
        cur: part.current,
        max: part.maximum,
        pct,
        cls: pct < 15 ? 'bad' : pct < 35 ? 'warn' : ''
      }
    })
  })
  // 健康 t-foot 异常摘要：血量/水分/能量偏低的部位（25 稿新增）
  const hpIssues = $derived(hpRows.filter((h) => h.cls !== ''))

  // 37 稿首页视觉读数：全部由现有真实数据派生，不引入任何假数据。
  const qPct = $derived(qData.total > 0 ? Math.round((qData.done / qData.total) * 100) : 0)
  const traderCoreMaxed = $derived(
    traderRows.filter((x) => x.maxLevel > 0 && x.level >= x.maxLevel).length
  )
  const heroInitial = $derived(Array.from((hero?.nickname ?? '').trim())[0]?.toUpperCase() ?? 'P')
  const entryTotal = ENTRY_GROUPS.reduce((n, g) => n + g.items.length, 0)

  /** 商人头像只取昵称首字母/前两字；不截断数据本身，仅作徽章缩写。 */
  function shortName(name: string): string {
    const words = name.trim().split(/\s+/).filter(Boolean)
    if (words.length === 0) return '—'
    if (words.length > 1) return (Array.from(words[0])[0] + Array.from(words[1])[0]).toUpperCase()
    return Array.from(words[0]).slice(0, 2).join('')
  }

  /** 九项健康迷你柱：高度随真实百分比变化，极低值仍保留可见柱脚。 */
  function healthBarHeight(pct: number): number {
    return Math.max(5, Math.round((Math.max(0, Math.min(100, pct)) / 100) * 28))
  }

  async function loadTiles(id = currentId, token = epoch): Promise<void> {
    if (!id) {
      clearTiles()
      return
    }
    // 六路并发（allSettled：单路失败置 null，不拖垮其余 tile；解包变量避开 i18n 的 t）
    const [qRes, hRes, sRes, trRes, skRes, hpRes] = await Promise.allSettled([
      phxQuests.load(id),
      phxHideout.load(id),
      phxStash.load(id),
      phxTraders.load(id),
      phxSkills.load(id),
      phxHealth.load(id)
    ])
    // 拉取期间切换档案：丢弃旧数据
    if (token !== epoch || id !== currentId) return
    quests = qRes.status === 'fulfilled' ? qRes.value : null
    hideout = hRes.status === 'fulfilled' ? hRes.value : null
    stash = sRes.status === 'fulfilled' ? sRes.value : null
    traders = trRes.status === 'fulfilled' ? trRes.value : null
    skills = skRes.status === 'fulfilled' ? skRes.value : null
    health = hpRes.status === 'fulfilled' ? hpRes.value : null
  }

  /** 全量刷新：列表 → 当前选择（失效回退首个）→ 概览数据 → 问题计数 → 六路 tile */
  async function refresh(): Promise<void> {
    const token = ++epoch
    booting = true
    try {
      const list = await phxProfile.list()
      if (token !== epoch) return
      profiles = list
      let id = await phxProfile.current()
      if (token !== epoch) return
      if (id && !list.some((p) => p.id === id)) id = null
      if (!id && list.length > 0) id = list[0].id
      if (id && id !== currentId) {
        await phxProfile.use(id)
        if (token !== epoch) return
      }
      const nextId = id ?? ''
      if (nextId !== currentId) {
        const cancellingAsk = sheetOpen
        currentId = nextId
        hero = null
        issueCount = 0
        clearTiles()
        sheetOpen = false
        sheetIssues = []
        sheetProfileId = ''
        if (cancellingAsk) saving = false
      }
      if (!id) return
      await loadHeroData(id, token)
      const issues = await phxIssues.scan(id)
      if (token !== epoch || id !== currentId) return
      issueCount = issues.length
      await loadTiles(id, token)
    } catch {
      if (token === epoch) toast.error(t('home.toast.failed'))
    } finally {
      if (token === epoch) booting = false
    }
  }

  async function onPick(id: string): Promise<void> {
    if (id === currentId || saving) return
    const token = ++epoch
    booting = true
    currentId = id
    hero = null
    issueCount = 0
    clearTiles()
    try {
      await phxProfile.use(id)
      if (token !== epoch) return
      await loadHeroData(id, token)
      const issues = await phxIssues.scan(id)
      if (token !== epoch || id !== currentId) return
      issueCount = issues.length
      await loadTiles(id, token)
    } catch {
      if (token === epoch) {
        toast.error(t('home.toast.failed'))
        // 切档中途失败时重新以 Rust 的当前选择为准，不把下拉留在半切换状态。
        void refresh()
      }
    } finally {
      if (token === epoch) booting = false
    }
  }

  /**
   * 保存链（13 稿注 3）：先自动备份（Rust 侧强制）→ 扫描问题 → 按三态偏好处理。
   * ask 弹窗期间 saving 持续为真，弹窗结束（resolve）后继续或放弃。
   */
  async function onSave(): Promise<void> {
    if (!hero || saving || !currentId || hero.id !== currentId) return
    const id = hero.id
    saving = true
    try {
      const settings = await phxSettings.get()
      if (id !== currentId || hero?.id !== id) {
        saving = false
        return
      }
      const issues = await phxIssues.scan(id)
      if (id !== currentId || hero?.id !== id) {
        saving = false
        return
      }
      issueCount = issues.length
      if (issues.length === 0 || settings.issueHandling === 'ignore') {
        await doSave(id)
        return
      }
      if (settings.issueHandling === 'fix') {
        if (id !== currentId || hero?.id !== id) {
          saving = false
          return
        }
        await phxIssues.fix(id, issues.map((i) => i.id))
        if (id !== currentId || hero?.id !== id) {
          saving = false
          return
        }
        const remaining = (await phxIssues.scan(id)).length
        if (id !== currentId || hero?.id !== id) {
          saving = false
          return
        }
        issueCount = remaining
        await doSave(id)
        return
      }
      // 询问：弹出问题弹窗（saving 保持为真，避免保存期间重复触发）
      sheetIssues = issues
      sheetProfileId = id
      sheetOpen = true
    } catch {
      toast.error(t('home.toast.failed'))
      saving = false
    }
  }

  /** 写盘（Rust 侧先落备份）+ 成败反馈 */
  async function doSave(id: string): Promise<void> {
    if (id !== currentId || hero?.id !== id) {
      saving = false
      return
    }
    try {
      await phxProfile.save(id)
      toast.success(t('home.toast.saved'))
    } catch {
      toast.error(t('home.toast.failed'))
    } finally {
      saving = false
    }
  }

  /** 问题弹窗结束：save = 已忽略或全部处理完，继续写盘；cancel = 放弃本次保存 */
  function onSheetResolve(action: 'save' | 'cancel'): void {
    const id = sheetProfileId
    sheetOpen = false
    sheetProfileId = ''
    if (action === 'cancel' || !id || id !== currentId || hero?.id !== id) {
      saving = false
      return
    }
    void (async () => {
      await doSave(id)
      if (id !== currentId || hero?.id !== id) return
      try {
        const remaining = (await phxIssues.scan(id)).length
        if (id === currentId && hero?.id === id) issueCount = remaining
      } catch {
        // 重扫失败不影响保存结果
      }
    })()
  }

  function onEntry(entry: DashEntry): void {
    if (entry.soon) {
      toast.warning(t('home.toast.soon'))
      return
    }
    // 数据目录无落地屏：直接打开系统资源管理器（能力同设置页）
    if (entry.key === 'dataDir') {
      void phxSettings.openDataDir().then(() => toast.success(t('settings.toast.opened')))
      return
    }
    // 口袋在仓库页的「装备」栏：记一次性跳转意图，由仓库页读走
    // （goto 只接受 resolve() 出来的纯路径，lint svelte/no-navigation-without-resolve）
    if (entry.key === 'pockets') navIntent.stashTab = 'equip'
    if (entry.to) void goto(resolve(entry.to))
  }

  onMount(() => {
    void refresh()
    // 托盘「切换存档」后刷新首页（Rust 侧 emit；本页卸载时退订）
    const off = listen('tray:profile-switched', () => void refresh())
    return () => {
      void off.then((unlisten) => unlisten())
    }
  })
</script>

<main class="page">
  <!-- 首页固定的线性图标；快捷入口继续走已有 ICON 表与 PhxIcon。 -->
  <svg width="0" height="0" style="position:absolute" aria-hidden="true">
    <defs>
      <symbol id="i-target" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7.2"/><circle cx="12" cy="12" r="2.2"/><path d="M12 2.8v3M12 18.2v3M2.8 12h3M18.2 12h3"/></symbol>
      <symbol id="i-user" viewBox="0 0 24 24"><circle cx="12" cy="8" r="3.4"/><path d="M5 20c1.4-3.6 4-5.2 7-5.2s5.6 1.6 7 5.2"/></symbol>
      <symbol id="i-home" viewBox="0 0 24 24"><path d="M3.5 11 12 3.7l8.5 7.3M5.5 9.7V20h13V9.7M9.5 20v-5.4h5V20"/></symbol>
      <symbol id="i-bag" viewBox="0 0 24 24"><path d="M6 8h12l-1 12H7L6 8Z"/><path d="M9 8V6.5a3 3 0 0 1 6 0V8"/></symbol>
      <symbol id="i-box" viewBox="0 0 24 24"><rect x="3.5" y="7.5" width="17" height="12.5" rx="1"/><path d="M3.5 11.5h17M9 7.5V4h6v3.5"/></symbol>
      <symbol id="i-spark" viewBox="0 0 24 24"><path d="M12 3.2l2.2 6.4 6.4 2.2-6.4 2.2L12 20.4l-2.2-6.4-6.4-2.2 6.4-2.2z"/></symbol>
      <symbol id="i-heart" viewBox="0 0 24 24"><path d="M12 20s-7.6-4.4-7.6-10A4.2 4.2 0 0 1 12 7.5 4.2 4.2 0 0 1 19.6 10c0 5.6-7.6 10-7.6 10z"/><path d="M7.8 12h2.1l1.2-2.2 1.9 4.3 1.2-2.1h2.1"/></symbol>
      <symbol id="i-grid" viewBox="0 0 24 24"><rect x="3.5" y="3.5" width="7" height="7" rx="1.5"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.5"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.5"/><path d="M17 13.8v6.4M13.8 17h6.4"/></symbol>
      <symbol id="i-check" viewBox="0 0 24 24"><path d="M5 12.5l4.2 4L19 6.8"/></symbol>
      <symbol id="i-arrow" viewBox="0 0 24 24"><path d="M4 12h15M13 6l6 6-6 6"/></symbol>
      <symbol id="i-ne" viewBox="0 0 24 24"><path d="M7 17L17 7M8 7h9v9"/></symbol>
      <symbol id="i-chev" viewBox="0 0 24 24"><path d="M6 9l6 6 6-6"/></symbol>
    </defs>
  </svg>

  <header class="head">
    <div>
      <div class="eyebrow"><i></i>{t('home.brief.kicker')}</div>
      <h1>{t('home.brief.greetBefore')}<em>{hero?.nickname ?? '—'}</em>{t('home.brief.greetAfter')}</h1>
      <p class="sub">{t('home.brief.subtitle')}</p>
    </div>
    <div class="head-right">
      <PhxHomeFeed />
      <div class="actions">
        {#if hero}
          {#if issueCount === 0}
            <span class="pill alert-pill ok"><span class="pulse"></span>{t('home.badge.ok')}</span>
          {:else}
            <button type="button" class="pill alert-pill" onclick={() => void goto(resolve('/issues'))}>
              <span class="pulse"></span>{t('home.badge.issues', { n: issueCount })}<svg class="ico ico-sm"><use href="#i-arrow"/></svg>
            </button>
          {/if}
        {/if}
        <button type="button" class="ghost-btn" disabled={saving} onclick={() => void goto(resolve('/server-select'))}>
          {t('home.act.back')}
        </button>
        <button type="button" class="save" disabled={!hero || saving} onclick={() => void onSave()}>
          <svg class="ico ico-sm"><use href="#i-check"/></svg>{t('home.act.save')}
        </button>
      </div>
    </div>
  </header>

  <div class="content">
    <div class="boot phx-boot" class:gone={!booting} aria-hidden="true">
      <div class="board sk-board">
        <div class="card tasks">
          <div class="card-head"><i class="phx-sk" style="width:116px;height:26px"></i></div>
          <div class="task-main"><i class="phx-sk" style="width:178px;height:70px;margin-top:10px"></i><i class="phx-sk" style="width:86px;height:86px;border-radius:50%"></i></div>
          <i class="phx-sk" style="width:100%;height:8px;margin-top:8px"></i>
          <div class="mini-foot"><i class="phx-sk slim" style="width:76px"></i><i class="phx-sk slim" style="width:160px"></i></div>
        </div>
        <div class="card operator">
          <div class="card-head"><i class="phx-sk" style="width:124px;height:26px"></i><i class="phx-sk slim" style="width:76px"></i></div>
          <div class="op-body"><i class="phx-sk" style="width:96px;height:96px;border-radius:50%"></i><div><i class="phx-sk" style="width:126px;height:100%"></i></div></div>
          <i class="phx-sk" style="width:100%;height:46px"></i>
        </div>
        <div class="card mini hideout"><div class="card-head"><i class="phx-sk" style="width:88px;height:26px"></i></div><div class="focus-row"><i class="phx-sk" style="width:82px;height:48px"></i><i class="phx-sk" style="width:70px;height:30px"></i></div><i class="phx-sk" style="width:100%;height:5px;margin-top:10px"></i><div class="mini-foot"><i class="phx-sk slim" style="width:90px"></i></div></div>
        <div class="card mini traders"><div class="card-head"><i class="phx-sk" style="width:92px;height:26px"></i></div><div class="focus-row"><i class="phx-sk" style="width:82px;height:48px"></i></div><div class="crew"><i class="phx-sk" style="width:28px;height:28px;border-radius:50%"></i><i class="phx-sk" style="width:28px;height:28px;border-radius:50%"></i><i class="phx-sk" style="width:28px;height:28px;border-radius:50%"></i><i class="phx-sk" style="width:28px;height:28px;border-radius:50%"></i><i class="phx-sk" style="width:28px;height:28px;border-radius:50%"></i></div></div>
        <div class="card mini skills"><div class="card-head"><i class="phx-sk" style="width:68px;height:26px"></i></div><div class="skill-rows"><i class="phx-sk" style="width:100%;height:22px"></i><i class="phx-sk" style="width:100%;height:22px"></i><i class="phx-sk" style="width:100%;height:22px"></i></div><div class="mini-foot"><i class="phx-sk slim" style="width:72px"></i></div></div>
        <div class="card mini health"><div class="card-head"><i class="phx-sk" style="width:68px;height:26px"></i></div><div class="focus-row"><i class="phx-sk" style="width:110px;height:48px"></i><i class="phx-sk" style="width:86px;height:28px"></i></div><div class="mini-foot"><i class="phx-sk slim" style="width:120px"></i></div></div>
        <div class="card stash"><div class="card-head"><i class="phx-sk" style="width:108px;height:26px"></i></div><div class="stash-body"><i class="phx-sk" style="width:92px;height:72px"></i><div class="stash-list"><i class="phx-sk slim" style="width:100%"></i><i class="phx-sk slim" style="width:100%"></i><i class="phx-sk slim" style="width:100%"></i><i class="phx-sk slim" style="width:100%"></i></div></div></div>
        <div class="card shortcuts"><div class="card-head"><i class="phx-sk" style="width:110px;height:26px"></i></div><div class="links"><i class="phx-sk" style="width:100%;height:76px"></i><i class="phx-sk" style="width:100%;height:76px"></i><i class="phx-sk" style="width:100%;height:52px"></i><i class="phx-sk" style="width:100%;height:52px"></i></div></div>
      </div>
    </div>

    {#if !booting}
      <div class="board phx-fade-in">
        <button type="button" class="card link tasks" onclick={() => void goto(resolve('/quests'))}>
          <div class="card-head">
            <div class="card-title"><span class="title-ic tint-gold"><svg class="ico ico-lg"><use href="#i-target"/></svg></span><h2>{t('home.brief.campaign')}</h2><span class="code">01 / CAMPAIGN</span></div>
            <span class="open-hint">{t('home.brief.openQuests')}<svg class="ico ico-sm"><use href="#i-arrow"/></svg></span>
          </div>
          {#if qData.total > 0}
            <span class="task-watermark" aria-hidden="true">{qData.done}</span>
            <div class="task-main">
              <div class="task-count">
                <div class="task-num"><b>{qData.done}</b><span>/ {qData.total}</span></div>
                <div class="task-caption">{t('home.brief.completed')}<i></i>{t('home.brief.shareDone', { p: qPct })}</div>
              </div>
              <div class="ring-wrap" aria-hidden="true"><div class="ring" style={`--p:${qPct}%`}><div class="ring-in"><b>{qPct}</b><small>%</small></div></div></div>
            </div>
            <div class="segbar" aria-hidden="true">
              {#each qData.segs as s (s.cls)}<i class={s.cls} style={`--n:${s.n}`}></i>{/each}
            </div>
            <div class="legend">
              <span><i class="q-done"></i>{t('quests.st.Success')} <b>{qData.done}</b></span>
              <span><i class="q-fin"></i>{t('quests.st.AvailableForFinish')} <b>{qData.fin}</b></span>
              <span><i class="q-run"></i>{t('quests.st.Started')} <b>{qData.run}</b></span>
              <span><i class="q-ava"></i>{t('quests.st.AvailableForStart')} <b>{qData.ava}</b></span>
              <span><i class="q-lock"></i>{t('quests.st.Locked')} <b>{qData.lock}</b></span>
            </div>
            {#if qData.fin > 0 && qData.finFirst}
              <div class="task-foot">
                <span class="ready-tag"><svg class="ico ico-sm"><use href="#i-check"/></svg>{t('home.brief.readyToTurnIn', { n: qData.fin })}</span>
                <div class="next"><span>{t('home.brief.upNext')}</span><strong>{qData.finFirst}</strong></div>
                <span class="go" aria-hidden="true"><svg class="ico ico-sm"><use href="#i-ne"/></svg></span>
              </div>
            {/if}
          {:else}
            <div class="t-none">—</div>
          {/if}
        </button>

        <section class="card operator">
          <span class="op-watermark" aria-hidden="true">{heroInitial}</span>
          <div class="card-head">
            <div class="card-title"><span class="title-ic tint-violet"><svg class="ico ico-lg"><use href="#i-user"/></svg></span><h2>{t('home.brief.operator')}</h2></div>
            <span class="loaded"><i></i>{metaText}</span>
          </div>
          {#if hero}
            <div class="op-body">
              <div class="medallion" aria-hidden="true"><div class="medal-in"><span class="monogram">{heroInitial}</span></div><span class="medal-status"></span></div>
              <div class="op-info">
                <div class="op-overline">{t('home.hero.label')}</div>
                <div class="op-name">
                  <h3>{hero.nickname}</h3>
                  <PhxDropdown value={currentId} options={ddOptions} label={t('home.hero.label')} bare disabled={saving} onchange={(v) => void onPick(v)} />
                </div>
                <div class="tags">
                  <span class="tag gold">{t('home.hero.levelOnly', { n: hero.level })}</span>
                  {#if hero.side}<span class="tag blue">{hero.side}</span>{/if}
                  {#if hero.gameVersion}<span class="tag plain">SPT {hero.gameVersion}</span>{/if}
                </div>
              </div>
            </div>
            <div class="wallet">
              <div><small><i></i>{t('home.hero.rub')}</small><b>{hero.rub}</b></div>
              <div><small><i></i>{t('home.hero.usd')}</small><b>{hero.usd}</b></div>
              <div><small><i></i>{t('home.hero.eur')}</small><b>{hero.eur}</b></div>
            </div>
          {:else}
            <div class="t-none">—</div>
          {/if}
        </section>

        <button type="button" class="card link mini hideout" onclick={() => void goto(resolve('/hideout'))}>
          <div class="card-head">
            <div class="card-title"><span class="title-ic tint-violet"><svg class="ico"><use href="#i-home"/></svg></span><h2>{t('home.tile.hideout')}</h2></div>
            <svg class="ico ico-sm mini-arrow"><use href="#i-ne"/></svg>
          </div>
          {#if hideoutRows.length > 0}
            <div class="focus-row">
              <div class="big-stat"><b>{hideoutMaxed.done}</b><span>/ {hideoutMaxed.total}</span><small>{t('home.maxed')}</small></div>
              <div class="station-lights" aria-hidden="true">
                {#each hideoutRows as h (h.name)}<i class:lit={h.maxLevel > 0 && h.level >= h.maxLevel}></i>{/each}
              </div>
            </div>
            <div class="track" aria-hidden="true"><i style={`width:${hideoutMaxed.total > 0 ? Math.round((hideoutMaxed.done / hideoutMaxed.total) * 100) : 0}%`}></i></div>
            <div class="mini-foot">
              {#if hideoutNext}
                <span>{t('home.hideout.next')}</span><b>{hideoutNext}</b>
              {:else}
                <b>{t('home.maxed')} · {hideoutMaxed.done} / {hideoutMaxed.total}</b>
              {/if}
            </div>
          {:else}
            <div class="t-none">—</div>
          {/if}
        </button>

        <button type="button" class="card link mini traders" onclick={() => void goto(resolve('/traders'))}>
          <div class="card-head">
            <div class="card-title"><span class="title-ic tint-blue"><svg class="ico"><use href="#i-bag"/></svg></span><h2>{t('home.brief.traders')}</h2></div>
            <svg class="ico ico-sm mini-arrow"><use href="#i-ne"/></svg>
          </div>
          {#if traderRows.length > 0}
            <div class="focus-row">
              <div class="big-stat"><b>{traderCoreMaxed}</b><span>/ {traderRows.length}</span><small>{t('home.maxed')}</small></div>
              <span class="code">LOYALTY</span>
            </div>
            <div class="crew">
              {#each traderRows as tr (tr.nickname)}
                <div class="member" class:full={tr.maxLevel > 0 && tr.level >= tr.maxLevel} aria-label={`${tr.nickname} ${tr.level}/${tr.maxLevel}`}>
                  <span class="face">{shortName(tr.nickname)}</span><small>{tr.level}/{tr.maxLevel}</small>
                </div>
              {/each}
            </div>
          {:else}
            <div class="t-none">—</div>
          {/if}
        </button>

        <button type="button" class="card link mini skills" onclick={() => void goto(resolve('/skills'))}>
          <div class="card-head">
            <div class="card-title"><span class="title-ic tint-gold"><svg class="ico"><use href="#i-spark"/></svg></span><h2>{t('home.tile.skills')}</h2></div>
            <svg class="ico ico-sm mini-arrow"><use href="#i-ne"/></svg>
          </div>
          {#if skillRows.length > 0}
            <div class="skill-rows">
              {#each skillRows as sk (sk.name)}
                <div class="skill-line"><span>{sk.name}</span><b>{sk.pct}%</b><i style={`--w:${sk.pct}%`}></i></div>
              {/each}
            </div>
            <div class="mini-foot"><span>{t('home.skills.avg')}</span><b>{skillAvg ?? '—'}%</b></div>
          {:else}
            <div class="t-none">—</div>
          {/if}
        </button>

        <button type="button" class="card link mini health" onclick={() => void goto(resolve('/health'))}>
          <div class="card-head">
            <div class="card-title"><span class="title-ic tint-green"><svg class="ico"><use href="#i-heart"/></svg></span><h2>{t('home.tile.health')}</h2></div>
            <svg class="ico ico-sm mini-arrow"><use href="#i-ne"/></svg>
          </div>
          {#if hpRows.length > 0}
            <div class="focus-row">
              <div class="big-stat" class:good={hpIssues.length === 0}><b>{hpIssues.length}</b><span>{t('home.brief.healthAttention')}</span></div>
              <div class="health-cells" aria-hidden="true">
                {#each hpRows as h (h.key)}<i class={h.cls === '' ? 'ok' : h.cls} style={`height:${healthBarHeight(h.pct)}px`}></i>{/each}
              </div>
            </div>
            <div class="health-alerts">
              {#each hpIssues.slice(0, 2) as h (h.key)}
                <span class="vital-chip"><i style={`background:var(--phx-${h.cls === 'bad' ? 'red' : 'warn'})`}></i>{t(h.key)} <b>{h.cur}/{h.max}</b></span>
              {/each}
              {#if hpIssues.length > 2}<span class="vital-chip"><b>+{hpIssues.length - 2}</b></span>{/if}
            </div>
            <div class="mini-foot"><b>{t('home.brief.healthNormal', { n: hpRows.length - hpIssues.length })}</b></div>
          {:else}
            <div class="t-none">—</div>
          {/if}
        </button>

        <button type="button" class="card link stash" onclick={() => void goto(resolve('/stash'))}>
          <div class="card-head">
            <div class="card-title"><span class="title-ic"><svg class="ico"><use href="#i-box"/></svg></span><h2>{t('home.item.stash')}</h2></div>
            <svg class="ico ico-sm mini-arrow"><use href="#i-ne"/></svg>
          </div>
          {#if stashStats}
            <div class="stash-body">
              <div class="stash-total">
                <b>{stashStats.count}</b>
                <span>{t('home.stash.unit')}</span>
                <div class="shelf" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i><i></i></div>
              </div>
              <div class="stash-list">
                <div class="srow"><span>{t('home.stash.bonus')}</span><b class="gain">+{stashStats.bonus}</b></div>
                <div class="srow"><span>{t('home.stash.weapons')}</span><b>{stashStats.weapons}</b></div>
                <div class="srow"><span>{t('home.stash.modded')}</span><b class="gold">{stashStats.modded}</b></div>
                <div class="srow"><span>{t('home.stash.equip')}</span><b>{stashStats.equip} / {stashStats.equipTotal}</b></div>
                <div class="srow"><span>{t('home.stash.pockets')}</span><b>{stashStats.pockets} {t('home.stash.unitShort')}</b></div>
              </div>
            </div>
          {:else}
            <div class="t-none">—</div>
          {/if}
        </button>

        <section class="card shortcuts" aria-label={t('home.brief.shortcuts')}>
          <div class="shortcut-top">
            <div class="card-title"><span class="title-ic"><svg class="ico"><use href="#i-grid"/></svg></span><h2>{t('home.brief.shortcuts')}</h2></div>
            <span class="count-note">{t('home.brief.directCount', { groups: ENTRY_GROUPS.length, n: entryTotal })}</span>
          </div>
          <div class="links">
            {#each ENTRY_GROUPS as group (group.titleKey)}
              <div class="group">
                <div class="group-name"><i></i>{t(group.titleKey)}</div>
                <div class="chips">
                  {#each group.items as item (item.key)}
                    <button type="button" class="chip" onclick={() => onEntry(item)}>
                      <PhxIcon markup={ICON[item.key]} />
                      <span>{t(`home.item.${item.key}` as MessageKey)}</span>
                      {#if item.soon}<span class="soon">{t('home.soon')}</span>{/if}
                      {#if item.key === 'issues' && issueCount > 0}<span class="cnt">{issueCount}</span>{/if}
                    </button>
                  {/each}
                </div>
              </div>
            {/each}
          </div>
        </section>
      </div>
    {/if}
  </div>
</main>

<PhxIssueSheet
  open={sheetOpen}
  profileId={sheetProfileId}
  issues={sheetIssues}
  onresolve={onSheetResolve}
/>


<style>
  /* ── 开场：像一份晨报刊头，而不是四块等大统计卡 ── */
  .head { flex:none; display:flex; align-items:flex-end; justify-content:space-between; gap:24px; padding:0 2px; }
  .eyebrow { display:flex; align-items:center; gap:8px; color:var(--phx-orange); font-size:10.5px; font-weight:750; letter-spacing:.2em; text-transform:uppercase; line-height:1.2; }
  .eyebrow i { width:18px; height:1px; background:var(--phx-orange); opacity:.7; }
  h1 { margin:7px 0 0; font-size:34px; line-height:1.15; letter-spacing:-.7px; font-weight:730; }
  h1 em { font-family:Georgia,"Times New Roman",serif; font-weight:400; font-style:italic; font-size:39px; letter-spacing:-.4px; color:var(--phx-accent); margin-left:3px; text-shadow:0 0 24px color-mix(in srgb,var(--phx-accent) 24%, transparent); }
  .sub { margin:7px 0 0; color:var(--phx-text-2); font-size:12.5px; letter-spacing:.15px; }
  .head-right { display:flex; flex-direction:column; align-items:flex-end; gap:10px; }
  .actions { display:flex; align-items:center; gap:8px; }
  .pill { display:inline-flex; align-items:center; gap:7px; height:34px; padding:0 13px; border-radius:17px; font-size:11.5px; font-weight:650; white-space:nowrap; transition:background var(--phx-dur-fast),border-color var(--phx-dur-fast),transform var(--phx-dur-fast); }
  .pill:active,.save:active { transform:translateY(1px); }
  .alert-pill { color:var(--phx-warn); background:var(--phx-warn-bg); border:1px solid var(--phx-warn-bd); }
  .alert-pill:hover { background:color-mix(in srgb,var(--phx-warn-bg) 76%, var(--phx-warn) 10%); }
  .pulse { position:relative; width:6px; height:6px; border-radius:50%; background:var(--phx-warn); flex:none; }
  .pulse::after { content:""; position:absolute; inset:-4px; border-radius:50%; border:1px solid var(--phx-warn); opacity:.55; animation:ping 2.4s var(--phx-ease-out) infinite; }
  .ghost-btn { height:34px; padding:0 13px; border-radius:9px; display:inline-flex; align-items:center; gap:6px; color:var(--phx-text-2); background:var(--phx-fill-tertiary); border:1px solid var(--phx-sep); font-size:11.5px; font-weight:600; white-space:nowrap; transition:background var(--phx-dur-fast),color var(--phx-dur-fast); }
  .ghost-btn:hover { color:var(--phx-text); background:var(--phx-fill-quaternary); }
  .save { height:34px; padding:0 15px; border-radius:9px; display:inline-flex; align-items:center; gap:6px; color:var(--skin-accent-ink); -webkit-text-fill-color:var(--skin-accent-ink); background:linear-gradient(180deg,color-mix(in srgb,var(--phx-accent) 86%, var(--phx-text)),var(--phx-accent)); font-size:11.5px; font-weight:750; letter-spacing:.03em; box-shadow:0 6px 18px color-mix(in srgb,var(--phx-accent) 18%, transparent),inset 0 1px 0 color-mix(in srgb,var(--phx-text) 42%, transparent); transition:filter var(--phx-dur-fast),transform var(--phx-dur-fast); }
  .save:hover { filter:brightness(1.07); }

  /* ── 便当保留，但每块有明确主次：一条战役、一个行动者、四台仪表、两条索引 ── */
  .board { flex:1; min-height:0; display:grid; grid-template-columns:repeat(12,minmax(0,1fr)); grid-template-rows:minmax(0,1.3fr) minmax(0,1fr) minmax(0,.92fr); gap:16px; }
  .card { position:relative; min-width:0; min-height:0; overflow:hidden; border-radius:var(--phx-r-card); border:1px solid var(--phx-sep); background:linear-gradient(155deg,color-mix(in srgb,var(--phx-surface-2) 94%, var(--phx-surface)) 0%,var(--phx-surface-2) 48%,color-mix(in srgb,var(--phx-surface-2) 88%,var(--phx-win-bg)) 100%); box-shadow:0 10px 28px color-mix(in srgb,var(--phx-win-bg) 34%, transparent),inset 0 1px 0 var(--phx-fill-tertiary); transition:transform var(--phx-dur-norm) var(--phx-ease-out),border-color var(--phx-dur-norm),background var(--phx-dur-norm); }
  .card.link { cursor:pointer; }
  .card.link:hover { transform:translateY(-2px); border-color:var(--phx-sep-strong); }
  .card.link:focus-visible { outline:none; box-shadow:0 0 0 2px var(--phx-win-bg),0 0 0 4px var(--phx-accent); }
  .ico { width:15px; height:15px; fill:none; stroke:currentColor; stroke-width:1.9; stroke-linecap:round; stroke-linejoin:round; flex:none; }
  .ico-sm { width:13px; height:13px; }
  .ico-lg { width:17px; height:17px; }
  .title-ic { width:28px; height:28px; display:grid; place-items:center; border-radius:8px; flex:none; }
  /* 图标只认当前主题强调色；绿/黄/红保留给数据状态，不再作为分类装饰。 */
  .tint-gold, .tint-violet, .tint-blue, .tint-green { color:var(--phx-accent); background:var(--phx-accent-dim); box-shadow:inset 0 0 0 1px color-mix(in srgb,var(--phx-accent) 22%, transparent); }
  .card-head { display:flex; align-items:center; justify-content:space-between; gap:12px; }
  .card-title { display:flex; align-items:center; gap:9px; min-width:0; }
  .card-title h2 { margin:0; font-size:14px; font-weight:680; letter-spacing:.35px; white-space:nowrap; }
  .code { font:600 9px/1 var(--phx-font-mono); color:var(--phx-text-3); letter-spacing:.15em; white-space:nowrap; }
  .open-hint { display:inline-flex; align-items:center; gap:5px; color:var(--phx-text-3); font-size:10.5px; transition:color var(--phx-dur-fast),transform var(--phx-dur-fast); }
  .card.link:hover .open-hint { color:var(--phx-accent); transform:translateX(2px); }

  /* 01 任务推进 */
  .tasks { grid-column:span 7; padding:20px 24px 17px; display:flex; flex-direction:column; background:radial-gradient(500px 260px at 84% 6%, color-mix(in srgb,var(--phx-accent) 12%, transparent), transparent 72%),linear-gradient(150deg,color-mix(in srgb,var(--phx-surface-2) 92%, var(--phx-accent) 8%) 0%,var(--phx-surface-2) 52%,var(--phx-surface) 100%); border-color:color-mix(in srgb,var(--phx-accent) 16%, var(--phx-sep)); }
  .task-watermark { position:absolute; right:120px; bottom:-38px; font:800 190px/1 Georgia,"Times New Roman",serif; letter-spacing:-12px; color:var(--phx-fill-tertiary); pointer-events:none; }
  .tasks .card-head { position:relative; z-index:1; }
  .task-main { position:relative; z-index:1; display:flex; align-items:center; justify-content:space-between; gap:16px; margin-top:5px; }
  .task-count { display:flex; flex-direction:column; }
  .task-num { display:flex; align-items:baseline; gap:9px; height:82px; }
  .task-num b { font:600 76px/82px Georgia,"Times New Roman",serif; letter-spacing:-3px; color:var(--phx-accent); text-shadow:0 0 36px color-mix(in srgb,var(--phx-accent) 16%, transparent); }
  .task-num span { font:600 16px/1 var(--phx-font-mono); color:var(--phx-text-3); letter-spacing:-.2px; }
  .task-caption { margin-top:-2px; display:flex; align-items:center; gap:7px; color:var(--phx-text-2); font-size:11.5px; letter-spacing:.15px; }
  .task-caption i { width:3px; height:3px; border-radius:50%; background:var(--phx-text-3); }
  .ring-wrap { position:relative; width:98px; height:98px; margin-right:6px; flex:none; display:grid; place-items:center; }
  .ring-wrap::before { content:""; position:absolute; inset:-7px; border-radius:50%; border:1px dashed color-mix(in srgb,var(--phx-accent) 30%, transparent); animation:turn 30s linear infinite; }
  .ring-wrap::after { content:""; position:absolute; inset:-7px; border-radius:50%; background:conic-gradient(from 8deg,transparent 0 4%,var(--phx-accent) 4.5% 5%,transparent 5.5% 100%); opacity:.95; }
  .ring { width:98px; height:98px; border-radius:50%; background:conic-gradient(var(--phx-accent) var(--p),color-mix(in srgb,var(--phx-fill-quaternary) 80%, transparent) 0); display:grid; place-items:center; box-shadow:0 0 28px color-mix(in srgb,var(--phx-accent) 12%, transparent); }
  .ring-in { width:82px; height:82px; border-radius:50%; display:flex; align-items:baseline; justify-content:center; gap:1px; padding-top:26px; background:radial-gradient(circle at 40% 30%,color-mix(in srgb,var(--phx-surface-2) 88%, var(--phx-accent) 12%),var(--phx-surface) 72%); box-shadow:inset 0 0 0 1px var(--phx-sep); }
  .ring-in b { font:650 24px/1 var(--phx-font-mono); letter-spacing:-1.2px; color:var(--phx-text); }
  .ring-in small { font:600 10px/1 var(--phx-font-mono); color:var(--phx-text-2); }
  .segbar { position:relative; z-index:1; display:flex; gap:3px; height:9px; margin-top:8px; }
  .segbar i { display:block; height:100%; border-radius:5px; flex:var(--n,1) 1 0; min-width:4px; opacity:.92; }
  .q-done { background:var(--phx-green); } .q-fin { background:var(--phx-warn); box-shadow:0 0 12px color-mix(in srgb,var(--phx-warn) 36%, transparent); animation:breathe 3.2s ease-in-out infinite; }
  .q-run { background:var(--phx-accent); } .q-ava { background:var(--phx-orange); } .q-lock { background:var(--phx-fill-secondary); }
  .legend { position:relative; z-index:1; display:flex; align-items:center; justify-content:space-between; gap:8px; margin-top:9px; color:var(--phx-text-2); font-size:11px; white-space:nowrap; }
  .legend span { display:inline-flex; align-items:center; gap:6px; }
  .legend i { width:5px; height:5px; border-radius:50%; flex:none; }
  .legend b { font:600 11px var(--phx-font-mono); color:var(--phx-text); margin-left:1px; }
  .task-foot { position:relative; z-index:1; margin-top:auto; padding-top:10px; border-top:1px solid var(--phx-sep); display:flex; align-items:center; gap:12px; min-height:42px; }
  .ready-tag { display:inline-flex; align-items:center; gap:6px; height:28px; padding:0 9px; border-radius:7px; background:var(--phx-warn-bg); border:1px solid color-mix(in srgb,var(--phx-warn) 24%, transparent); color:var(--phx-warn); font-size:10.5px; font-weight:650; white-space:nowrap; flex:none; }
  .next { display:flex; align-items:baseline; gap:9px; min-width:0; flex:1; }
  .next span { color:var(--phx-text-3); font-size:10.5px; white-space:nowrap; }
  .next strong { color:var(--phx-text); font-size:12px; font-weight:620; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; letter-spacing:.15px; }
  .go { width:26px; height:26px; display:grid; place-items:center; border-radius:50%; background:var(--phx-fill-tertiary); border:1px solid var(--phx-sep); color:var(--phx-text-2); flex:none; transition:background var(--phx-dur-fast),color var(--phx-dur-fast); }
  .tasks:hover .go { background:var(--phx-accent); border-color:var(--phx-accent); color:var(--skin-accent-ink); }

  /* 02 行动者档案：把旧版横条头像升级为一张有身份感的角色卡。 */
  .operator { grid-column:span 5; padding:20px 22px 17px; display:flex; flex-direction:column; background:radial-gradient(360px 260px at 10% 18%, color-mix(in srgb,var(--phx-accent) 13%, transparent), transparent 72%),radial-gradient(360px 260px at 100% 0%, color-mix(in srgb,var(--phx-orange) 15%, transparent), transparent 70%),linear-gradient(150deg,color-mix(in srgb,var(--phx-surface-2) 92%, var(--phx-accent) 8%) 0%,var(--phx-surface-2) 56%,var(--phx-surface) 100%); border-color:color-mix(in srgb,var(--phx-accent) 18%, var(--phx-sep)); }
  .op-watermark { position:absolute; right:-8px; top:8px; font:italic 800 236px/1 Georgia,"Times New Roman",serif; color:var(--phx-fill-tertiary); transform:rotate(5deg); pointer-events:none; }
  .operator::after { content:""; position:absolute; right:-42px; top:-76px; width:250px; height:250px; border-radius:50%; border:1px solid color-mix(in srgb,var(--phx-orange) 20%, transparent); box-shadow:0 0 0 22px color-mix(in srgb,var(--phx-orange) 3%, transparent),0 0 0 44px color-mix(in srgb,var(--phx-orange) 2%, transparent); pointer-events:none; }
  .operator .card-head,.op-body,.wallet { position:relative; z-index:1; }
  .loaded { display:inline-flex; align-items:center; gap:6px; color:var(--phx-text-3); font-size:10px; white-space:nowrap; }
  .loaded i { width:5px; height:5px; border-radius:50%; background:var(--phx-green); box-shadow:0 0 8px color-mix(in srgb,var(--phx-green) 48%, transparent); }
  .op-body { display:flex; align-items:center; gap:18px; flex:1; min-height:0; margin-top:1px; }
  .medallion { position:relative; width:112px; height:112px; padding:2px; border-radius:50%; flex:none; background:conic-gradient(from 210deg,var(--phx-accent),color-mix(in srgb,var(--phx-accent) 35%, var(--phx-orange)) 28%,color-mix(in srgb,var(--phx-accent) 50%, var(--phx-surface)) 48%,var(--phx-orange) 72%,var(--phx-accent)); box-shadow:0 0 32px color-mix(in srgb,var(--phx-accent) 18%, transparent),0 10px 24px var(--phx-win-bg); transform:rotate(-2deg); }
  .medallion::before { content:""; position:absolute; inset:-7px; border-radius:50%; border:1px solid color-mix(in srgb,var(--phx-accent) 24%, transparent); }
  .medallion::after { content:""; position:absolute; inset:6px; border-radius:50%; border:1px solid color-mix(in srgb,var(--phx-accent) 32%, transparent); pointer-events:none; }
  .medal-in { width:100%; height:100%; border-radius:50%; display:grid; place-items:center; background:radial-gradient(circle at 32% 25%,color-mix(in srgb,var(--phx-accent) 17%, var(--phx-surface-2)) 0%,var(--phx-win-bg) 66%); box-shadow:inset 0 0 24px var(--phx-win-bg); transform:rotate(2deg); overflow:hidden; position:relative; }
  .medal-in::before { content:""; position:absolute; inset:0; background:repeating-conic-gradient(from 0deg,color-mix(in srgb,var(--phx-accent) 13%, transparent) 0 1deg,transparent 1deg 15deg); -webkit-mask-image:radial-gradient(transparent 0 67%,var(--phx-win-bg) 69%); mask-image:radial-gradient(transparent 0 67%,var(--phx-win-bg) 69%); }
  .monogram { position:relative; font:italic 400 57px/1 Georgia,"Times New Roman",serif; letter-spacing:-4px; padding-right:3px; background:linear-gradient(180deg,color-mix(in srgb,var(--phx-accent) 54%, var(--phx-text)),var(--phx-accent) 58%,color-mix(in srgb,var(--phx-accent) 68%, var(--phx-orange))); -webkit-background-clip:text; background-clip:text; color:transparent; filter:drop-shadow(0 5px 8px var(--phx-win-bg)); }
  .medal-status { position:absolute; right:3px; bottom:5px; width:13px; height:13px; border-radius:50%; background:var(--phx-green); border:3px solid var(--phx-surface-2); box-shadow:0 0 8px color-mix(in srgb,var(--phx-green) 45%, transparent); z-index:2; }
  .op-info { min-width:0; flex:1; }
  .op-overline { color:var(--phx-text-3); font-size:10px; letter-spacing:.12em; margin-bottom:1px; }
  .op-name { display:flex; align-items:center; gap:7px; }
  .op-name h3 { margin:0; font:600 34px/1.22 Georgia,"Times New Roman",serif; letter-spacing:-.3px; color:var(--phx-text); text-shadow:0 3px 14px var(--phx-win-bg); }
  .op-name :global(.dd) { display:flex; align-items:center; }
  .op-name :global(.dd-btn) { width:24px; height:24px; min-width:0; padding:0; display:grid; place-items:center; border-radius:7px; color:var(--phx-text-2); background:var(--phx-fill-tertiary); box-shadow:inset 0 0 0 1px var(--phx-sep); transition:background var(--phx-dur-fast),color var(--phx-dur-fast); }
  .op-name :global(.dd-btn:hover:not(:disabled)) { color:var(--phx-text); background:var(--phx-fill-quaternary); }
  .op-name :global(.dd-btn .dd-val) { display:none; }
  .op-name :global(.dd-btn .arr) { width:10px; height:10px; }
  .tags { display:flex; flex-wrap:wrap; gap:5px; margin-top:7px; }
  .tag { display:inline-flex; align-items:center; height:22px; padding:0 8px; border-radius:6px; font-size:10px; font-weight:650; letter-spacing:.03em; white-space:nowrap; }
  .tag.gold { color:var(--phx-warn); background:var(--phx-warn-bg); border:1px solid color-mix(in srgb,var(--phx-warn) 22%, transparent); }
  .tag.blue { color:var(--phx-accent); background:var(--phx-accent-dim); border:1px solid color-mix(in srgb,var(--phx-accent) 24%, transparent); }
  .tag.plain { color:var(--phx-text-2); background:var(--phx-fill-tertiary); border:1px solid var(--phx-sep); }
  .wallet { display:grid; grid-template-columns:1.12fr 1fr 1fr; gap:0; margin-top:2px; padding:9px 4px; border-radius:10px; background:color-mix(in srgb,var(--phx-win-bg) 62%, transparent); border:1px solid var(--phx-sep); box-shadow:inset 0 1px 6px color-mix(in srgb,var(--phx-win-bg) 50%, transparent); }
  .wallet > div { padding:0 11px; min-width:0; }
  .wallet > div + div { border-left:1px solid var(--phx-sep); }
  .wallet small { display:flex; align-items:center; gap:4px; color:var(--phx-text-3); font-size:9.5px; letter-spacing:.08em; line-height:1.2; }
  .wallet small i { width:4px; height:4px; border-radius:50%; background:var(--phx-text-3); }
  .wallet b { display:block; margin-top:3px; color:var(--phx-text); font:600 15.5px/1.1 var(--phx-font-mono); letter-spacing:-.45px; white-space:nowrap; font-variant-numeric:tabular-nums; }
  .wallet > div:first-child b { color:var(--phx-warn); }
  .wallet > div:nth-child(2) b { color:var(--phx-green); }
  .wallet > div:nth-child(3) b { color:var(--phx-orange); }

  /* 03–06 四台仪表 */
  .mini { padding:16px 17px 14px; display:flex; flex-direction:column; }
  .mini .code { font-size:8.5px; }
  .mini-arrow { color:var(--phx-text-3); transition:color var(--phx-dur-fast),transform var(--phx-dur-fast); }
  .card.link:hover .mini-arrow { color:var(--phx-text); transform:translate(2px,-2px); }
  .hideout { grid-column:span 3; background:radial-gradient(260px 160px at 96% 0%, color-mix(in srgb,var(--phx-orange) 10%, transparent), transparent 72%),linear-gradient(155deg,var(--phx-surface-2),color-mix(in srgb,var(--phx-surface-2) 88%, var(--phx-win-bg))); }
  .focus-row { display:flex; align-items:center; justify-content:space-between; gap:8px; margin-top:10px; }
  .big-stat { display:flex; align-items:baseline; gap:6px; }
  .big-stat b { font:600 50px/.92 Georgia,"Times New Roman",serif; letter-spacing:-2px; background:linear-gradient(180deg,color-mix(in srgb,var(--phx-yellow) 65%, var(--phx-text)),var(--phx-orange)); -webkit-background-clip:text; background-clip:text; color:transparent; }
  .big-stat span { color:var(--phx-text-2); font:600 14px/1 var(--phx-font-mono); }
  .big-stat small { color:var(--phx-text-3); font-size:10.5px; margin-left:1px; }
  .station-lights { display:flex; align-items:flex-end; gap:4px; height:32px; }
  .station-lights i { width:6px; border-radius:3px; background:var(--phx-fill-quaternary); box-shadow:inset 0 0 0 1px var(--phx-sep); }
  .station-lights i:nth-child(1){height:16px}.station-lights i:nth-child(2){height:24px}.station-lights i:nth-child(3){height:19px}.station-lights i:nth-child(4){height:30px}.station-lights i:nth-child(5){height:23px}.station-lights i:nth-child(6){height:27px}
  .station-lights i.lit { background:linear-gradient(180deg,var(--phx-yellow),var(--phx-orange)); box-shadow:0 0 10px color-mix(in srgb,var(--phx-orange) 35%, transparent); border:none; }
  .track { height:5px; border-radius:3px; background:var(--phx-fill-tertiary); overflow:hidden; margin-top:12px; }
  .track i { display:block; height:100%; width:33%; border-radius:inherit; background:linear-gradient(90deg,var(--phx-orange),var(--phx-yellow)); box-shadow:0 0 10px color-mix(in srgb,var(--phx-orange) 32%, transparent); }
  .mini-foot { margin-top:auto; display:flex; align-items:center; gap:6px; min-height:25px; padding-top:8px; border-top:1px solid var(--phx-sep); color:var(--phx-text-3); font-size:10.5px; white-space:nowrap; }
  .mini-foot b { color:var(--phx-text-2); font-weight:600; margin-left:auto; overflow:hidden; text-overflow:ellipsis; }

  .traders { grid-column:span 3; background:radial-gradient(250px 150px at 96% 0%, color-mix(in srgb,var(--phx-accent) 10%, transparent), transparent 72%),linear-gradient(155deg,var(--phx-surface-2),color-mix(in srgb,var(--phx-surface-2) 88%, var(--phx-win-bg))); }
  .traders .big-stat b { background:linear-gradient(180deg,color-mix(in srgb,var(--phx-accent) 46%, var(--phx-text)),var(--phx-accent)); -webkit-background-clip:text; background-clip:text; color:transparent; }
  .crew { display:flex; justify-content:space-between; gap:4px; margin-top:12px; }
  .member { display:flex; flex-direction:column; align-items:center; gap:5px; width:38px; }
  .face { width:32px; height:32px; border-radius:50%; display:grid; place-items:center; font:650 10.5px/1 var(--phx-font-sans); letter-spacing:.02em; color:var(--phx-text-2); background:var(--phx-fill-tertiary); border:1px solid var(--phx-sep); box-shadow:inset 0 1px 0 var(--phx-fill-tertiary); }
  .member.full .face { color:var(--phx-green); background:var(--phx-green-dim); border-color:color-mix(in srgb,var(--phx-green) 32%, transparent); box-shadow:0 0 12px color-mix(in srgb,var(--phx-green) 12%, transparent); }
  .member small { font:500 9.5px/1 var(--phx-font-mono); color:var(--phx-text-3); }
  .member.full small { color:color-mix(in srgb,var(--phx-green) 72%, var(--phx-text)); }

  .skills { grid-column:span 3; background:radial-gradient(240px 150px at 96% 0%, color-mix(in srgb,var(--phx-accent) 8%, transparent), transparent 72%),linear-gradient(155deg,var(--phx-surface-2),color-mix(in srgb,var(--phx-surface-2) 88%, var(--phx-win-bg))); }
  .skill-rows { display:flex; flex-direction:column; gap:8px; margin-top:11px; }
  .skill-line { display:grid; grid-template-columns:minmax(0,1fr) auto; gap:3px 8px; align-items:baseline; font-size:11px; }
  .skill-line span { color:var(--phx-text-2); overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .skill-line b { font:600 10.5px/1 var(--phx-font-mono); color:var(--phx-text); }
  .skill-line i { grid-column:1/-1; height:4px; border-radius:2px; background:var(--phx-fill-tertiary); overflow:hidden; }
  .skill-line i::after { content:""; display:block; height:100%; width:var(--w); border-radius:inherit; background:linear-gradient(90deg,color-mix(in srgb,var(--phx-accent) 70%, var(--phx-orange)),var(--phx-accent)); }
  .skills .mini-foot b { color:var(--phx-accent); font:600 11px var(--phx-font-mono); }

  .health { grid-column:span 3; background:radial-gradient(240px 150px at 96% 0%, color-mix(in srgb,var(--phx-green) 8%, transparent), transparent 72%),linear-gradient(155deg,var(--phx-surface-2),color-mix(in srgb,var(--phx-surface-2) 88%, var(--phx-win-bg))); }
  .health .focus-row { margin-top:12px; }
  .health .big-stat b { font-family:var(--phx-font-sans); font-size:42px; font-weight:610; letter-spacing:-2.4px; background:none; color:var(--phx-warn); text-shadow:0 0 22px color-mix(in srgb,var(--phx-warn) 22%, transparent); }
  .health .big-stat span { color:var(--phx-text-2); font:500 11px/1.35 var(--phx-font-sans); letter-spacing:0; margin-left:2px; }
  .health-cells { display:grid; grid-template-columns:repeat(9,1fr); gap:3px; align-items:end; height:34px; }
  .health-cells i { border-radius:2px; background:var(--phx-fill-secondary); opacity:.55; }
  .health-cells i.ok { background:var(--phx-green); opacity:.85; }
  .health-cells i.warn { background:var(--phx-warn); opacity:1; box-shadow:0 0 7px color-mix(in srgb,var(--phx-warn) 38%, transparent); }
  .health-cells i.bad { background:var(--phx-red); opacity:1; box-shadow:0 0 7px color-mix(in srgb,var(--phx-red) 40%, transparent); }
  .health-alerts { display:flex; flex-wrap:wrap; gap:4px 6px; margin-top:10px; }
  .vital-chip { display:inline-flex; align-items:center; gap:5px; height:22px; padding:0 7px; border-radius:6px; background:var(--phx-fill-tertiary); border:1px solid var(--phx-sep); color:var(--phx-text-2); font-size:10px; white-space:nowrap; }
  .vital-chip i { width:4px; height:4px; border-radius:50%; flex:none; }
  .vital-chip b { font:600 9.5px var(--phx-font-mono); color:var(--phx-text); }
  .health .mini-foot b { color:var(--phx-green); font-weight:600; }

  /* 07 仓库：一张小库存封面，数字与五项明细分成左右两栏。 */
  .stash { grid-column:span 4; padding:15px 18px 13px; background:radial-gradient(280px 180px at 96% 0%, color-mix(in srgb,var(--phx-orange) 9%, transparent), transparent 72%),linear-gradient(155deg,var(--phx-surface-2),color-mix(in srgb,var(--phx-surface-2) 88%, var(--phx-win-bg))); }
  .stash .title-ic { color:var(--phx-yellow); background:var(--phx-orange-dim); box-shadow:inset 0 0 0 1px color-mix(in srgb,var(--phx-orange) 20%, transparent); }
  .stash-body { display:flex; align-items:center; gap:16px; flex:1; min-height:0; margin-top:5px; }
  .stash-total { flex:none; width:118px; display:flex; flex-direction:column; }
  .stash-total b { font:600 52px/.98 Georgia,"Times New Roman",serif; letter-spacing:-2.8px; color:var(--phx-text); }
  .stash-total span { margin-top:4px; color:var(--phx-text-2); font-size:10.5px; letter-spacing:.2px; }
  .shelf { display:flex; align-items:flex-end; gap:3px; height:15px; margin-top:8px; opacity:.8; }
  .shelf i { display:block; border-radius:2px; background:var(--phx-fill-secondary); }
  .shelf i:nth-child(1){width:12px;height:9px;background:color-mix(in srgb,var(--phx-orange) 50%, var(--phx-fill-tertiary));}
  .shelf i:nth-child(2){width:6px;height:14px;background:color-mix(in srgb,var(--phx-accent) 42%, var(--phx-fill-tertiary));}
  .shelf i:nth-child(3){width:16px;height:11px;background:var(--phx-fill-secondary);}
  .shelf i:nth-child(4){width:5px;height:13px;background:color-mix(in srgb,var(--phx-warn) 42%, var(--phx-fill-tertiary));}
  .shelf i:nth-child(5){width:10px;height:8px;background:var(--phx-fill-secondary);}
  .shelf i:nth-child(6){width:4px;height:15px;background:color-mix(in srgb,var(--phx-green) 35%, var(--phx-fill-tertiary));}
  .stash-list { flex:1; min-width:0; padding-left:16px; border-left:1px solid var(--phx-sep); display:flex; flex-direction:column; gap:4px; }
  .srow { display:flex; align-items:baseline; justify-content:space-between; gap:12px; min-height:16px; font-size:10.5px; }
  .srow span { color:var(--phx-text-2); white-space:nowrap; }
  .srow b { color:var(--phx-text); font:600 10.5px/1.35 var(--phx-font-mono); white-space:nowrap; }
  .srow b.gain { color:var(--phx-green); }
  .srow b.gold { color:var(--phx-warn); }

  /* 08 快捷入口：保留四组全部落地入口，不再堆成一张大表。 */
  .shortcuts { grid-column:span 8; padding:15px 18px 12px; }
  .shortcut-top { display:flex; align-items:center; justify-content:space-between; gap:12px; }
  .shortcut-top .card-title { gap:8px; }
  .shortcut-top .title-ic { width:25px; height:25px; color:var(--phx-text-2); background:var(--phx-fill-tertiary); box-shadow:inset 0 0 0 1px var(--phx-sep); }
  .count-note { color:var(--phx-text-3); font-size:10px; letter-spacing:.04em; white-space:nowrap; }
  .links { display:grid; grid-template-columns:1.12fr 1.12fr .88fr .92fr; gap:0; margin-top:9px; }
  .group { min-width:0; padding:0 12px; border-left:1px solid var(--phx-sep); }
  .group:first-child { padding-left:0; border-left:0; }
  .group:last-child { padding-right:0; }
  .group-name { display:flex; align-items:center; gap:5px; color:var(--phx-text-3); font-size:10px; font-weight:650; letter-spacing:.08em; line-height:1.3; margin-bottom:6px; }
  .group-name i { width:4px; height:4px; border-radius:1px; background:var(--phx-orange); opacity:.8; }
  .group:nth-child(2) .group-name i { background:var(--phx-accent); }
  .group:nth-child(3) .group-name i { background:var(--phx-accent); }
  .group:nth-child(4) .group-name i { background:var(--phx-green); }
  .chips { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); gap:4px; }
  .chip { display:flex; align-items:center; gap:5px; height:25px; padding:0 7px; border-radius:6px; color:var(--phx-text-2); background:color-mix(in srgb,var(--phx-fill-tertiary) 84%, transparent); border:1px solid transparent; font-size:10.5px; white-space:nowrap; min-width:0; transition:background var(--phx-dur-fast),color var(--phx-dur-fast),border-color var(--phx-dur-fast); }
  .chip :global(svg) { width:12px; height:12px; color:currentColor; opacity:.72; flex:none; }
  .chip:hover { color:var(--phx-text); background:var(--phx-fill-quaternary); border-color:var(--phx-sep); }
  .chip .soon { margin-left:auto; padding:2px 4px; border-radius:4px; color:var(--phx-text-3); background:var(--phx-fill-tertiary); font-size:8px; transform:scale(.92); }
  .chip .cnt { margin-left:auto; min-width:16px; height:16px; padding:0 4px; display:inline-grid; place-items:center; border-radius:8px; color:var(--phx-warn); background:var(--phx-warn-bg); box-shadow:inset 0 0 0 1px color-mix(in srgb,var(--phx-warn) 24%, transparent); font:650 9px/1 var(--phx-font-mono); }

  /* 生产页面根：应用壳已经提供标题栏与 dock，首页只负责自己的内容舞台。 */
  .page {
    position:relative; isolation:isolate; flex:1; min-height:0; width:100%; max-height:952px; align-self:center;
    display:flex; flex-direction:column; gap:16px; overflow:hidden;
    padding:0 max(32px, calc((100% - 1328px) / 2)) 88px;
    /* 氛围底由根壳 .shell.home 统一绘制，标题栏与页面共用一张连续背景。 */
  }
  .content { position:relative; flex:1; min-height:0; }
  .content > .board { height:100%; }
  .boot { padding:0; }
  .page button { font:inherit; color:inherit; }
  .card.link { text-align:left; }
  .alert-pill.ok { color:var(--phx-green); background:var(--phx-green-dim); border-color:color-mix(in srgb,var(--phx-green) 26%, transparent); }
  .alert-pill.ok .pulse { background:var(--phx-green); }
  .alert-pill.ok .pulse::after { border-color:var(--phx-green); }
  .t-none { display:flex; align-items:center; justify-content:center; flex:1; min-height:48px; color:var(--phx-text-3); font:500 24px/1 var(--phx-font-mono); }
  .health .big-stat.good b { color:var(--phx-green); text-shadow:0 0 22px color-mix(in srgb,var(--phx-green) 22%, transparent); }
  .chip > span:not(.cnt):not(.soon) { min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .chip .cnt { margin-left:auto; }

  @keyframes ping { 0% { transform:scale(.55); opacity:.75; } 70%,100% { transform:scale(1.6); opacity:0; } }
  @keyframes turn { to { transform:rotate(360deg); } }
  @keyframes breathe { 0%,100% { opacity:.72; } 50% { opacity:1; } }
  @keyframes enter { from { opacity:0; transform:translateY(6px); } to { opacity:1; transform:none; } }
  .head { animation:enter .36s var(--phx-ease-out) both; }
  /* backwards：结束不保留恒等 transform，避免把子级 fixed 浮层的包含块关进裁切卡片。 */
  .card { animation:enter .42s var(--phx-ease-out) backwards; }
  .tasks,.operator { animation-delay:.04s; } .hideout,.traders,.skills,.health { animation-delay:.1s; } .stash,.shortcuts { animation-delay:.16s; }
  @media (prefers-reduced-motion:reduce) { .page :global(*), .page :global(*::before), .page :global(*::after) { animation:none !important; transition:none !important; } }

  /* 默认桌面窗口 1100×816（CSS 视口）使用紧凑刻度；放大窗口后回到设计稿原刻度。 */
  @media (max-width:1250px), (max-height:880px) {
    .page { padding:0 24px 80px; gap:12px; }
    .head { gap:16px; }
    .eyebrow { font-size:10px; gap:6px; }
    .eyebrow i { width:14px; }
    h1 { margin-top:5px; font-size:29px; letter-spacing:-.5px; }
    h1 em { font-size:33px; }
    .sub { margin-top:5px; font-size:12px; }
    .head-right { gap:8px; }
    .actions { gap:8px; }
    .pill,.ghost-btn,.save { height:32px; }
    .board { gap:12px; }
    .code { display:none; }

    .tasks { padding:14px 20px 12px; }
    .task-main { margin-top:0; gap:8px; }
    .task-num { height:66px; }
    .task-num b { font-size:62px; line-height:66px; letter-spacing:-2.5px; }
    .task-num span { font-size:14px; }
    .task-caption { margin-top:0; font-size:11px; }
    .ring-wrap,.ring { width:82px; height:82px; }
    .ring-wrap { margin-right:2px; }
    .ring-wrap::before,.ring-wrap::after { inset:-5px; }
    .ring-in { width:68px; height:68px; padding-top:21px; }
    .ring-in b { font-size:20px; }
    .ring-in small { font-size:9px; }
    .task-watermark { right:98px; bottom:-27px; font-size:154px; letter-spacing:-9px; }
    .segbar { height:8px; margin-top:7px; }
    .legend { margin-top:7px; gap:4px; font-size:10.5px; }
    .legend span { gap:5px; }
    .task-foot { min-height:36px; gap:10px; padding-top:8px; }
    .ready-tag { height:26px; padding:0 8px; font-size:10px; }
    .next { gap:7px; }
    .next span { font-size:10px; }
    .next strong { font-size:11.5px; }
    .go { width:24px; height:24px; }

    .operator { padding:14px 18px 12px; }
    .op-body { gap:14px; }
    .medallion { width:90px; height:90px; }
    .medallion::before { inset:-5px; }
    .medallion::after { inset:5px; }
    .monogram { font-size:46px; letter-spacing:-3px; }
    .medal-status { right:2px; bottom:3px; width:11px; height:11px; }
    .op-overline { font-size:9.5px; margin-bottom:0; }
    .op-name { gap:5px; }
    .op-name h3 { font-size:29px; }
    .op-name :global(.dd-btn) { width:22px; height:22px; }
    .op-watermark { right:-6px; top:0; font-size:196px; }
    .tags { margin-top:5px; gap:4px; }
    .tag { height:20px; padding:0 7px; font-size:9.5px; }
    .loaded { font-size:9.5px; }
    .wallet { margin-top:0; padding:7px 2px; }
    .wallet > div { padding:0 9px; }
    .wallet small { font-size:9px; }
    .wallet b { margin-top:2px; font-size:13.5px; letter-spacing:-.55px; }

    .mini { padding:13px 14px 11px; }
    .focus-row { margin-top:8px; gap:6px; }
    .big-stat { gap:5px; }
    .big-stat b { font-size:44px; letter-spacing:-1.8px; }
    .big-stat span { font-size:12.5px; }
    .big-stat small { font-size:10px; }
    .station-lights { height:28px; gap:3px; }
    .station-lights i { width:5px; }
    .track { height:4px; margin-top:8px; }
    .mini-foot { min-height:23px; gap:5px; padding-top:6px; font-size:10px; }
    .traders .code { display:none; }
    .crew { gap:2px; margin-top:8px; }
    .member { width:34px; gap:3px; }
    .face { width:28px; height:28px; font-size:9.5px; }
    .member small { font-size:9px; }
    .skill-rows { gap:6px; margin-top:8px; }
    .skill-line { gap:2px 6px; font-size:10.5px; }
    .skill-line b { font-size:10px; }
    .skill-line i { height:4px; }
    .health .focus-row { margin-top:8px; }
    .health .big-stat b { font-size:38px; letter-spacing:-2px; }
    .health .big-stat span { font-size:10.5px; margin-left:1px; }
    .health-cells { height:28px; gap:3px; }
    .health-alerts { gap:4px; margin-top:8px; }
    .vital-chip { height:21px; gap:4px; padding:0 6px; font-size:9.5px; }
    .vital-chip b { font-size:9px; }

    .stash { padding:13px 16px 11px; }
    .stash-body { gap:14px; margin-top:2px; }
    .stash-total { width:108px; }
    .stash-total b { font-size:46px; letter-spacing:-2.2px; }
    .stash-total span { margin-top:3px; font-size:10px; }
    .shelf { height:13px; margin-top:6px; gap:3px; }
    .stash-list { gap:2px; padding-left:14px; }
    .srow { gap:8px; min-height:15px; font-size:10px; }
    .srow b { font-size:10px; }
    .shortcuts { padding:13px 16px 11px; }
    .shortcut-top .title-ic { width:25px; height:25px; }
    .count-note { font-size:9.5px; }
    .links { margin-top:7px; }
    .links { grid-template-columns:1.18fr 1.3fr .74fr .88fr; }
    .group { padding:0 8px; }
    .group:nth-child(n+3) .chips { grid-template-columns:1fr; }
    .group-name { gap:4px; margin-bottom:5px; font-size:9.5px; }
    .chips { gap:4px; }
    .chip { gap:4px; height:25px; padding:0 6px; font-size:10px; }
    /* 默认窄窗优先保证入口名称完整可读；放大窗口后恢复图标。 */
    .chip :global(svg) { display:none; }
    .chip .soon { padding:1px 3px; font-size:7.5px; }
  }

</style>
