<script lang="ts">
  // 09 仓库页：按 docs/prototypes/09 稿图逐项落地（仅 PMC；Scav 装备与口袋归 11 屏）。
  // 三子页签：仓库表（货币条 + 附加行数 + 物品表）/ 添加物品（分类树 + 列表）/ 装备槽。
  // 表格口径（非游戏方格）；modded = 模板不在服务器物品库；含 modded 时加钱区禁用并警示。
  // 保存模式：即时保存（op 列表逐条执行，Rust 侧放置引擎）——添加 / 删除成功后 refresh
  // 对账，加钱 / 附加行数本地数值已同步无需重读。武器行「检视」钮跳转检视页弹窗
  // （10 屏已落地）；「开容器」钮待容器窗落地后接入（诚实原则：不做假开关，暂不渲染）。
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { listen } from '@tauri-apps/api/event'
  import { t, type MessageKey } from '$lib/i18n/i18n.svelte'
  import { toast } from '$lib/toast.svelte'
  import {
    phxProfile,
    phxBackup,
    phxStash,
    type PhxItemLimitRow,
    type PhxItemLimitsInput,
    type PhxStashItemRow,
    type PhxStashOp,
    type PhxOrganizeOpts,
    type PhxOrganizeReport,
    type PhxBoxView
  } from '$lib/ipc'
  import PhxDialog from '$lib/components/PhxDialog.svelte'
  import PhxIcon from '$lib/components/PhxIcon.svelte'
  import PhxTooltip from '$lib/components/PhxTooltip.svelte'
  import PhxItemIcon from '$lib/components/PhxItemIcon.svelte'
  import PhxSegmented from '$lib/components/PhxSegmented.svelte'
  import PhxSwitch from '$lib/components/PhxSwitch.svelte'
  import { playSound } from '$lib/sound'
  import { navIntent } from '$lib/nav'
  import { fade, fly } from 'svelte/transition'
  import { cubicIn } from 'svelte/easing'
  import { springOut } from '$lib/motion'
  import {
    anchorFromRect,
    ghostBox,
    gridGeometry,
    gridRectsOverlap,
    itemWithinGrid,
    passedDragThreshold,
    predictGridDrop
  } from '$lib/stashGrid'
  import {
    classifyTransferDrop,
    type TransferRequest,
    type TransferSource,
    type TransferTarget
  } from '$lib/stashTransfer'

  /** reduced-motion 双通道：系统偏好或项目设置任一命中 → 动效时长归零 */
  function reduceMotion(): boolean {
    if (typeof window === 'undefined') return false
    return (
      window.matchMedia('(prefers-reduced-motion: reduce)').matches ||
      document.documentElement.classList.contains('phx-reduced-motion')
    )
  }

  /** 骨架屏行序号生成 */
  const skRows = (n: number) => [...Array(n).keys()]

  const ICON = {
    search: '<circle cx="11" cy="11" r="6.5"/><path d="m20 20-3.8-3.8"/>',
    warn: '<path d="M12 3.5 22 20H2L12 3.5Z"/><path d="M12 10v4.5"/><circle cx="12" cy="17.2" r=".4" fill="currentColor"/>',
    plus: '<path d="M5 12h14M12 5v14"/>',
    trash: '<path d="M4 7h16M9 7V5h6v2m-8 0 1 13h8l1-13"/>',
    // 取出到仓库：纸箱出口（向上离开容器）
    out: '<path d="M12 4v9m0-9-3 3m3-3 3 3"/><path d="M5 14v5h14v-5"/>'
  }

  /** 三货币（tpl 与 Rust 侧常量对应；稿图胶囊序 ₽ / € / $） */
  const MONEY: Array<{ tpl: string; sym: string; get: () => number; add: number }> = [
    { tpl: '5449016a4bdc2d6f028b456f', sym: '₽', get: () => rubles, add: 100000 },
    { tpl: '569668774bdc2da2298b4568', sym: '€', get: () => euros, add: 10000 },
    { tpl: '5696686a4bdc2da3298b456a', sym: '$', get: () => dollars, add: 10000 }
  ]

  type Seg = 'stash' | 'add' | 'equip'

  /** 两个大额加钱按钮作用于哪种货币（记住上次的选择；写死卢布是旧实现，
   *  玩家要加欧元得先加卢布再加去买，2026-12-03 反馈） */
  const MONEY_PICK_KEY = 'phx.money.pick'
  let moneyPick = $state('5449016a4bdc2d6f028b456f')
  const moneySym = $derived(MONEY.find((m) => m.tpl === moneyPick)?.sym ?? '₽')
  let moneyCustom = $state('')

  function pickMoney(tpl: string): void {
    playSound('ui')
    moneyPick = tpl
    try {
      localStorage.setItem(MONEY_PICK_KEY, tpl)
    } catch {
      /* 本地存不进去就当不记住，不影响加钱 */
    }
  }

  let currentId = $state('')
  /** 后端投影的父级身份：顶层网格/打开容器的 fromParentId、口袋与特殊槽的 toParentId。 */
  let stashId = $state('')
  let pocketsId = $state('')
  let items = $state<PhxStashItemRow[]>([])
  let equipment = $state<{ slot: string; item: PhxStashItemRow | null }[]>([])
  let pockets = $state<PhxStashItemRow[]>([])
  /** SPT 5 模板声明的 SpecialSlot*（含存档遗留槽）：独立槽位，不参与仓库网格/普通口袋/批量清装备。 */
  let specialSlots = $state<{ slot: string; item: PhxStashItemRow | null }[]>([])
  /** 选中的特殊槽物品 id；用 id 而不是槽名，换槽/互换后选中仍跟随同一件物品。 */
  let spSel = $state('')
  let categories = $state<{ id: string; name: string; parentId: string | null }[]>([])
  let addable = $state<
    {
      tpl: string
      name: string
      shortName: string
      desc: string
      categoryId: string
      w: number
      h: number
      limit?: PhxItemLimitRow
    }[]
  >([])
  /** 添加物品的目标：仓库网格 / 口袋（口袋格是 1×1，只列 1×1 物品） */
  let addTarget = $state<'stash' | 'pocket'>('stash')
  /** 一次添加几件（1..9999）：后端按堆叠上限自动拆行，口袋只放 1 件 */
  let addCount = $state(1)
  /** 添加新物品时的余量草稿；与下方选中物品的编辑共用同一套字段校验与写盘操作。 */
  let addLimitTpl = $state('')
  let limitMeta = $state<PhxItemLimitRow | null>(null)
  let limitCurrent = $state('')
  let limitMaximum = $state('')
  let limitError = $state('')
  /** 弹匣 / 弹药包是否按模板默认弹种装满（关掉 = 只加空壳） */
  let fillAmmo = $state(true)
  /** 口袋格名：口袋模板的四个 1×1 格（pocket1..pocket4） */
  const POCKET_CELLS = ['pocket1', 'pocket2', 'pocket3', 'pocket4']
  /** 打开中的容器（容器内物品移动）：格子尺寸与子件都来自后端 `stash_box` */
  let boxView = $state<PhxBoxView | null>(null)
  let boxBusy = $state(false)
  /** 容器里被选中的子件 id（点物品 → 点空格 = 挪过去） */
  let boxSel = $state('')
/** 容器格子的下标数组。用真实下标，不能用 Array(n) 的元素（那是 empty，取出来会变 NaN） */
const boxCells = $derived(boxView ? [...Array(boxView.rows * boxView.cols).keys()] : [])
  /** 容器内越界旧数据不进显式轨道层，避免隐式行列挤歪其他子件。 */
  const boxPlaceable = $derived(
    boxView
      ? boxView.items.filter((it) => itemWithinGrid(it, boxView!.cols, boxView!.rows, it.rot))
      : []
  )
  let boxErr = $state('')
  /** 容器内整理：正在算 / 上一次整理的结果提示 */
  let boxTidy = $state(false)
  let boxNote = $state('')
  /** 容器内拖拽态：来源 id、指针/抓取锚点、当前预览朝向；资格与落点交给 stashGrid。 */
  let boxDrag = $state('')
  let boxDragRot = $state(false)
  let boxDragAnchor = $state({ x: 0.5, y: 0.5 })
  let boxDragPos = $state<{ x: number; y: number } | null>(null)
  let boxDragMoved = $state(false)
  let boxStageEl = $state<HTMLDivElement | null>(null)
  let boxCardEl = $state<HTMLDivElement | null>(null)
  /** 从容器里拖出并离开悬浮窗后保持隐藏，直到松手；否则回到原区域会再次挡住落点。 */
  let boxDragDetached = $state(false)
  /** 悬浮容器的标题栏拖动位置；null = 原来的居中位置。 */
  let boxFloat = $state<{ x: number; y: number } | null>(null)
  let boxFloatPointerId = -1
  let boxFloatEl: HTMLElement | null = null
  let boxFloatStart = { x: 0, y: 0, left: 0, top: 0, width: 0, height: 0 }
  let boxFloatMoved = false
  let boxPointerId = -1
  let boxDragEl: HTMLElement | null = null
  let boxStart = { x: 0, y: 0 }
  let rubles = $state(0)
  let dollars = $state(0)
  let euros = $state(0)
  let bonusRows = $state(0)
  let hasModded = $state(false)
  /** 仓库网格尺寸（0 = 服务器没给，退回列表视图） */
  let stashCols = $state(0)
  let stashRows = $state(0)
  let loaded = $state(false)
  /** 首次加载中：骨架屏缓冲；数据到位或确认无档案后关闭 */
  let booting = $state(true)
  let saving = $state(false)
  let seg = $state<Seg>('stash')
  /** 仓库主区视图：格子（默认，稿图 09 屏）/ 列表（表格，便于批量找 id） */
  let viewMode = $state<'grid' | 'list'>('grid')
  /** 单格物品只放缩写：取名称首段（空格/括号前）最多 6 个字 */
  function shortOf(name: string): string {
    const head = name.split(/[\s(（]/)[0] ?? name
    return head.slice(0, 6)
  }

  let fName = $state('')
  let fId = $state('')
  let aName = $state('')
  let aDesc = $state(false)
  let curCat = $state('')
  /** 确认弹层（删单件 / 清空仓库 / 清空装备共用） */
  let dlgOpen = $state(false)
  let dlgKind = $state<'one' | 'stash' | 'equip'>('one')
  let dlgId = $state('')

  /**
   * 真实 handbook 是**多根**树（实测 14 个顶层：装备/武器/弹药/交换用物品…，最多三层），
   * 旧实现只认「唯一根」的子树，把其他 13 个根整个丢掉（事故：仓库分类只剩「装备」的 10 个子类）。
   * 这里：无 parentId 的都算顶层，子级按 parentId 递归挂载，与参考编辑器 TreeView 口径一致。
   */
  const topCats = $derived(categories.filter((c) => !c.parentId))
  const subsOf = (topId: string) => categories.filter((c) => c.parentId === topId)
  /** 分类显示名：BSG 没给本地化名的分类（如护甲插板材料桶）一律显示「其他」，绝不显示 hex Id */
  const catLabel = (c: { name: string }) => c.name || t('stash.tree.other')
  /** 选中分类的整棵子树（含自己）：挂在子级/孙级上的物品，选中父级也要能看到 */
  const catScope = (id: string): string[] => {
    const out = [id]
    for (let i = 0; i < out.length; i++) {
      const pid = out[i]
      for (const c of categories) if (c.parentId === pid && !out.includes(c.id)) out.push(c.id)
    }
    return out
  }

  /** 当前分类的可添加列表；选中根分类 = 全部物品（稿图「全部物品」语义） */
  const visAddable = $derived.by(() => {
    const q = aName.trim().toLowerCase()
    return addable.filter((a) => {
      // 加到口袋时只列 1×1 的物品：口袋格就是 1×1，多格物品后端会直接拒绝
      if (addTarget === 'pocket' && (a.w !== 1 || a.h !== 1)) return false
      // 空 curCat = 「全部物品」；否则按整棵子树匹配（父级分类也要带出子级物品）
      if (curCat && !catScope(curCat).includes(a.categoryId)) return false
      if (!q) return true
      // 名称 / 短名（M4A1）/ 模板 id 三者都命中，中文名与英文缩写都能搜
      return (
        a.name.toLowerCase().includes(q) ||
        a.shortName.toLowerCase().includes(q) ||
        a.tpl.toLowerCase().includes(q) ||
        (aDesc && a.desc.toLowerCase().includes(q))
      )
    })
  })

  const visItems = $derived.by(() => {
    const q = fName.trim().toLowerCase()
    const kid = fId.trim().toLowerCase()
    return items.filter(
      (it) =>
        (!q || it.name.toLowerCase().includes(q)) && (!kid || it.tpl.toLowerCase().includes(kid))
    )
  })
  const moddedCount = $derived(visItems.filter((i) => i.modded).length)
  /** 有格位的物品（容器内子件 x = -1，不参与格子绘制） */
  const placed = $derived(visItems.filter((i) => i.x >= 0 && i.y >= 0))
  /** 只把尺寸与坐标都落在显式网格内的物品交给物品层：异常旧数据不能撑出隐式轨道挤歪整张仓库。 */
  const placeable = $derived(
    placed.filter((it) => itemWithinGrid(it, stashCols, stashRows, it.rot))
  )
  /** 格子视图可用：档案给出了网格尺寸且至少一件物品有坐标 */
  const canGrid = $derived(stashCols > 0 && stashRows > 0)
  /** 格子视图里被点选的物品（点一下选中，再决定检视/删除，避免误触） */
  let selId = $state('')
  /** 同格拖动摆放：dragId 非空表示正在拖某件物品；落点只由 stashGrid 纯函数预测。 */
  let dragId = $state('')
  let gstageEl = $state<HTMLDivElement | null>(null)
  /** 跟随光标的幽灵块：拖起来要看得见手上拿着什么 */
  let dragPos = $state<{ x: number; y: number } | null>(null)
  let dragRot = $state(false)
  let dragAnchor = $state({ x: 0.5, y: 0.5 })
  let dragMoved = $state(false)
  let dragLabel = $state('')
  let dragPointerId = -1
  let dragEl: HTMLElement | null = null
  let dragStart = { x: 0, y: 0 }
  /** 口袋 / 特殊槽拖动只决定命中的目标卡片；交换与保护规则仍由 Rust 命令把关。 */
  let pocketDragId = $state('')
  let pocketDragFrom = $state('')
  let pocketDragPos = $state<{ x: number; y: number } | null>(null)
  let pocketDragLabel = $state('')
  let pocketEls: Record<string, HTMLDivElement | null> = {}
  let pocketPointerId = -1
  let pocketDragEl: HTMLElement | null = null
  let pocketStart = { x: 0, y: 0 }
  let pocketMoved = false
  let pocketDragRot = $state(false)
  let slotDragId = $state('')
  let slotDragFrom = $state('')
  let slotDragPos = $state<{ x: number; y: number } | null>(null)
  let slotDragLabel = $state('')
  let slotEls: Record<string, HTMLButtonElement | null> = {}
  let slotPointerId = -1
  let slotDragEl: HTMLElement | null = null
  let slotStart = { x: 0, y: 0 }
  let slotMoved = false
  let slotDragRot = $state(false)
  /** 刚落位的物品：松手成功后闪一下，让「放下了」看得见 */
  let justMoved = $state('')
  const selItem = $derived(visItems.find((i) => i.id === selId) ?? null)
  const spSelRow = $derived(specialSlots.find((s) => s.item?.id === spSel) ?? null)
  const spSelItem = $derived(spSelRow?.item ?? null)
  /** 余量/耐久编辑框跟随当前可见选中项：仓库页跟网格物品，装备页跟特殊槽物品。 */
  const editItem = $derived(seg === 'equip' ? spSelItem : seg === 'stash' ? selItem : null)
  /** 占用格数（旋转时宽高互换）；空格数 = 总格 - 占用 */
  const usedCells = $derived(
    placed.reduce((n, i) => n + (i.rot ? i.h : i.w) * (i.rot ? i.w : i.h), 0)
  )
  const freeCells = $derived(Math.max(0, stashCols * stashRows - usedCells))
  /** 右侧「添加物品」快捷结果：按当前搜索词过滤，最多 3 条 */
  const quickAddable = $derived.by(() => {
    const q = aName.trim().toLowerCase()
    const hit = q
      ? addable.filter(
          (a) =>
            a.name.toLowerCase().includes(q) ||
            a.shortName.toLowerCase().includes(q) ||
            a.tpl.toLowerCase().includes(q)
        )
      : addable
    return hit.slice(0, 3)
  })

  /**
   * 拖动期间的唯一预测源：宽度只量真实 .gstage（含宽屏上限），矩形/阻挡与播放壳共用 stashGrid。
   * 未越过点击阈值时钉住原起点：旋转预览不会因锚点换向意外跳格，越过阈值后才跟随指针。
   */
  const dragGeometry = $derived.by(() => {
    if (!dragPos || !gstageEl || !canGrid) return null
    return gridGeometry({
      width: gstageEl.getBoundingClientRect().width,
      cols: stashCols,
      rows: stashRows
    })
  })
  const dragItem = $derived(dragId ? (items.find((i) => i.id === dragId) ?? null) : null)
  const dragBox = $derived.by(() => {
    const geo = dragGeometry
    const it = dragItem
    if (!geo || !it) return { w: 0, h: 0, lx: 0, ly: 0 }
    return ghostBox(geo, it, dragRot, dragAnchor)
  })
  /** 容器内拖动共用同一套预测；网格来自当前打开箱子的真实 cols/rows。 */
  const boxDragItem = $derived(
    boxDrag && boxView ? (boxView.items.find((i) => i.id === boxDrag) ?? null) : null
  )
  const boxGeometry = $derived.by(() => {
    if (!boxDragPos || !boxStageEl || !boxView) return null
    return gridGeometry({
      width: boxStageEl.getBoundingClientRect().width,
      cols: boxView.cols,
      rows: boxView.rows
    })
  })
  const boxDragBox = $derived.by(() => {
    const geo = boxGeometry
    const it = boxDragItem
    if (!geo || !it) return { w: 0, h: 0, lx: 0, ly: 0 }
    return ghostBox(geo, it, boxDragRot, boxDragAnchor)
  })
  const boxDragLabel = $derived.by(() => {
    const it = boxDragItem
    if (!it) return ''
    return (boxDragRot ? it.h : it.w) * (boxDragRot ? it.w : it.h) > 1
      ? it.name
      : shortOf(it.name)
  })
  /**
   * 跨网格 / 口袋 / 特殊槽的统一落点。
   * 前端只量真实 DOM 并按普通几何选目标；是否可转移、能否互换及真实模板资格仍由后端裁决。
   * 旧有同网格/同槽命令仍负责原本就支持的普通移动；新父子级与单件互换交 stash_transfer_item。
   */
  interface TransferDrag extends Omit<TransferSource, 'item'> {
    item: PhxStashItemRow
    pointer: { x: number; y: number }
    anchor: { x: number; y: number }
    rot: boolean
    moved: boolean
  }
  interface TransferGridHit {
    zone: 'stash' | 'box'
    parentId: string
    slotId?: string
    own: boolean
    left: number
    top: number
    width: number
    height: number
    geometry: NonNullable<ReturnType<typeof gridGeometry>>
    items: readonly PhxStashItemRow[]
  }
  interface TransferIntent {
    source: TransferDrag
    target: TransferTarget
    prediction: ReturnType<typeof predictGridDrop> | null
    occupied: number
    verdict: ReturnType<typeof classifyTransferDrop>
  }

  const activeTransferSource = $derived.by((): TransferDrag | null => {
    if (dragId && dragItem && dragPos && stashId) {
      return {
        zone: 'stash',
        parentId: stashId,
        item: dragItem,
        pointer: dragPos,
        anchor: dragAnchor,
        rot: dragRot,
        moved: dragMoved
      }
    }
    if (boxDrag && boxDragItem && boxDragPos && boxView) {
      return {
        zone: 'box',
        parentId: boxView.id,
        slotId: boxView.slot,
        item: boxDragItem,
        pointer: boxDragPos,
        anchor: boxDragAnchor,
        rot: boxDragRot,
        moved: boxDragMoved
      }
    }
    if (pocketDragId && pocketDragPos && pocketsId) {
      const p = pockets.find((row) => row.id === pocketDragId)
      if (p) {
        return {
          zone: 'pocket',
          parentId: pocketsId,
          slotId: pocketDragFrom,
          item: p,
          pointer: pocketDragPos,
          anchor: { x: 0.5, y: 0.5 },
          rot: pocketDragRot,
          moved: pocketMoved
        }
      }
    }
    if (slotDragId && slotDragPos && pocketsId) {
      const row = specialSlots.find((sp) => sp.item?.id === slotDragId)
      if (row?.item) {
        return {
          zone: 'special',
          parentId: pocketsId,
          slotId: slotDragFrom,
          item: row.item,
          pointer: slotDragPos,
          anchor: { x: 0.5, y: 0.5 },
          rot: slotDragRot,
          moved: slotMoved
        }
      }
    }
    return null
  })

  function transferPointIn(point: { x: number; y: number }, r: { left: number; top: number; width: number; height: number }): boolean {
    return r.width > 0 && r.height > 0 && point.x >= r.left && point.x <= r.left + r.width && point.y >= r.top && point.y <= r.top + r.height
  }

  function transferGridHits(source: TransferDrag, detached: boolean): TransferGridHit[] {
    const hits: TransferGridHit[] = []
    // 悬浮容器画在顶层：先量它。源从容器拖出并离开卡片后，本次拖动不再回落到隐藏的容器。
    if (boxView && boxStageEl && !(source.zone === 'box' && detached)) {
      const r = boxStageEl.getBoundingClientRect()
      const geometry = gridGeometry({ width: r.width, cols: boxView.cols, rows: boxView.rows })
      if (geometry) {
        hits.push({
          zone: 'box',
          parentId: boxView.id,
          slotId: boxView.slot,
          own: source.zone === 'box' && source.parentId === boxView.id && source.slotId === boxView.slot,
          left: r.left,
          top: r.top,
          width: r.width,
          height: r.height,
          geometry,
          items: boxView.items
        })
      }
    }
    if (seg === 'stash' && viewMode === 'grid' && canGrid && gstageEl) {
      const r = gstageEl.getBoundingClientRect()
      const geometry = gridGeometry({ width: r.width, cols: stashCols, rows: stashRows })
      if (geometry) {
        hits.push({
          zone: 'stash',
          parentId: stashId,
          own: source.zone === 'stash' && source.parentId === stashId,
          left: r.left,
          top: r.top,
          width: r.width,
          height: r.height,
          geometry,
          items
        })
      }
    }
    return hits
  }

  function transferOccupants(itemsHere: readonly PhxStashItemRow[], sourceId: string, prediction: ReturnType<typeof predictGridDrop>): number {
    let n = 0
    const candidate = {
      x: prediction.x,
      y: prediction.y,
      w: prediction.footprint.w,
      h: prediction.footprint.h
    }
    for (const other of itemsHere) {
      if (other.id === sourceId || !Number.isFinite(other.x) || !Number.isFinite(other.y) || other.x < 0 || other.y < 0) continue
      const w = other.rot ? other.h : other.w
      const h = other.rot ? other.w : other.h
      if (gridRectsOverlap(candidate, { x: other.x, y: other.y, w, h })) n++
    }
    return n
  }

  function resolveTransfer(source: TransferDrag, point: { x: number; y: number }, detached = false): TransferIntent | null {
    if (!source.parentId) return null
    for (const surface of transferGridHits(source, detached)) {
      if (!transferPointIn(point, surface)) continue
      const prediction = predictGridDrop({
        geometry: surface.geometry,
        item: source.item,
        others: surface.items,
        pointer: point,
        origin: { left: surface.left, top: surface.top },
        anchor: source.anchor,
        rot: source.rot,
        pinOrigin: surface.own && !source.moved
      })
      const target: TransferTarget =
        surface.zone === 'box'
          ? {
              zone: 'box',
              parentId: surface.parentId,
              slotId: surface.slotId ?? '',
              x: prediction.x,
              y: prediction.y,
              rot: prediction.rot
            }
          : { zone: 'stash', parentId: surface.parentId, x: prediction.x, y: prediction.y, rot: prediction.rot }
      const geometryOk = prediction.valid || prediction.reason === 'occupied'
      const occupied = prediction.reason === 'occupied' ? transferOccupants(surface.items, source.item.id, prediction) : 0
      return {
        source,
        target,
        prediction,
        occupied,
        verdict: classifyTransferDrop(source, target, occupied, geometryOk)
      }
    }
    // 卡片边框、标题与底部提示区仍遮住下面的仓库；落在那里不是穿透到仓库的落点。
    if (boxView && boxCardEl && !(source.zone === 'box' && detached)) {
      if (transferPointIn(point, boxCardEl.getBoundingClientRect())) return null
    }
    if (pocketsId) {
      for (const cell of POCKET_CELLS) {
        const el = pocketEls[cell]
        if (!el || !transferPointIn(point, el.getBoundingClientRect())) continue
        const target: TransferTarget = { zone: 'pocket', parentId: pocketsId, slotId: cell }
        const occupied = pockets.some((p) => p.id !== source.item.id && (p.slotId ?? '') === cell) ? 1 : 0
        return { source, target, prediction: null, occupied, verdict: classifyTransferDrop(source, target, occupied) }
      }
      for (const sp of specialSlots) {
        const el = slotEls[sp.slot]
        if (!el || !transferPointIn(point, el.getBoundingClientRect())) continue
        const target: TransferTarget = { zone: 'special', parentId: pocketsId, slotId: sp.slot }
        const occupied = sp.item && sp.item.id !== source.item.id ? 1 : 0
        return { source, target, prediction: null, occupied, verdict: classifyTransferDrop(source, target, occupied) }
      }
    }
    return null
  }

  const transferIntent = $derived.by((): TransferIntent | null => {
    const source = activeTransferSource
    return source ? resolveTransfer(source, source.pointer, boxDragDetached) : null
  })
  const stashTransferPreview = $derived(
    transferIntent?.target.zone === 'stash' && transferIntent.prediction?.rect ? transferIntent : null
  )
  const boxTransferPreview = $derived(
    transferIntent?.target.zone === 'box' && transferIntent.prediction?.rect ? transferIntent : null
  )
  const transferDropOk = $derived(
    transferIntent?.verdict.kind === 'move' || transferIntent?.verdict.kind === 'swap'
  )
  const pocketDropSlot = $derived(
    transferDropOk && transferIntent?.target.zone === 'pocket' ? transferIntent.target.slotId : ''
  )
  const specialDropSlot = $derived(
    transferDropOk && transferIntent?.target.zone === 'special' ? transferIntent.target.slotId : ''
  )

  /** 选中物品变化、保存后重读或切回仓库页时，编辑框跟随真实实例值。 */
  $effect(() => {
    const lim = editItem?.limit
    limitMeta = lim ?? null
    if (lim) {
      limitCurrent = String(lim.current)
      limitMaximum = String(lim.maximum)
      limitError = ''
    }
  })

  /** 底格坐标列表（行优先）；比 Array(n) + Math.floor 干净，也免掉未使用占位变量 */
  const gridCells = $derived.by(() => {
    const out: Array<{ x: number; y: number }> = []
    for (let y = 0; y < stashRows; y++) {
      for (let x = 0; x < stashCols; x++) out.push({ x, y })
    }
    return out
  })

  function switchView(mode: 'grid' | 'list'): void {
    playSound('toggle')
    viewMode = mode
  }

  function selectItem(id: string): void {
    playSound('ui')
    selId = selId === id ? '' : id
  }

  type Placed = (typeof placed)[number]

  function releaseDragCapture(el: HTMLElement | null, pointerId: number): void {
    if (el && pointerId >= 0 && el.hasPointerCapture(pointerId)) el.releasePointerCapture(pointerId)
  }

  function resetDrag(): void {
    const el = dragEl
    const pointerId = dragPointerId
    dragEl = null
    dragPointerId = -1
    dragId = ''
    dragPos = null
    dragRot = false
    dragMoved = false
    dragAnchor = { x: 0.5, y: 0.5 }
    releaseDragCapture(el, pointerId)
  }

  function startDrag(ev: PointerEvent, it: Placed): void {
    if (ev.button !== 0 || ev.isPrimary === false || !canGrid || saving || dragId) return
    const el = ev.currentTarget as HTMLElement
    const rect = el.getBoundingClientRect()
    dragAnchor = anchorFromRect({ x: ev.clientX, y: ev.clientY }, rect)
    dragRot = it.rot
    dragMoved = false
    dragStart = { x: ev.clientX, y: ev.clientY }
    dragLabel = it.w * it.h > 1 ? it.name : shortOf(it.name)
    dragId = it.id
    dragPos = { x: ev.clientX, y: ev.clientY }
    dragPointerId = ev.pointerId
    dragEl = el
    el.setPointerCapture(ev.pointerId)
  }

  /** 拖动只更新幽灵与预测所需状态；真正写盘只在松手后交后端校验一次。 */
  function moveDrag(ev: PointerEvent): void {
    if (!dragId || ev.pointerId !== dragPointerId) return
    const point = { x: ev.clientX, y: ev.clientY }
    dragPos = point
    if (!dragMoved && passedDragThreshold(dragStart, point)) dragMoved = true
  }

  /** 浏览器接管原生拖拽/手势时不会再派发 pointerup；主动收掉幽灵与指针捕获。 */
  function cancelDrag(ev?: PointerEvent): void {
    if (ev && ev.pointerId !== dragPointerId) return
    resetDrag()
  }

  function toggleStashRotate(): void {
    if (!dragId || saving) return
    dragRot = !dragRot
    playSound('toggle')
  }

  /** 单次 transfer 写盘：后端负责备份、原子替换、读回校验；成功/失败都重读隔离档与已开容器。 */
  async function applyTransfer(request: TransferRequest, openBoxBefore: PhxBoxView | null): Promise<void> {
    if (!currentId || saving) return
    const id = currentId
    saving = true
    if (openBoxBefore) boxBusy = true
    boxErr = ''
    try {
      await phxStash.transferItem(id, request)
      playSound('success')
      toast.success(t('stash.toast.saved'))
      await loadAll(id)
      if (openBoxBefore) {
        boxView = await phxStash.box(id, openBoxBefore.id, openBoxBefore.slot)
        boxSel = ''
      }
    } catch (e) {
      playSound('alert')
      toast.error(t('stash.toast.failed'))
      const detail = typeof e === 'string' && e ? e : ''
      if (detail) {
        toast.error(detail)
        if (openBoxBefore) boxErr = detail
      }
      await loadAll(id)
      if (openBoxBefore) {
        try {
          boxView = await phxStash.box(id, openBoxBefore.id, openBoxBefore.slot)
        } catch (reopenError) {
          boxView = null
          toast.error(typeof reopenError === 'string' && reopenError ? reopenError : t('stash.toast.failed'))
        }
      }
    } finally {
      saving = false
      if (openBoxBefore) boxBusy = false
    }
  }

  /**
   * 松手只提交一次。原本支持的同网格/同槽普通移动继续走旧 op；
   * 跨父级、跨槽及单件互换才走 stash_transfer_item，不把任何失败分支拆成多次写入。
   */
  async function commitResolvedDrop(
    source: TransferDrag,
    point: { x: number; y: number },
    detached: boolean,
    openBoxBefore: PhxBoxView | null
  ): Promise<void> {
    if (saving) return
    const intent = resolveTransfer(source, point, detached)
    if (!intent) return
    const verdict = intent.verdict
    if (verdict.kind === 'noop') return
    if (verdict.kind === 'invalid') {
      playSound('alert')
      return
    }
    const target = verdict.target
    if (source.zone === 'pocket' && target.zone === 'pocket' && source.parentId === target.parentId) {
      moveInPocket(source.item.id, target.slotId)
      return
    }
    if (source.zone === 'special' && target.zone === 'special' && source.parentId === target.parentId) {
      moveSpecial(source.item.id, target.slotId)
      return
    }
    if (verdict.kind === 'move' && target.zone === 'stash' && source.zone === 'stash' && source.parentId === target.parentId) {
      const movedId = source.item.id
      const ok = await runOps([{ op: 'moveItem', id: movedId, x: target.x, y: target.y, rot: target.rot }], true)
      if (!ok) return
      justMoved = movedId
      setTimeout(() => {
        if (justMoved === movedId) justMoved = ''
      }, 700)
      return
    }
    if (
      verdict.kind === 'move' &&
      target.zone === 'box' &&
      source.zone === 'box' &&
      openBoxBefore &&
      source.parentId === target.parentId &&
      source.slotId === target.slotId
    ) {
      await commitBoxMove(source.item, target.x, target.y, target.rot)
      return
    }
    await applyTransfer(verdict.request, openBoxBefore)
  }

  async function endDrag(ev: PointerEvent, it: Placed): Promise<void> {
    if (!dragId || dragId !== it.id || ev.pointerId !== dragPointerId) return
    const source = activeTransferSource
    if (!source) return
    const point = { x: ev.clientX, y: ev.clientY }
    const moved = dragMoved || passedDragThreshold(dragStart, point)
    const keepSelecting = !moved && source.rot === it.rot
    resetDrag()
    if (saving) return
    if (keepSelecting) {
      selectItem(it.id)
      return
    }
    await commitResolvedDrop({ ...source, pointer: point, moved }, point, false, boxView)
  }

  /** 普通口袋内拖动：只把目标格名交给现有 moveInPocket（后端按模板校验并备份）。 */
  function pocketPointerDown(ev: PointerEvent, p: PhxStashItemRow): void {
    if (ev.button !== 0 || ev.isPrimary === false || saving || dragId || boxDrag || pocketDragId || slotDragId) return
    // 行内换格 / 取出 / 删除按钮保留原生按钮点击，不能把按按钮误当成抓物品。
    if (ev.target instanceof Element && ev.target.closest('button')) return
    const from = p.slotId ?? ''
    if (!POCKET_CELLS.includes(from)) return
    const el = ev.currentTarget as HTMLElement
    pocketStart = { x: ev.clientX, y: ev.clientY }
    pocketMoved = false
    pocketDragRot = false
    pocketDragId = p.id
    pocketDragFrom = from
    pocketDragLabel = shortOf(p.name)
    pocketDragPos = { x: ev.clientX, y: ev.clientY }
    pocketPointerId = ev.pointerId
    pocketDragEl = el
    el.setPointerCapture(ev.pointerId)
  }

  function pocketMoveDrag(ev: PointerEvent): void {
    if (!pocketDragId || ev.pointerId !== pocketPointerId) return
    const point = { x: ev.clientX, y: ev.clientY }
    pocketDragPos = point
    if (!pocketMoved && passedDragThreshold(pocketStart, point)) pocketMoved = true
  }

  function resetPocketDrag(): void {
    const el = pocketDragEl
    const pointerId = pocketPointerId
    pocketDragEl = null
    pocketPointerId = -1
    pocketMoved = false
    pocketDragRot = false
    pocketDragId = ''
    pocketDragFrom = ''
    pocketDragPos = null
    pocketDragLabel = ''
    releaseDragCapture(el, pointerId)
  }

  function cancelPocketDrag(ev?: PointerEvent): void {
    if (ev && ev.pointerId !== pocketPointerId) return
    resetPocketDrag()
  }

  async function pocketPointerUp(ev: PointerEvent): Promise<void> {
    if (!pocketDragId || ev.pointerId !== pocketPointerId) return
    const source = activeTransferSource
    if (!source) return
    const point = { x: ev.clientX, y: ev.clientY }
    const moved = pocketMoved || passedDragThreshold(pocketStart, point)
    resetPocketDrag()
    if (saving) return
    if (!moved) return
    await commitResolvedDrop({ ...source, pointer: point, moved: true }, point, false, boxView)
  }

  /** 特殊槽间拖动：空槽迁入、占槽互换及任务绑定保护的裁决都在 Rust 端。 */
  function slotPointerDown(ev: PointerEvent, sp: { slot: string; item: PhxStashItemRow | null }): void {
    if (ev.button !== 0 || ev.isPrimary === false || saving || dragId || boxDrag || pocketDragId || slotDragId) return
    if (!sp.item) return
    const el = ev.currentTarget as HTMLElement
    slotStart = { x: ev.clientX, y: ev.clientY }
    slotMoved = false
    slotDragRot = false
    slotDragId = sp.item.id
    slotDragFrom = sp.slot
    slotDragLabel = shortOf(sp.item.name)
    slotDragPos = { x: ev.clientX, y: ev.clientY }
    slotPointerId = ev.pointerId
    slotDragEl = el
    el.setPointerCapture(ev.pointerId)
  }

  function slotMoveDrag(ev: PointerEvent): void {
    if (!slotDragId || ev.pointerId !== slotPointerId) return
    const point = { x: ev.clientX, y: ev.clientY }
    slotDragPos = point
    if (!slotMoved && passedDragThreshold(slotStart, point)) slotMoved = true
  }

  function resetSlotDrag(): void {
    const el = slotDragEl
    const pointerId = slotPointerId
    slotDragEl = null
    slotPointerId = -1
    slotMoved = false
    slotDragRot = false
    slotDragId = ''
    slotDragFrom = ''
    slotDragPos = null
    slotDragLabel = ''
    releaseDragCapture(el, pointerId)
  }

  function cancelSlotDrag(ev?: PointerEvent): void {
    if (ev && ev.pointerId !== slotPointerId) return
    resetSlotDrag()
  }

  async function slotPointerUp(ev: PointerEvent): Promise<void> {
    if (!slotDragId || ev.pointerId !== slotPointerId) return
    const id = slotDragId
    const source = activeTransferSource
    if (!source) return
    const point = { x: ev.clientX, y: ev.clientY }
    const moved = slotMoved || passedDragThreshold(slotStart, point)
    resetSlotDrag()
    if (saving) return
    if (!moved) {
      // 普通指针点击在松手时选中；键盘/读屏触发的 click 在 onclick 里处理。
      selectSpecial(id)
      return
    }
    await commitResolvedDrop({ ...source, pointer: point, moved: true }, point, false, boxView)
  }



  const metaText = $derived(loaded ? t('stash.meta.loaded') : t('stash.meta.none'))

  const fmtMoney = (n: number): string => n.toLocaleString('en-US')

  /** 装备槽名 i18n：stash.slot.{slotId}；没有专门词条的槽位留空，不把键名甩到界面上 */
  const slotName = (slot: string): string => {
    if (!slot) return ''
    const key = `stash.slot.${slot}` as MessageKey
    const hit = t(key)
    return hit === key ? '' : hit
  }

  /** 清除检索：名称与模板编号一起清空 */
  function clearFilters(): void {
    playSound('ui')
    fName = ''
    fId = ''
  }

  function toggleDesc(): void {
    playSound('toggle')
    aDesc = !aDesc
  }

  /** 即时保存：op 列表交 Rust 逐条执行；reload = 成功后重读对账 */
  async function runOps(ops: PhxStashOp[], reload: boolean): Promise<boolean> {
    if (!currentId || !ops.length) return false
    const id = currentId
    saving = true
    try {
      await phxStash.save(id, { ops })
      playSound('success')
      toast.success(t('stash.toast.saved'))
      if (reload) await loadAll(id)
      return true
    } catch (e) {
      toast.error(t('stash.toast.failed'))
      // 放置失败（如仓库已满）等错误信息透出
      if (typeof e === 'string' && e) toast.error(e)
      if (reload) await loadAll(id)
      return false
    } finally {
      saving = false
    }
  }

  /** —— 容器内移动（2026-12-04）：打开箱子换格子，不用先在游戏里拿出来 —— */
  async function openBox(containerId: string): Promise<void> {
    cancelBoxFloat()
    boxBusy = true
    boxErr = ''
    boxSel = ''
    try {
      // 仓库顶层的容器自己 slotId 是 "hideout"，它肚子里的东西才是 "main"；
      // 把容器自身的槽位传下去会把子件全过滤掉，所以这里只传容器 id。
      boxView = await phxStash.box(currentId, containerId)
      playSound('pop')
    } catch (e) {
      boxView = null
      boxErr = typeof e === 'string' && e ? e : t('stash.toast.failed')
      playSound('alert')
    } finally {
      boxBusy = false
    }
  }

  function closeBox(): void {
    resetBoxDrag()
    cancelBoxFloat()
    boxView = null
    boxSel = ''
    boxErr = ''
    boxNote = ''
  }

  /** 只整理这一个容器内部：按尺寸优先重排它的子件（写前自动备份） */
  async function tidyBoxNow(): Promise<void> {
    const v = boxView
    if (!v || boxTidy || boxDrag) return
    boxTidy = true
    boxErr = ''
    boxNote = ''
    try {
      const r = await phxStash.tidyBox(currentId, v.id, 'size')
      if (r.moved > 0 || r.overflow > 0) await loadAll(currentId)
      boxView = await phxStash.box(currentId, v.id)
      boxSel = ''
      boxNote = t('stash.box.tidied', { n: r.moved })
      if (r.overflow > 0) boxErr = t('stash.box.tidyOverflow', { n: r.overflow })
      playSound(r.moved > 0 ? 'pop' : 'ui')
    } catch (e) {
      boxErr = typeof e === 'string' && e ? e : t('stash.toast.failed')
      playSound('alert')
    } finally {
      boxTidy = false
    }
  }

  /** 点了容器里的某件：选中它，再点空格就是挪过去 */
  function boxPick(id: string): void {
    boxSel = boxSel === id ? '' : id
    playSound('ui')
  }

  /** 拖标题栏只挪悬浮卡片自身，绝不写档；与物品拖拽各自持有捕获指针。 */
  function endBoxFloatPointer(e?: PointerEvent): void {
    if (e && e.pointerId !== boxFloatPointerId) return
    const el = boxFloatEl
    const pointerId = boxFloatPointerId
    boxFloatEl = null
    boxFloatPointerId = -1
    releaseDragCapture(el, pointerId)
  }

  function cancelBoxFloat(): void {
    endBoxFloatPointer()
    boxFloat = null
    boxFloatMoved = false
  }

  function boxFloatDown(e: PointerEvent): void {
    if (e.button !== 0 || e.isPrimary === false || boxFloatPointerId >= 0) return
    // 标题栏里的按钮保留原生点击；只有空白标题区域负责移动。
    if (e.target instanceof Element && e.target.closest('button')) return
    const card = boxCardEl
    if (!card) return
    const r = card.getBoundingClientRect()
    if (!r.width || !r.height) return
    boxFloatStart = { x: e.clientX, y: e.clientY, left: r.left, top: r.top, width: r.width, height: r.height }
    boxFloatMoved = false
    boxFloatPointerId = e.pointerId
    const el = e.currentTarget as HTMLElement
    boxFloatEl = el
    el.setPointerCapture(e.pointerId)
  }

  function boxFloatMove(e: PointerEvent): void {
    if (boxFloatPointerId < 0 || e.pointerId !== boxFloatPointerId) return
    const dx = e.clientX - boxFloatStart.x
    const dy = e.clientY - boxFloatStart.y
    if (dx || dy) boxFloatMoved = true
    const margin = 8
    const maxX = Math.max(margin, window.innerWidth - boxFloatStart.width - margin)
    const maxY = Math.max(margin, window.innerHeight - boxFloatStart.height - margin)
    boxFloat = {
      x: Math.round(Math.max(margin, Math.min(maxX, boxFloatStart.left + dx))),
      y: Math.round(Math.max(margin, Math.min(maxY, boxFloatStart.top + dy)))
    }
  }

  function boxFloatUp(e: PointerEvent): void {
    if (e.pointerId !== boxFloatPointerId) return
    const moved = boxFloatMoved
    endBoxFloatPointer(e)
    if (moved) playSound('ui')
  }

  /** 容器内拖拽只负责预测；命中合法落点后仍走原 save(moveItem) 的备份与后端校验。 */
  function releaseBoxCapture(): void {
    const el = boxDragEl
    const pointerId = boxPointerId
    boxDragEl = null
    boxPointerId = -1
    releaseDragCapture(el, pointerId)
  }

  function resetBoxDrag(): void {
    releaseBoxCapture()
    boxDragDetached = false
    boxDrag = ''
    boxDragPos = null
    boxDragRot = false
    boxDragMoved = false
    boxDragAnchor = { x: 0.5, y: 0.5 }
  }

  async function commitBoxMove(it: PhxStashItemRow, x: number, y: number, rot: boolean): Promise<boolean> {
    const v = boxView
    if (!v || boxBusy || boxTidy || saving) return false
    boxBusy = true
    boxErr = ''
    try {
      await phxStash.save(currentId, {
        ops: [{ op: 'moveItem', id: it.id, x, y, rot }]
      })
      playSound('pop')
      await loadAll(currentId)
      boxView = await phxStash.box(currentId, v.id, v.slot)
      boxSel = ''
      return true
    } catch (e) {
      boxErr = typeof e === 'string' && e ? e : t('stash.toast.failed')
      playSound('alert')
      return false
    } finally {
      boxBusy = false
    }
  }

  /** 点选一条保留：选中物品再点空格，不依赖拖拽（键盘、读屏与触屏都能用）。 */
  async function boxDrop(x: number, y: number): Promise<void> {
    const v = boxView
    if (!v || !boxSel || boxBusy || boxDrag) return
    const it = v.items.find((i) => i.id === boxSel)
    if (!it || (it.x === x && it.y === y)) return
    await commitBoxMove(it, x, y, it.rot)
  }

  /** 用 Pointer Events + 指针捕获，不依赖 WebView2 里不稳定的原生 HTML5 DnD。 */
  function boxPointerDown(e: PointerEvent, id: string): void {
    if (e.button !== 0 || e.isPrimary === false || boxBusy || boxTidy || saving || boxDrag) return
    const it = boxView?.items.find((i) => i.id === id)
    if (!it || !boxView || !boxStageEl) return
    const el = e.currentTarget as HTMLElement
    const rect = el.getBoundingClientRect()
    boxDragAnchor = anchorFromRect({ x: e.clientX, y: e.clientY }, rect)
    boxDragRot = it.rot
    boxDragMoved = false
    boxStart = { x: e.clientX, y: e.clientY }
    boxDragPos = { x: e.clientX, y: e.clientY }
    boxDrag = id
    boxPointerId = e.pointerId
    boxDragEl = el
    el.setPointerCapture(e.pointerId)
  }

  function boxMoveDrag(e: PointerEvent): void {
    if (!boxDrag || e.pointerId !== boxPointerId) return
    const point = { x: e.clientX, y: e.clientY }
    boxDragPos = point
    if (!boxDragMoved && passedDragThreshold(boxStart, point)) boxDragMoved = true
    // 只认指针是否真的离开整个悬浮窗：移出后露出仓库，拖回来仍可落回容器。
    if (boxDragMoved && boxCardEl) {
      boxDragDetached = !transferPointIn(point, boxCardEl.getBoundingClientRect())
    }
  }

  function cancelBoxDrag(e?: PointerEvent): void {
    if (e && e.pointerId !== boxPointerId) return
    resetBoxDrag()
  }

  function toggleBoxRotate(): void {
    if (!boxDrag || boxBusy || boxTidy || saving) return
    boxDragRot = !boxDragRot
    playSound('toggle')
  }

  async function boxPointerUp(e: PointerEvent): Promise<void> {
    if (!boxDrag || e.pointerId !== boxPointerId) return
    const source = activeTransferSource
    const view = boxView
    if (!source || !view) {
      resetBoxDrag()
      return
    }
    const pointer = { x: e.clientX, y: e.clientY }
    const moved = boxDragMoved || passedDragThreshold(boxStart, pointer)
    const detached = moved && !!boxCardEl && !transferPointIn(pointer, boxCardEl.getBoundingClientRect())
    const keepSelecting = !moved && source.rot === source.item.rot
    resetBoxDrag()
    if (boxBusy || boxTidy || saving) return
    if (keepSelecting) {
      boxPick(source.item.id)
      return
    }
    await commitResolvedDrop({ ...source, pointer, moved }, pointer, detached, view)
  }

  /** —— 一键整理（P1 重排 + P2 归箱 + P3 造箱 / 方案）—— */
  let orgOpen = $state(false)
  let orgDry = $state<PhxOrganizeReport | null>(null)
  let orgBusy = $state(false)
  let orgAsk = $state(false)
  /** 已存的多套方案：名字 → 那套勾选（localStorage 一个键存整个字典） */
  let orgPlans = $state<Record<string, PhxOrganizeOpts>>({})
  /** 新建方案时填的名字 */
  let orgPlanName = $state('')
  /** 当前套用的是哪一套（空串=没有） */
  let orgPlanActive = $state('')
  /** 待确认删除的方案名（空串=没有待删） */
  let orgPlanDel = $state('')
  const ORG_STRATEGIES = ['category', 'size', 'keep', 'name'] as const
  const ORG_CORNERS = ['tl', 'bl', 'tr', 'br'] as const
  /**
   * 可补建的箱型（key 与 Rust `boxes::BOX_TYPES` 一致，未知 key 后端直接忽略）。
   * 不含 `weapon` / `thiccWeapon`：枪的实际占地随配件变化，客户端会判定越界、
   * 把整把枪丢进「整理台」（2026-12-03 真机事故），所以武器一律不进箱，
   * 对应箱型也就不出现在选项里。
   */
  const ORG_BOXES = ['ammo', 'money', 'grenade', 'meds', 'items', 'thicc', 'keys', 'keycards'] as const
  let orgStrategy = $state<(typeof ORG_STRATEGIES)[number]>('category')
  let orgCorner = $state<(typeof ORG_CORNERS)[number]>('tl')
  let orgPadTop = $state(0)
  let orgPadBottom = $state(0)
  let orgKeepRows = $state(0)
  let orgCollect = $state(false)
  let orgCreate = $state(false)
  let orgMerge = $state(false)
  let orgRepack = $state(false)
  let orgSecure = $state(false)
  let orgPockets = $state(false)
  let orgRig = $state(false)
  let orgShrink = $state(false)
  let orgBoxSel = $state<string[]>([])

  /** 预览态：只在「算过但没写盘」时把计划叠到格子上；改任何选项都会清掉 */
  const previewing = $derived(!!orgDry)
  /** 会挪位置的物品 id（蓝框） */
  const orgMoveIds = $derived(new Set(orgDry?.plan.map((p) => p.id) ?? []))
  /** 会被收进箱子的物品 id（绿框 + 「箱」角标） */
  const orgTakeIds = $derived(new Set(orgDry?.collectedIds ?? []))
  /** 上一次整理留下的备份路径；有值才在抽屉底部给「撤回」 */
  let lastBackup = $state<string | null>(null)

  /** 多套方案存一个字典；旧版单方案（ORG_PLAN_KEY）首次读取时迁移成「上次用的」 */
  const ORG_PLANS_KEY = 'phx.organize.plans'
  const ORG_PLAN_KEY = 'phx.organize.plan'

  function orgPersistPlans(): void {
    try {
      localStorage.setItem(ORG_PLANS_KEY, JSON.stringify(orgPlans))
    } catch {
      toast.error(t('stash.toast.failed'))
    }
  }

  /** 读全部方案；顺手把旧版单方案迁移进来（只做一次，迁完删旧键） */
  function orgReadPlans(): void {
    try {
      const raw = localStorage.getItem(ORG_PLANS_KEY)
      if (raw) {
        const m = JSON.parse(raw) as Record<string, PhxOrganizeOpts>
        if (m && typeof m === 'object') orgPlans = m
      }
      const legacy = localStorage.getItem(ORG_PLAN_KEY)
      if (legacy) {
        const p = JSON.parse(legacy) as PhxOrganizeOpts
        if (p && typeof p === 'object' && !orgPlans[t('stash.org.plan.legacy')]) {
          orgPlans = { ...orgPlans, [t('stash.org.plan.legacy')]: p }
          orgPersistPlans()
        }
        localStorage.removeItem(ORG_PLAN_KEY)
      }
    } catch {
      /* 存值坏了就当没有，不抛到界面 */
    }
  }

  const orgOpts = (): PhxOrganizeOpts => ({
    strategy: orgStrategy,
    corner: orgCorner,
    padTop: orgPadTop,
    padBottom: orgPadBottom,
    keepRows: orgKeepRows,
    collect: orgCollect,
    boxes: orgBoxSel,
    createBoxes: orgCreate,
    mergeStacks: orgMerge,
    repack: orgRepack,
    scopeSecure: orgSecure,
    scopePockets: orgPockets,
    scopeRig: orgRig,
    shrinkRows: orgShrink
  })

  function toggleBox(key: string): void {
    playSound('ui')
    orgDry = null
    orgBoxSel = orgBoxSel.includes(key) ? orgBoxSel.filter((k) => k !== key) : [...orgBoxSel, key]
  }

  /** 把一套方案写回九个选项；坏的字段直接忽略，不抛到界面 */
  function orgApplyOpts(p: Partial<PhxOrganizeOpts>): void {
    if (ORG_STRATEGIES.includes(p.strategy as (typeof ORG_STRATEGIES)[number])) orgStrategy = p.strategy!
    if (ORG_CORNERS.includes(p.corner as (typeof ORG_CORNERS)[number])) orgCorner = p.corner!
    if (typeof p.padTop === 'number') orgPadTop = Math.min(3, Math.max(0, Math.round(p.padTop)))
    if (typeof p.padBottom === 'number') orgPadBottom = Math.min(3, Math.max(0, Math.round(p.padBottom)))
    if (typeof p.keepRows === 'number') orgKeepRows = Math.min(5, Math.max(0, Math.round(p.keepRows)))
    if (typeof p.collect === 'boolean') orgCollect = p.collect
    if (typeof p.createBoxes === 'boolean') orgCreate = p.createBoxes
    if (typeof p.mergeStacks === 'boolean') orgMerge = p.mergeStacks
    if (typeof p.repack === 'boolean') orgRepack = p.repack
    if (typeof p.scopeSecure === 'boolean') orgSecure = p.scopeSecure
    if (typeof p.scopePockets === 'boolean') orgPockets = p.scopePockets
    if (typeof p.scopeRig === 'boolean') orgRig = p.scopeRig
    if (typeof p.shrinkRows === 'boolean') orgShrink = p.shrinkRows
    if (Array.isArray(p.boxes)) orgBoxSel = p.boxes.filter((k) => ORG_BOXES.includes(k as (typeof ORG_BOXES)[number]))
  }

  /** 存方案：名字为空就用「方案 N」；同名覆盖 */
  function orgSavePlan(): void {
    const name = orgPlanName.trim() || t('stash.org.plan.untitled', { n: Object.keys(orgPlans).length + 1 })
    orgPlans = { ...orgPlans, [name]: orgOpts() }
    orgPlanActive = name
    orgPlanName = ''
    orgPersistPlans()
    playSound('success')
    toast.success(t('stash.org.plan.saved'))
  }

  /** 套用某一套方案 */
  function orgApplyPlan(name: string): void {
    const p = orgPlans[name]
    if (!p) return
    orgApplyOpts(p)
    orgPlanActive = name
    orgDry = null
    playSound('ui')
    toast.info(t('stash.org.plan.loaded'))
  }

  /** 删掉一套方案（界面上先要一次确认） */
  function orgDeletePlan(name: string): void {
    const next = { ...orgPlans }
    delete next[name]
    orgPlans = next
    if (orgPlanActive === name) orgPlanActive = ''
    orgPlanDel = ''
    orgPersistPlans()
    playSound('pop')
  }

  /** 开抽屉时自动套用上次用过的方案；没有就不动当前勾选 */
  function orgLoadPlan(): void {
    orgReadPlans()
    const active = orgPlans[orgPlanActive]
    if (active) orgApplyOpts(active)
  }

  function openOrganize(): void {
    playSound('ui')
    orgOpen = true
    orgDry = null
    orgAsk = false
    orgLoadPlan()
  }

  function closeOrganize(): void {
    playSound('ui')
    orgOpen = false
    orgDry = null
    orgAsk = false
  }

  /** 只算不写：报告里的行数 / 最大空区就是「整理有没有用」的证据 */
  async function orgPreview(): Promise<void> {
    if (!currentId || orgBusy) return
    orgBusy = true
    try {
      orgDry = await phxStash.organize(currentId, orgOpts(), true)
      playSound('pop')
      if (!(orgDry.moved || orgDry.collected || orgDry.created || orgDry.merged)) toast.info(t('stash.org.nothing'))
    } catch (e) {
      toast.error(t('stash.toast.failed'))
      if (typeof e === 'string' && e) toast.error(e)
    } finally {
      orgBusy = false
    }
  }

  /** 落盘：Rust 侧写前自动备份，成功后重读对账 */
  async function orgApply(): Promise<void> {
    if (!currentId || orgBusy) return
    orgBusy = true
    try {
      const rep = await phxStash.organize(currentId, orgOpts(), false)
      playSound('success')
      toast.success(t('stash.org.done', { n: rep.moved }))
      // 抽屉留着别关：底部要露出「撤回这次整理」，否则玩家改错了只能去备份页翻
      lastBackup = rep.backup
      orgDry = null
      orgAsk = false
      await loadAll(currentId)
    } catch (e) {
      toast.error(t('stash.toast.failed'))
      if (typeof e === 'string' && e) toast.error(e)
    } finally {
      orgBusy = false
    }
  }

  /** 撤回上次整理：拿 Rust 写前备份回档（回档本身也会先把当前态留一份，互相可退） */
  async function orgUndo(): Promise<void> {
    if (!currentId || orgBusy || !lastBackup) return
    // backup_restore 要的是文件名主名（时间戳），不是整条路径
    const file = lastBackup.split(/[\\/]/).pop() ?? ''
    const backupId = file.replace(/\.json$/i, '')
    if (!backupId) {
      toast.error(t('stash.toast.failed'))
      return
    }
    orgBusy = true
    try {
      await phxBackup.restore(currentId, backupId)
      playSound('success')
      toast.success(t('stash.org.undoDone'))
      lastBackup = null
      orgDry = null
      await loadAll(currentId)
    } catch (e) {
      toast.error(t('stash.toast.failed'))
      if (typeof e === 'string' && e) toast.error(e)
    } finally {
      orgBusy = false
    }
  }

  function addMoney(tpl: string, amount: number): void {
    if (hasModded) return
    playSound('gain')
    if (tpl === '5449016a4bdc2d6f028b456f') rubles += amount
    else if (tpl === '569668774bdc2da2298b4568') euros += amount
    else dollars += amount
    void runOps([{ op: 'addMoney', tpl, amount }], false)
  }

  /// 自定义金额：只扫数字（千分位逗号、空格、全角都吃掉），夹到 1..1 亿；
  /// 认出来的值写回输入框做归一化，让玩家看清「我到底加了多少」
  function addCustomMoney(): void {
    const n = Math.min(100_000_000, Math.max(0, Number(moneyCustom.replace(/\D/g, '')) || 0))
    if (!n) return
    moneyCustom = String(n)
    addMoney(moneyPick, n)
  }

  function stepBonus(delta: number): void {
    const v = Math.max(0, bonusRows + delta)
    if (v === bonusRows) return
    playSound('ui')
    bonusRows = v
    void runOps([{ op: 'setBonusRows', count: v }], false)
  }

  /** 自绘右键菜单：把习惯动作放到右键上（原生右键菜单全站禁用，见视觉基线） */
  let ctxMenu = $state<{ x: number; y: number; id: string; container: boolean; weapon: boolean } | null>(null)

  function openItemMenu(ev: MouseEvent, it: { id: string; isContainer: boolean; isWeapon: boolean }): void {
    ev.preventDefault()
    selId = it.id
    const w = 188
    const h = it.isContainer ? 116 : 88
    ctxMenu = {
      x: Math.min(ev.clientX, window.innerWidth - w - 8),
      y: Math.min(ev.clientY, window.innerHeight - h - 8),
      id: it.id,
      container: it.isContainer,
      weapon: it.isWeapon,
    }
  }

  function closeItemMenu(): void {
    ctxMenu = null
  }

  function ctxOpenBox(): void {
    const id = ctxMenu?.id
    closeItemMenu()
    if (id) void openBox(id)
  }

  function ctxInspect(): void {
    const id = ctxMenu?.id
    closeItemMenu()
    if (!id) return
    playSound('pop')
    goto(resolve(`/inspect?id=${id}`))
  }

  function ctxRemove(): void {
    const id = ctxMenu?.id
    closeItemMenu()
    if (id) askRemove(id)
  }

  function askRemove(id: string): void {
    playSound('alert')
    dlgKind = 'one'
    dlgId = id
    dlgOpen = true
  }

  function askClearStash(): void {
    if (!items.length) return
    playSound('alert')
    dlgKind = 'stash'
    dlgOpen = true
  }

  function askClearEquip(): void {
    if (!equipment.some((s) => s.item) && !pockets.length) return
    playSound('alert')
    dlgKind = 'equip'
    dlgOpen = true
  }

  function confirmDlg(): void {
    if (dlgKind === 'one') {
      items = items.filter((i) => i.id !== dlgId)
      specialSlots = specialSlots.map((s) => (s.item?.id === dlgId ? { ...s, item: null } : s))
      if (spSel === dlgId) spSel = ''
      void runOps([{ op: 'removeItems', ids: [dlgId] }], true)
    } else if (dlgKind === 'stash') {
      const ids = items.map((i) => i.id)
      items = []
      void runOps([{ op: 'removeItems', ids }], true)
    } else {
      const ids = [
        ...equipment.filter((s) => s.item).map((s) => s.item!.id),
        ...pockets.map((p) => p.id)
      ]
      equipment = equipment.map((s) => ({ ...s, item: null }))
      pockets = []
      void runOps([{ op: 'removeItems', ids }], true)
    }
  }

  /** 只接受普通十进制有限数；小数值原样交给 Rust，整数不经过浮点取整。 */
  function parseLimitInput(raw: string): number | null {
    const s = raw.trim()
    if (!/^(?:\d+(?:\.\d*)?|\.\d+)$/.test(s)) return null
    const n = Number(s)
    return Number.isFinite(n) ? n : null
  }

  function openAddLimit(tpl: string, lim: PhxItemLimitRow): void {
    playSound('ui')
    addLimitTpl = tpl
    limitMeta = lim
    limitCurrent = String(lim.current)
    limitMaximum = String(lim.maximum)
    limitError = ''
  }

  function readLimitInputs(lim: PhxItemLimitRow): PhxItemLimitsInput | null {
    const current = parseLimitInput(limitCurrent)
    const maximum = lim.editableMaximum ? parseLimitInput(limitMaximum) : lim.maximum
    if (current === null || maximum === null) {
      limitError = t('stash.limit.invalid')
      playSound('alert')
      return null
    }
    limitError = ''
    return { current, maximum }
  }

  /** 已有实例：同一操作改当前余量与（仅耐久可改的）实例上限，成功后重读真实值。 */
  async function saveSelectedLimit(): Promise<void> {
    const it = editItem
    const lim = it?.limit
    if (!it || !lim || saving) return
    const input = readLimitInputs(lim)
    if (!input) return
    const ok = await runOps([{ op: 'setItemLimits', id: it.id, ...input }], true)
    if (ok) toast.success(t('stash.limit.saved'))
  }

  async function addItem(tpl: string): Promise<void> {
    if (saving) return
    playSound('gain')
    if (addTarget === 'pocket') {
      await runOps([{ op: 'addToPocket', tpl }], true)
      return
    }
    // 数量由「数量」步进器给；后端按堆叠上限自动拆成多行（stash.rs add_item_to_stash）
    // fillAmmo：弹匣 / 弹药包按模板默认弹种装满，关掉只加空壳
    const count = Math.min(9999, Math.max(1, Math.floor(addCount) || 1))
    let limits: PhxItemLimitsInput | undefined
    if (addLimitTpl === tpl && limitMeta) {
      const input = readLimitInputs(limitMeta)
      if (!input) return
      limits = input
    }
    const ok = await runOps([{ op: 'addItem', tpl, count, fillAmmo, ...(limits ? { limits } : {}) }], true)
    if (ok && addLimitTpl === tpl) {
      addLimitTpl = ''
      limitError = ''
    }
  }

  /** 口袋内换格（pocket1..pocket4）；目标格有物品时后端两者互换 */
  function moveInPocket(id: string, slot: string): void {
    void runOps([{ op: 'moveInPocket', id, slot }], true)
  }

  /** 口袋取出到仓库（走仓库放置引擎找空位） */
  function takeOutOfPocket(id: string): void {
    playSound('gain')
    void runOps([{ op: 'pocketTakeOut', id }], true)
  }

  function specialName(slot: string): string {
    const m = /^SpecialSlot(\d+)$/.exec(slot)
    return m ? t('stash.special.label', { n: m[1] }) : slot
  }

  /** 点特殊槽卡片：有物品则选中/取消，空槽只清空选中。 */
  function selectSpecial(id: string | undefined): void {
    playSound('ui')
    spSel = id ? (spSel === id ? '' : id) : ''
  }

  /** 特殊槽间移动/与占用槽互换；方向规则、保护和异常数据由 Rust 端校验后再备份写盘。 */
  function moveSpecial(id: string, slot: string): void {
    if (saving) return
    playSound('ui')
    void runOps([{ op: 'moveInSpecialSlot', id, slot }], true)
  }

  /** 全量刷新：当前档案 → 仓库页数据（仅 PMC） */
  async function loadAll(id: string): Promise<void> {
    const data = await phxStash.load(id)
    if (!data) {
      items = []
      equipment = []
      pockets = []
      specialSlots = []
      stashId = ''
      pocketsId = ''
      spSel = ''
      categories = []
      addable = []
      stashCols = 0
      stashRows = 0
      loaded = false
      return
    }
    items = data.items
    equipment = data.equipment
    pockets = data.pockets
    stashId = data.stashId ?? ''
    pocketsId = data.pocketsId ?? ''
    specialSlots = data.specialSlots ?? []
    categories = data.categories
    addable = data.addable
    rubles = data.rubles
    dollars = data.dollars
    euros = data.euros
    bonusRows = data.bonusRows
    hasModded = data.hasModded
    stashCols = data.gridCols
    stashRows = data.gridRows
    // 默认落在「全部物品」：多根树没有一个天然的默认分支，开局给全集最不容易找不到东西
    curCat = ''
    loaded = true
  }

  async function refresh(): Promise<void> {
    const id = await phxProfile.current()
    currentId = id ?? ''
    loaded = false
    booting = true
    seg = 'stash'
    fName = ''
    fId = ''
    aName = ''
    aDesc = false
    if (!currentId) {
      items = []
      equipment = []
      pockets = []
      specialSlots = []
      stashId = ''
      pocketsId = ''
      spSel = ''
      categories = []
      addable = []
      booting = false
      return
    }
    await loadAll(currentId)
    booting = false
  }

  onMount(() => {
    // 上次选的加钱币种
    try {
      const saved = localStorage.getItem(MONEY_PICK_KEY)
      if (saved && MONEY.some((m) => m.tpl === saved)) moneyPick = saved
    } catch {
      /* 读不到就用默认卢布 */
    }
    // 首页「口袋管理」直达装备栏：refresh() 内部会把 seg 重置回「仓库」，所以等它落地后再切
    const wantEquip = navIntent.stashTab === 'equip'
    if (wantEquip) navIntent.stashTab = ''
    void refresh().then(() => {
      if (wantEquip) seg = 'equip'
    })
    // 托盘「切换存档」后刷新仓库页（Rust 侧 emit）
    const off = listen('tray:profile-switched', () => void refresh())
    return () => {
      void off.then((unlisten) => unlisten())
    }
  })
</script>

{#snippet limitFields(lim: PhxItemLimitRow, existing: boolean)}
  <div class="limbox">
    <span class="limtitle">
      {t('stash.limit.title')} ·
      {lim.kind === 'durability'
        ? t('stash.limit.kind.durability')
        : lim.kind === 'medical'
          ? t('stash.limit.kind.medical')
          : t('stash.limit.kind.resource')}
    </span>
    <label class="limfield">
      <span>{t('stash.limit.current')}</span>
      <input
        class="limin"
        type="text"
        inputmode="decimal"
        autocomplete="off"
        aria-label={t('stash.limit.current')}
        value={limitCurrent}
        oninput={(e) => {
          limitCurrent = e.currentTarget.value
          limitError = ''
        }}
      />
    </label>
    {#if lim.editableMaximum}
      <label class="limfield">
        <span>{t('stash.limit.maximum')}</span>
        <input
          class="limin"
          type="text"
          inputmode="decimal"
          autocomplete="off"
          aria-label={t('stash.limit.maximum')}
          value={limitMaximum}
          oninput={(e) => {
            limitMaximum = e.currentTarget.value
            limitError = ''
          }}
        />
      </label>
    {:else}
      <span class="limfield">
        <span>{t('stash.limit.maximum')}</span>
        <span class="limfixed">{lim.maximum} · {t('stash.limit.fixed')}</span>
      </span>
    {/if}
    {#if existing}
      <button class="limapply" type="button" disabled={saving} onclick={() => void saveSelectedLimit()}>
        {t('stash.limit.apply')}
      </button>
    {:else}
      <span class="limhint">{t('stash.limit.newHint')}</span>
    {/if}
    {#if limitError}<span class="limerr" role="alert">{limitError}</span>{/if}
  </div>
{/snippet}

{#snippet slotTray()}
  <!-- 仓库侧也常驻口袋与模板特殊槽：从网格/容器可直接拖入，也可作为跨父级拖拽的来源。 -->
  <div class="pwrap tray-pockets">
    <div class="phead">
      {t('stash.slot.Pockets')}
      <span class="pcount">{pockets.length} / 4</span>
    </div>
    {#each POCKET_CELLS as cell, ci (cell)}
      {@const p = pockets.find((x) => (x.slotId ?? '') === cell)}
      <div
        class="pitem"
        role="group"
        class:vacant={!p}
        class:dragging={!!p && pocketDragId === p.id}
        class:dropok={pocketDropSlot === cell}
        bind:this={pocketEls[cell]}
        onpointerdown={(ev) => {
          if (p) pocketPointerDown(ev, p)
        }}
        onpointermove={pocketMoveDrag}
        onpointerup={pocketPointerUp}
        onpointercancel={cancelPocketDrag}
        ondragstart={(ev) => ev.preventDefault()}
      >
        <span class="pno">{ci + 1}</span>
        {#if p}
          <PhxItemIcon tpl={p.tpl} name={p.name} size="sm" square />
          <div class="iname">{p.name}{p.count > 1 ? ` ×${p.count}` : ''}</div>
          <div class="pmove">
            {#each POCKET_CELLS as target, ti (target)}
              <button
                class="pcell"
                type="button"
                class:on={target === cell}
                aria-label={`${t('stash.slot.Pockets')} ${ti + 1}`}
                onclick={() => moveInPocket(p.id, target)}
              >{ti + 1}</button>
            {/each}
          </div>
          <PhxTooltip label={t('stash.pocket.takeout')}>
            <button class="abtn" type="button" aria-label={t('stash.pocket.takeout')} disabled={saving} onclick={() => takeOutOfPocket(p.id)}>
              <PhxIcon markup={ICON.out} />
            </button>
          </PhxTooltip>
          <PhxTooltip label={t('stash.aria.del')}>
            <button class="abtn del" type="button" aria-label={t('stash.aria.del')} onclick={() => askRemove(p.id)}>
              <PhxIcon markup={ICON.trash} />
            </button>
          </PhxTooltip>
        {:else}
          <div class="pempty">{t('stash.pocket.empty')}</div>
        {/if}
      </div>
    {/each}
  </div>
  {#if specialSlots.length}
    <div class="pwrap spwrap tray-special">
      <div class="phead">
        {t('stash.special.title')}
        <span class="pcount">{specialSlots.filter((s) => s.item).length} / {specialSlots.length}</span>
      </div>
      <div class="spcards">
        {#each specialSlots as sp (sp.slot)}
          <button
            class="spitem"
            class:vacant={!sp.item}
            class:dragging={!!sp.item && slotDragId === sp.item.id}
            class:dropok={specialDropSlot === sp.slot}
            type="button"
            draggable="false"
            bind:this={slotEls[sp.slot]}
            aria-label={sp.item
              ? `${specialName(sp.slot)} · ${sp.item.name}`
              : `${specialName(sp.slot)} · ${t('stash.special.empty')}`}
            onclick={(e) => {
              if (e.detail === 0) selectSpecial(sp.item?.id)
            }}
            onpointerdown={(ev) => slotPointerDown(ev, sp)}
            onpointermove={slotMoveDrag}
            onpointerup={slotPointerUp}
            onpointercancel={cancelSlotDrag}
            ondragstart={(ev) => ev.preventDefault()}
          >
            {#if sp.item}
              <PhxItemIcon tpl={sp.item.tpl} name={sp.item.name} size="sm" square />
              <span class="spinfo">
                <span class="spname">{sp.item.name}{sp.item.count > 1 ? ` ×${sp.item.count}` : ''}</span>
                <span class="spid">{specialName(sp.slot)}</span>
              </span>
            {:else}
              <span class="spempty-ico">—</span>
              <span class="spinfo">
                <span class="spname dim">{specialName(sp.slot)}</span>
                <span class="spid">{t('stash.special.empty')}</span>
              </span>
            {/if}
          </button>
        {/each}
      </div>
    </div>
  {/if}
  {#if pocketDragPos && pocketDragId}
    <div
      class="gdrag slot-ghost"
      class:box-ghost={!!boxView}
      aria-hidden="true"
      style="transform:translate3d({pocketDragPos.x + 10}px, {pocketDragPos.y + 10}px, 0)"
    >
      <span class="gdrag-name">{pocketDragLabel}</span>
    </div>
  {/if}
  {#if slotDragPos && slotDragId}
    <div
      class="gdrag slot-ghost"
      class:box-ghost={!!boxView}
      aria-hidden="true"
      style="transform:translate3d({slotDragPos.x + 10}px, {slotDragPos.y + 10}px, 0)"
    >
      <span class="gdrag-name">{slotDragLabel}</span>
    </div>
  {/if}
{/snippet}

<div class="page" class:box-open={!!boxView}>
  <header class="main-head">
    <div>
      <div class="large-title">{t('nav.stash')}</div>
      <div class="head-meta">{metaText}</div>
    </div>
    <div class="head-actions">
      {#if seg === 'stash'}
        <button class="btn org" type="button" onclick={openOrganize} disabled={!loaded || !items.length || hasModded}>
          {t('stash.act.organize')}
        </button>
        <button class="btn ghost" type="button" onclick={() => { playSound('ui'); seg = 'add' }} disabled={!loaded}>
          {t('stash.act.addItem')}
        </button>
        <button class="btn ghost" type="button" onclick={() => switchView(viewMode === 'grid' ? 'list' : 'grid')} disabled={!canGrid}>
          {t('stash.view.toggle')}
        </button>
        <button class="btn danger-ghost" type="button" onclick={askClearStash} disabled={!items.length || saving}>
          {t('stash.act.clearStash')}
        </button>
      {:else if seg === 'add'}
        <button class="btn ghost" type="button" onclick={() => { playSound('ui'); curCat = '' }} disabled={!loaded}>
          {t('stash.act.allItems')}
        </button>
      {:else}
        <button class="btn danger-ghost" type="button" onclick={askClearEquip} disabled={saving || (!equipment.some((s) => s.item) && !pockets.length)}>
          {t('stash.act.clearEquip')}
        </button>
      {/if}
    </div>
  </header>

  <div class="body">
    <!-- 骨架层：镜像工具行 + 货币条/物品列表真实布局；数据就绪加 .gone 淡出，与新内容交叉淡化（感官层基线 §二） -->
    <div class="boot phx-boot" class:gone={!booting}>
      <!-- 骨架按新布局镜像：子页签 + 搜索行 / 左格子墙 + 右三卡 -->
      <div class="toolbar">
        <i class="phx-sk seg-sk"></i>
        <i class="phx-sk seg-sk"></i>
        <i class="phx-sk seg-sk"></i>
        <span class="fspacer"></span>
        <i class="phx-sk sfld-sk" style="flex:1;max-width:420px"></i>
        <i class="phx-sk sfld-sk" style="width:230px"></i>
        <i class="phx-sk abtn-sk"></i>
      </div>
      <div class="scroll">
        <div class="stashbody">
          <section class="qgroup grow">
            <div class="ghead">
              <i class="phx-sk slim" style="width:72px"></i>
              <span class="fspacer"></span>
              <i class="phx-sk abtn-sk"></i>
              <i class="phx-sk abtn-sk"></i>
            </div>
            <div class="gskel">
              {#each skRows(30) as r (r)}
                <i class="phx-sk gskel-cell"></i>
              {/each}
            </div>
          </section>
          <aside class="side">
            {#each skRows(3) as c (c)}
              <div class="card mini">
                <i class="phx-sk slim" style="width:72px"></i>
                {#each skRows(3) as r (r)}
                  <div class="between">
                    <i class="phx-sk slim" style="width:54px"></i>
                    <i class="phx-sk slim" style="width:70px"></i>
                  </div>
                {/each}
              </div>
            {/each}
          </aside>
        </div>
      </div>
    </div>
  {#if loaded}
    <div class="toolbar phx-fade-in">
      <PhxSegmented
        bind:value={seg}
        ariaLabel={t('stash.seg.aria')}
        options={[
          { value: 'stash', label: t('stash.seg.stash') },
          { value: 'add', label: t('stash.seg.add') },
          { value: 'equip', label: t('stash.seg.equip') }
        ]}
      />
      <span class="fspacer"></span>
      {#if seg === 'stash'}
        <div class="sfield growf">
          <span class="sico"><PhxIcon markup={ICON.search} /></span>
          <input type="text" placeholder={t('stash.search.inStash')} bind:value={fName} />
        </div>
        <div class="sfield idf">
          <input type="text" placeholder={t('stash.search.byTpl')} bind:value={fId} />
        </div>
        <button class="btn ghost sm" type="button" onclick={clearFilters} disabled={!fName && !fId}>
          {t('stash.filter.clear')}
        </button>
      {:else if seg === 'add'}
        <div class="sfield">
          <span class="sico"><PhxIcon markup={ICON.search} /></span>
          <input type="text" placeholder={t('stash.search.name')} bind:value={aName} />
        </div>
        <button class="ckdesc" type="button" onclick={toggleDesc} aria-pressed={aDesc}>
          <span class="ck" class:on={aDesc}></span>{t('stash.search.desc')}
        </button>
      {/if}
    </div>

    <div class="scroll phx-fade-in">
      {#if seg === 'stash'}
        {#if hasModded}
          <div class="warn">
            <span class="warn-ico"><PhxIcon markup={ICON.warn} /></span>
            <span>{t('stash.warn.modded')}</span>
          </div>
        {/if}
        <div class="stashbody">
          <section class="qgroup grow">
            <div class="ghead">
              <span class="gtitle">{viewMode === 'grid' ? t('stash.g.grid') : t('stash.g.items')}</span>
              <span class="gcount">{visItems.length}</span>
              <span class="fspacer"></span>
              {#if canGrid}
                <div class="vsw">
                  <button type="button" class:on={viewMode === 'grid'} onclick={() => switchView('grid')}>{t('stash.view.grid')}</button>
                  <button type="button" class:on={viewMode === 'list'} onclick={() => switchView('list')}>{t('stash.view.list')}</button>
                </div>
              {/if}
            </div>
            {#if viewMode === 'grid' && canGrid}
              <div class="gridwrap">
                <!-- 选中条常驻占位：只在选中时插入会把格子整体往下顶，鼠标一移就「跳一下」 -->
                <div class="gselslot">
                {#if selItem}
                  <div class="gsel">
                    <span class="gsname">{selItem.name}{selItem.count > 1 ? ` ×${selItem.count}` : ''}</span>
                    <span class="gsid">{selItem.tpl}</span>
                    {#if selItem.limit}
                      {@render limitFields(selItem.limit, true)}
                    {/if}
                    <span class="fspacer"></span>
                    {#if selItem.isWeapon}
                      <button class="gsbtn" type="button" onclick={() => { playSound('pop'); goto(resolve(`/inspect?id=${selItem!.id}`)) }}>
                        {t('stash.aria.inspect')}
                      </button>
                    {/if}
                    {#if selItem.isContainer}
                      <button class="gsbtn" type="button" onclick={() => void openBox(selItem!.id)}>
                        {t('stash.box.open')}
                      </button>
                    {/if}
                    <button class="gsbtn del" type="button" onclick={() => askRemove(selItem!.id)}>
                      {t('stash.aria.del')}
                    </button>
                  </div>
                {:else}
                  <div class="gsel idle">{t('stash.grid.hint')}</div>
                {/if}
                </div>
                <div class="gstage" bind:this={gstageEl} style="grid-template-columns:repeat({stashCols}, minmax(0, 1fr))">
                  <!-- 底格只用显式行列撑出真实舞台尺寸；物品与落点叠在同一尺寸的显式轨道层，
                       不在同一隐式网格里混排，旧数据越界也不会挤歪底格。 -->
                  {#each gridCells as c (`${c.x}:${c.y}`)}
                    <!-- 保护行斜纹：预览时先让玩家看见「这几行不会被碰」 -->
                    <span
                      class="gcell"
                      class:org-keep={previewing && c.y < orgKeepRows}
                      style="grid-column:{c.x + 1};grid-row:{c.y + 1}"
                    ></span>
                  {/each}
                  <div
                    class="gitems"
                    style="grid-template-columns:repeat({stashCols}, minmax(0, 1fr));grid-template-rows:repeat({stashRows}, minmax(0, 1fr))"
                  >
                    {#if stashTransferPreview?.prediction?.rect && dragId && (dragMoved || dragRot !== dragItem?.rot)}
                      <span
                        class="gdrop"
                        class:bad={!stashTransferPreview.prediction.valid}
                        aria-hidden="true"
                        style="grid-column:{stashTransferPreview.prediction.x + 1} / span {stashTransferPreview.prediction.footprint.w};grid-row:{stashTransferPreview.prediction.y + 1} / span {stashTransferPreview.prediction.footprint.h}"
                      ></span>
                    {/if}
                    {#each placeable as it (it.id)}
                      <button
                        class="gitem"
                        class:on={selId === it.id}
                        class:dragging={dragId === it.id}
                        class:pulse={justMoved === it.id}
                        class:org-move={previewing && orgMoveIds.has(it.id)}
                        class:org-take={previewing && orgTakeIds.has(it.id)}
                        type="button"
                        draggable="false"
                        style="grid-column:{it.x + 1} / span {it.rot ? it.h : it.w};grid-row:{it.y + 1} / span {it.rot ? it.w : it.h}"
                        onclick={(ev) => {
                          if (ev.detail === 0) selectItem(it.id)
                        }}
                        onpointerdown={(ev) => startDrag(ev, it)}
                        onpointermove={moveDrag}
                        onpointerup={(ev) => void endDrag(ev, it)}
                        onpointercancel={cancelDrag}
                        ondragstart={(ev) => ev.preventDefault()}
                        ondblclick={() => !boxView && it.isContainer && void openBox(it.id)}
                        oncontextmenu={(ev) => {
                          if (!boxView) openItemMenu(ev, it)
                        }}
                      >
                        <PhxItemIcon tpl={it.tpl} name={it.name} size={it.w * it.h > 1 ? 'lg' : 'md'} square />
                        <span class="gname" class:wide={it.w * it.h > 1}>
                          {it.w * it.h > 1 ? it.name : shortOf(it.name)}
                        </span>
                        {#if it.count > 1}<span class="gnum">×{it.count}</span>{/if}
                        {#if it.modded}<span class="gmod"><PhxIcon markup={ICON.warn} /></span>{/if}
                        {#if previewing && orgTakeIds.has(it.id)}
                          <span class="org-tag">{t('stash.org.tagBox')}</span>
                        {/if}
                      </button>
                    {/each}
                  </div>
                </div>

                {#if dragPos && dragItem}
                  <div
                    class="gdrag"
                    class:box-ghost={!!boxView}
                    style="transform:translate3d({dragPos.x - dragBox.lx}px, {dragPos.y - dragBox.ly}px, 0) scale(1.03);width:{dragBox.w}px;height:{dragBox.h}px"
                  >
                    <span class="gdrag-name">{dragLabel}</span>
                  </div>
                {/if}


                <div class="ghint">{t('stash.grid.hint')}</div>
                {#if !visItems.length}<div class="empty">{t('stash.grid.empty')}</div>{/if}
              </div>
            {:else}
              <div class="qcard">
                {#each visItems as it (it.id)}
                  <div class="mrow">
                    <PhxItemIcon tpl={it.tpl} name={it.name} square />
                    <div class="iname">{it.name}{it.count > 1 ? ` ×${it.count}` : ''}</div>
                    <span class="mmod" class:show={it.modded}><PhxIcon markup={ICON.warn} /></span>
                    <span class="iid">{it.tpl}</span>
                    <div class="acts">
                      {#if it.limit}
                        <button
                          class="abtn"
                          type="button"
                          aria-label={t('stash.limit.open')}
                          onclick={() => {
                            switchView('grid')
                            selId = it.id
                          }}
                        >
                          <span class="limglyph">{t('stash.limit.short')}</span>
                        </button>
                      {/if}
                      {#if it.isWeapon}
                        <!-- 检视入口（10 屏弹窗已落地）：武器行跳转检视页并自动开弹窗 -->
                        <PhxTooltip label={t('stash.aria.inspect')}>
                          <button class="abtn" type="button" aria-label={t('stash.aria.inspect')} onclick={() => { playSound('pop'); goto(resolve(`/inspect?id=${it.id}`)) }}>
                            <PhxIcon markup={ICON.search} />
                          </button>
                        </PhxTooltip>
                      {/if}
                      <PhxTooltip label={t('stash.aria.del')}>
                        <button class="abtn del" type="button" aria-label={t('stash.aria.del')} onclick={() => askRemove(it.id)}>
                          <PhxIcon markup={ICON.trash} />
                        </button>
                      </PhxTooltip>
                    </div>
                  </div>
                {/each}
                {#if !visItems.length}<div class="empty">{t('stash.empty.none')}</div>{/if}
              </div>
            {/if}
            {#if visItems.length}
              <div class="tfoot">
                {t('stash.foot', { n: visItems.length, m: moddedCount })}
              </div>
            {/if}
          </section>

          <aside class="side">
            <div class="card mini stash-access">
              {@render slotTray()}
            </div>
            <div class="card mini">
              <div class="mini-h">{t('stash.money.title')}<span class="muted" style="font-weight:400">{t('stash.money.note')}</span></div>
              {#each MONEY as m (m.tpl)}
                <div class="mrow">
                  <span class="msym">{m.sym}</span>
                  <span class="mval">{fmtMoney(m.get())}</span>
                  <PhxTooltip label={t('stash.aria.addMoney', { sym: m.sym })}>
                    <button class="madd" type="button" aria-label={t('stash.aria.addMoney', { sym: m.sym })} disabled={hasModded || saving} onclick={() => addMoney(m.tpl, m.add)}>
                      <PhxIcon markup={ICON.plus} />
                    </button>
                  </PhxTooltip>
                </div>
              {/each}
              <div class="mcur" role="group" aria-label={t('stash.money.pick')}>
                {#each MONEY as m (m.tpl)}
                  <button
                    class="mcur-b"
                    class:on={moneyPick === m.tpl}
                    type="button"
                    aria-pressed={moneyPick === m.tpl}
                    aria-label={t('stash.money.pickAs', { sym: m.sym })}
                    disabled={hasModded || saving}
                    onclick={() => pickMoney(m.tpl)}
                  >
                    {m.sym}
                  </button>
                {/each}
              </div>
              <div class="macts">
                <button class="chip" type="button" disabled={hasModded || saving} onclick={() => addMoney(moneyPick, 1000000)}>+ {t('stash.money.m1')} {moneySym}</button>
                <button class="chip" type="button" disabled={hasModded || saving} onclick={() => addMoney(moneyPick, 10000000)}>+ {t('stash.money.m10')} {moneySym}</button>
              </div>
              <div class="mcust">
                <input
                  class="minput"
                  type="text"
                  inputmode="numeric"
                  autocomplete="off"
                  spellcheck="false"
                  aria-label={t('stash.money.custom')}
                  placeholder={t('stash.money.custom')}
                  bind:value={moneyCustom}
                  oninput={() => (moneyCustom = moneyCustom.replace(/\D/g, '').slice(0, 9))}
                  onkeydown={(e) => {
                    if (e.key === 'Enter') addCustomMoney()
                  }}
                  disabled={hasModded || saving}
                />
                <button
                  class="chip cust-add"
                  type="button"
                  disabled={hasModded || saving || !moneyCustom}
                  onclick={addCustomMoney}
                >{t('stash.money.customAdd')} {moneySym}</button>
              </div>
            </div>

            <div class="card mini">
              <div class="mini-h">{t('stash.stat.title')}</div>
              <div class="between"><span class="muted">{t('stash.stat.items')}</span><span class="num">{items.length}</span></div>
              <div class="between">
                <span class="muted">{t('stash.stat.used')}</span>
                <span class="num">{usedCells} / {freeCells}</span>
              </div>
              <div class="between" style="border-top:1px solid var(--phx-sep);padding-top:8px;margin-top:8px">
                <span class="muted">{t('stash.bonus')}</span>
                <div class="step">
                  <button type="button" aria-label="-2" onclick={() => stepBonus(-2)}>−</button>
                  <span class="num">{bonusRows}</span>
                  <button type="button" aria-label="+2" onclick={() => stepBonus(2)}>＋</button>
                </div>
              </div>
            </div>

            <div class="card mini">
              <div class="mini-h">{t('stash.quick.add')}<span class="muted" style="font-weight:400">{t('stash.quick.from')}</span></div>
              <div class="sfield">
                <span class="sico"><PhxIcon markup={ICON.search} /></span>
                <input type="text" placeholder={t('stash.quick.ph')} bind:value={aName} />
              </div>
              {#each quickAddable as a (a.tpl)}
                <div class="qrow">
                  <span class="qname">{a.name}</span>
                  <span class="qiid">{a.tpl.slice(0, 8)}…</span>
                  <div class="qacts">
                    {#if a.limit && addLimitTpl !== a.tpl}
                      <button class="limopen" type="button" onclick={() => openAddLimit(a.tpl, a.limit!)}>
                        {t('stash.limit.open')}
                      </button>
                    {/if}
                    <button class="qadd" type="button" disabled={saving} onclick={() => void addItem(a.tpl)}>{t('stash.act.add')}</button>
                  </div>
                  {#if a.limit && addLimitTpl === a.tpl}
                    {@render limitFields(a.limit, false)}
                  {/if}
                </div>
              {/each}
              {#if !quickAddable.length}<div class="qnone">{t('stash.empty.none')}</div>{/if}
            </div>
          </aside>
        </div>
      {:else if seg === 'add'}
        <!-- 警示横幅：对齐参考 ItemsAdding 顶部 Warning -->
        <div class="warn">
          <span class="warn-ico"><PhxIcon markup={ICON.warn} /></span>
          <span>{t('stash.warn.presets')}</span>
        </div>
        <div class="addwrap">
          {#snippet catNode(c: { id: string; name: string }, depth: number)}
            <button
              class="titem"
              class:sub={depth > 0}
              style:padding-left={`${10 + depth * 18}px`}
              type="button"
              class:on={curCat === c.id}
              onclick={() => { playSound('ui'); curCat = c.id }}
            >
              <span class="tico"></span>{catLabel(c)}
            </button>
            {#each subsOf(c.id) as kid (kid.id)}
              {@render catNode(kid, depth + 1)}
            {/each}
          {/snippet}
          <aside class="tree">
            {#each topCats as top (top.id)}
              {@render catNode(top, 0)}
            {/each}
            <button class="titem" type="button" class:on={!curCat} onclick={() => { playSound('ui'); curCat = '' }}>
              <span class="tico"></span>{t('stash.tree.all')}
            </button>
          </aside>
          <section class="qgroup alist">
            <div class="ghead">
              <span class="gtitle">{t('stash.g.addable')}</span>
              <span class="gcount">{visAddable.length}</span>
            </div>
            <!-- 目标：仓库网格 / 口袋（口袋四个 1×1 格，满了要先去取出） -->
            <div class="atarget">
              <span class="atlabel">{t('stash.add.target')}</span>
              <button
                class="atchip"
                type="button"
                class:on={addTarget === 'stash'}
                onclick={() => { playSound('ui'); addTarget = 'stash' }}
              >{t('stash.add.target.stash')}</button>
              <button
                class="atchip"
                type="button"
                class:on={addTarget === 'pocket'}
                onclick={() => { playSound('ui'); addTarget = 'pocket'; addLimitTpl = ''; limitError = '' }}
              >{t('stash.add.target.pocket')}</button>
              {#if addTarget === 'pocket'}
                <span class="atnote">{pockets.length} / 4</span>
              {:else}
                <!-- 数量：一次加多件，后端按堆叠上限自动拆行（口袋只有 1 格，不出这个控件） -->
                <span class="atlabel">{t('stash.add.count')}</span>
                <div class="stepbox">
                  <button
                    class="stepbtn"
                    type="button"
                    disabled={addCount <= 1}
                    onclick={() => { playSound('ui'); addCount = Math.max(1, addCount - 1) }}
                  >−</button>
                  <input
                    class="stepin"
                    type="text"
                    inputmode="numeric"
                    aria-label={t('stash.add.count')}
                    value={String(addCount)}
                    oninput={(e) => {
                      const n = Number(e.currentTarget.value.replace(/\D/g, ''))
                      addCount = Number.isFinite(n) ? Math.min(9999, Math.max(1, n)) : 1
                    }}
                  />
                  <button
                    class="stepbtn"
                    type="button"
                    disabled={addCount >= 9999}
                    onclick={() => { playSound('ui'); addCount = Math.min(9999, addCount + 1) }}
                  >+</button>
                </div>
                <!-- 弹匣 / 弹药包装弹：装好的子弹在存档里是容器下的独立子项，
                     不写这一条进游戏就是 0/30、0/120（2026-11-30 B 站反馈） -->
                <span class="atlabel">{t('stash.add.fillAmmo')}</span>
                <PhxSwitch bind:checked={fillAmmo} label={t('stash.add.fillAmmo')} />
              {/if}
            </div>
            <div class="qcard">
              {#each visAddable as a (a.tpl)}
                <div class="arow">
                  <PhxItemIcon tpl={a.tpl} name={a.name} square />
                  <div class="iname">{a.name}</div>
                  <span class="iid">{a.tpl}</span>
                  <div class="aacts">
                    {#if a.limit && addTarget === 'stash' && addLimitTpl !== a.tpl}
                      <button class="limopen" type="button" onclick={() => openAddLimit(a.tpl, a.limit!)}>
                        {t('stash.limit.open')}
                      </button>
                    {/if}
                    <button class="addbtn" type="button" disabled={saving} onclick={() => void addItem(a.tpl)}>
                      {t('stash.act.add')}
                    </button>
                  </div>
                  {#if a.limit && addTarget === 'stash' && addLimitTpl === a.tpl}
                    {@render limitFields(a.limit, false)}
                  {/if}
                </div>
              {/each}
              {#if !visAddable.length}<div class="empty">{t('stash.empty.none')}</div>{/if}
            </div>
          </section>
        </div>
      {:else}
        <section class="qgroup">
          <div class="ghead">
            <span class="gtitle">{t('stash.g.equip')}</span>
            <span class="gcount">{equipment.length}</span>
          </div>
          <div class="qcard">
            {#each equipment as s (s.slot)}
              <div class="srow">
                <span class="slotname">{slotName(s.slot)}</span>
                {#if s.item}
                  <PhxItemIcon tpl={s.item.tpl} name={s.item.name} square />
                  <div class="iname">{s.item.name}</div>
                  <span class="mmod" class:show={s.item.modded}><PhxIcon markup={ICON.warn} /></span>
                  <span class="iid">{s.item.tpl}</span>
                  <div class="acts">
                    <PhxTooltip label={t('stash.aria.unequip')}>
                      <button class="abtn del" type="button" aria-label={t('stash.aria.unequip')} onclick={() => askRemove(s.item!.id)}>
                        <PhxIcon markup={ICON.trash} />
                      </button>
                    </PhxTooltip>
                  </div>
                {:else}
                  <span class="icon-b empty-ico">—</span>
                  <div class="iname dim">{t('stash.row.empty')}</div>
                  <span class="mmod"></span>
                  <span class="iid dim">—</span>
                  <div class="acts"></div>
                {/if}
              </div>
            {/each}
            <!-- 口袋：四个 1×1 格（pocket1..pocket4），可换格 / 取出 / 删除 -->
            <div class="pwrap">
              <div class="phead">
                {t('stash.slot.Pockets')}
                <span class="pcount">{pockets.length} / 4</span>
              </div>
              {#each POCKET_CELLS as cell, ci (cell)}
                {@const p = pockets.find((x) => (x.slotId ?? '') === cell)}
                <div
                  class="pitem"
                  role="group"
                  class:vacant={!p}
                  class:dragging={!!p && pocketDragId === p.id}
                  class:dropok={pocketDropSlot === cell}
                  bind:this={pocketEls[cell]}
                  onpointerdown={(ev) => {
                    if (p) pocketPointerDown(ev, p)
                  }}
                  onpointermove={pocketMoveDrag}
                  onpointerup={pocketPointerUp}
                  onpointercancel={cancelPocketDrag}
                  ondragstart={(ev) => ev.preventDefault()}
                >
                  <span class="pno">{ci + 1}</span>
                  {#if p}
                    <PhxItemIcon tpl={p.tpl} name={p.name} size="sm" square />
                    <div class="iname">{p.name}{p.count > 1 ? ` ×${p.count}` : ''}</div>
                    <div class="pmove">
                      {#each POCKET_CELLS as target, ti (target)}
                        <button
                          class="pcell"
                          type="button"
                          class:on={target === cell}
                          aria-label={`${t('stash.slot.Pockets')} ${ti + 1}`}
                          onclick={() => moveInPocket(p.id, target)}
                        >{ti + 1}</button>
                      {/each}
                    </div>
                    <PhxTooltip label={t('stash.pocket.takeout')}>
                      <button class="abtn" type="button" aria-label={t('stash.pocket.takeout')} disabled={saving} onclick={() => takeOutOfPocket(p.id)}>
                        <PhxIcon markup={ICON.out} />
                      </button>
                    </PhxTooltip>
                    <PhxTooltip label={t('stash.aria.del')}>
                      <button class="abtn del" type="button" aria-label={t('stash.aria.del')} onclick={() => askRemove(p.id)}>
                        <PhxIcon markup={ICON.trash} />
                      </button>
                    </PhxTooltip>
                  {:else}
                    <div class="pempty">{t('stash.pocket.empty')}</div>
                  {/if}
                </div>
              {/each}
            </div>
            <!-- SPT 5 特殊槽：模板声明的独立装备槽（SpecialSlot*），不是口袋格，不计入 4 格口袋。 -->
            {#if specialSlots.length}
              <div class="pwrap spwrap">
                <div class="phead">
                  {t('stash.special.title')}
                  <span class="pcount">{specialSlots.filter((s) => s.item).length} / {specialSlots.length}</span>
                </div>
                <div class="spcards">
                  {#each specialSlots as sp (sp.slot)}
                    {@const active = !!sp.item && spSel === sp.item.id}
                    <button
                      class="spitem"
                      class:on={active}
                      class:vacant={!sp.item}
                      class:dragging={!!sp.item && slotDragId === sp.item.id}
                      class:dropok={specialDropSlot === sp.slot}
                      type="button"
                      draggable="false"
                      bind:this={slotEls[sp.slot]}
                      aria-pressed={active}
                      aria-label={sp.item
                        ? `${specialName(sp.slot)} · ${sp.item.name}`
                        : `${specialName(sp.slot)} · ${t('stash.special.empty')}`}
                      onclick={(e) => {
                        if (e.detail === 0) selectSpecial(sp.item?.id)
                      }}
                      onpointerdown={(ev) => slotPointerDown(ev, sp)}
                      onpointermove={slotMoveDrag}
                      onpointerup={slotPointerUp}
                      onpointercancel={cancelSlotDrag}
                      ondragstart={(ev) => ev.preventDefault()}
                    >
                      {#if sp.item}
                        <PhxItemIcon tpl={sp.item.tpl} name={sp.item.name} size="sm" square />
                        <span class="spinfo">
                          <span class="spname">{sp.item.name}{sp.item.count > 1 ? ` ×${sp.item.count}` : ''}</span>
                          <span class="spid">{specialName(sp.slot)} · {sp.item.tpl}</span>
                        </span>
                      {:else}
                        <span class="spempty-ico">—</span>
                        <span class="spinfo">
                          <span class="spname dim">{specialName(sp.slot)}</span>
                          <span class="spid">{t('stash.special.empty')}</span>
                        </span>
                      {/if}
                    </button>
                  {/each}
                </div>
                {#if spSelRow?.item}
                  {@const it = spSelRow.item}
                  <div class="gsel spdetail">
                    <span class="gsname">{it.name}{it.count > 1 ? ` ×${it.count}` : ''}</span>
                    <span class="gsid">{it.tpl}</span>
                    {#if it.modded}<span class="mmod show"><PhxIcon markup={ICON.warn} /></span>{/if}
                    {#if it.limit}
                      {@render limitFields(it.limit, true)}
                    {/if}
                    <span class="fspacer"></span>
                    {#if it.isWeapon}
                      <button class="gsbtn" type="button" onclick={() => { playSound('pop'); goto(resolve(`/inspect?id=${it.id}`)) }}>
                        {t('stash.aria.inspect')}
                      </button>
                    {/if}
                    {#if it.isContainer}
                      <button class="gsbtn" type="button" onclick={() => void openBox(it.id)}>
                        {t('stash.box.open')}
                      </button>
                    {/if}
                    <button class="gsbtn del" type="button" disabled={saving} onclick={() => askRemove(it.id)}>
                      {t('stash.aria.del')}
                    </button>
                  </div>
                  <div class="spdest">
                    <span class="splabel">{t('stash.special.detail')}</span>
                    {#each specialSlots as target (target.slot)}
                      {#if target.slot !== spSelRow?.slot}
                        <button
                          class="spmove"
                          type="button"
                          disabled={saving}
                          onclick={() => moveSpecial(it.id, target.slot)}
                        >{t('stash.special.swapTo', { slot: specialName(target.slot) })}</button>
                      {/if}
                    {/each}
                  </div>
                  <div class="sphint">{t('stash.special.swapNote')}</div>
                {:else}
                  <div class="sphint">{t('stash.special.note')}</div>
                {/if}
              </div>
            {/if}
            {#if pocketDragPos && pocketDragId}
              <div
                class="gdrag slot-ghost"
                class:box-ghost={!!boxView}
                aria-hidden="true"
                style="transform:translate3d({pocketDragPos.x + 10}px, {pocketDragPos.y + 10}px, 0)"
              >
                <span class="gdrag-name">{pocketDragLabel}</span>
              </div>
            {/if}
            {#if slotDragPos && slotDragId}
              <div
                class="gdrag slot-ghost"
                class:box-ghost={!!boxView}
                aria-hidden="true"
                style="transform:translate3d({slotDragPos.x + 10}px, {slotDragPos.y + 10}px, 0)"
              >
                <span class="gdrag-name">{slotDragLabel}</span>
              </div>
            {/if}
          </div>
        </section>
      {/if}
    </div>
  {:else}
    <div class="empty">{t('stash.empty.noprofile')}</div>
  {/if}
  </div>
</div>

{#if boxView}
  <!-- 容器浮窗：遮罩只负责压暗，不吃指针；这样网格、口袋与特殊槽仍可作为同一次拖拽的来源/落点。关闭走 × 或 Esc。 -->
  <div class="box-mask" aria-hidden="true"></div>
  <div
    class="box-card"
    class:floating={!!boxFloat}
    role="dialog"
    aria-modal="false"
    aria-label={t('stash.box.title')}
    tabindex="-1"
    bind:this={boxCardEl}
    style={boxFloat ? `left:${boxFloat.x}px;top:${boxFloat.y}px;transform:none` : undefined}
  >
    <div
      class="box-head"
      role="presentation"
      onpointerdown={boxFloatDown}
      onpointermove={boxFloatMove}
      onpointerup={boxFloatUp}
      onpointercancel={(e) => endBoxFloatPointer(e)}
    >
      <span class="box-name">{boxView.name}</span>
      <span class="box-dim">{boxView.cols} × {boxView.rows}</span>
      <button
        class="box-tidy"
        type="button"
        disabled={boxTidy || boxView.items.length === 0}
        onclick={() => void tidyBoxNow()}
      >{boxTidy ? t('stash.box.tidying') : t('stash.box.tidy')}</button>
      <button class="box-x" type="button" aria-label={t('stash.box.close')} onclick={closeBox}>×</button>
    </div>
    {#if boxView.grids > 1}
      <div class="box-note">{t('stash.box.multi', { n: boxView.grids })}</div>
    {/if}
    <!-- 空格层与物品层分开：两层用同一套轨道，空格才能按序号对齐。
         混在一个网格里时，物品先占了显式格子，空格会被自动排到剩下的位置，
         结果是「第 1 列第 1 行」的按钮其实画在第 8 列（2026-12-05 真机抓到的错位）。 -->
    <div class="box-stage" bind:this={boxStageEl} style="--cols:{boxView.cols};--rows:{boxView.rows}">
      <div
        class="box-cells"
        style="grid-template-columns:repeat({boxView.cols}, minmax(0, 1fr))"
      >
        {#each boxCells as cell (cell)}
          <!-- 空格按钮：点它把选中的东西挪到这一格 -->
          {@const cx = cell % boxView.cols}
          {@const cy = Math.floor(cell / boxView.cols)}
          <button
            class="box-cell"
            type="button"
            aria-label={t('stash.box.cell', { x: cx + 1, y: cy + 1 })}
            onclick={() => void boxDrop(cx, cy)}
          ></button>
        {/each}
      </div>
      <div
        class="box-items"
        style="grid-template-columns:repeat({boxView.cols}, minmax(0, 1fr));grid-template-rows:repeat({boxView.rows}, minmax(0, 1fr))"
      >
        {#if boxTransferPreview?.prediction?.rect && boxDrag && (boxDragMoved || boxDragRot !== boxDragItem?.rot)}
          <span
            class="box-drop"
            class:bad={!boxTransferPreview.prediction.valid}
            aria-hidden="true"
            style="grid-column:{boxTransferPreview.prediction.x + 1} / span {boxTransferPreview.prediction.footprint.w};grid-row:{boxTransferPreview.prediction.y + 1} / span {boxTransferPreview.prediction.footprint.h}"
          ></span>
        {/if}
        {#each boxPlaceable as it (it.id)}
          <button
            class="box-item"
            class:on={boxSel === it.id}
            class:dragging={boxDrag === it.id}
            type="button"
            draggable="false"
            style="grid-column:{it.x + 1} / span {it.rot ? it.h : it.w};grid-row:{it.y + 1} / span {it.rot ? it.w : it.h}"
            onclick={(e) => e.detail === 0 && boxPick(it.id)}
            onpointerdown={(e) => boxPointerDown(e, it.id)}
            onpointermove={boxMoveDrag}
            onpointerup={(e) => void boxPointerUp(e)}
            onpointercancel={cancelBoxDrag}
            ondragstart={(e) => e.preventDefault()}
          >
            <span class="box-iname">{shortOf(it.name)}</span>
            {#if it.count > 1}<span class="box-num">×{it.count}</span>{/if}
          </button>
        {/each}
      </div>
    </div>
    <div class="box-foot">
      <span class="box-hint">{boxSel ? t('stash.box.hintPick') : t('stash.box.hintIdle')}</span>
      {#if boxNote}<span class="box-note">{boxNote}</span>{/if}
      {#if boxErr}<span class="box-err">{boxErr}</span>{/if}
    </div>
  </div>
  {#if boxDragPos && boxDragItem}
    <div
      class="gdrag box-ghost"
      aria-hidden="true"
      style="transform:translate3d({boxDragPos.x - boxDragBox.lx}px, {boxDragPos.y - boxDragBox.ly}px, 0) scale(1.03);width:{boxDragBox.w}px;height:{boxDragBox.h}px"
    >
      <span class="gdrag-name">{boxDragLabel}</span>
    </div>
  {/if}
{/if}

{#if orgOpen}
  <!-- 遮罩用 button：与抽屉同一交互语义，且天然可聚焦、可 Esc 关闭（a11y 硬门禁） -->
  <button
    class="org-scrim"
    type="button"
    aria-label={t('stash.org.close')}
    transition:fade={{ duration: reduceMotion() ? 0 : 180 }}
    onclick={closeOrganize}
  ></button>
  <aside
    class="org-drawer"
    aria-label={t('stash.org.title')}
    in:fly={{ x: 140, duration: reduceMotion() ? 0 : 480, easing: springOut }}
    out:fly={{ x: 160, duration: reduceMotion() ? 0 : 200, easing: cubicIn }}
  >
    <div class="org-head">
      <b>{t('stash.org.title')}</b>
      <button class="org-x" type="button" aria-label={t('stash.org.close')} onclick={closeOrganize}>×</button>
    </div>
    <div class="org-body">
      <div class="org-sec">
        <div class="org-st">{t('stash.org.strategy')}</div>
        <div class="org-pills">
          {#each ORG_STRATEGIES as s (s)}
            <button class="org-pill" class:on={orgStrategy === s} type="button" onclick={() => { playSound('ui'); orgStrategy = s; orgDry = null }}>
              {t(`stash.org.strategy.${s}` as MessageKey)}
            </button>
          {/each}
        </div>
      </div>

      <div class="org-sec">
        <div class="org-st">{t('stash.org.corner')}</div>
        <div class="org-pills">
          {#each ORG_CORNERS as c (c)}
            <button class="org-pill" class:on={orgCorner === c} type="button" onclick={() => { playSound('ui'); orgCorner = c; orgDry = null }}>
              {t(`stash.org.corner.${c}` as MessageKey)}
            </button>
          {/each}
        </div>
      </div>

      <div class="org-sec">
        <div class="org-st">{t('stash.org.pad')}</div>
        <div class="org-steppers">
          <div class="org-step">
            <span>{t('stash.org.padTop')}</span>
            <div class="stepbox">
              <button class="stepbtn" type="button" aria-label={t('stash.org.minus')} disabled={orgPadTop <= 0} onclick={() => { orgPadTop = Math.max(0, orgPadTop - 1); orgDry = null }}>−</button>
              <span class="stepval">{orgPadTop}</span>
              <button class="stepbtn" type="button" aria-label={t('stash.org.plus')} disabled={orgPadTop >= 3} onclick={() => { orgPadTop = Math.min(3, orgPadTop + 1); orgDry = null }}>＋</button>
            </div>
          </div>
          <div class="org-step">
            <span>{t('stash.org.padBottom')}</span>
            <div class="stepbox">
              <button class="stepbtn" type="button" aria-label={t('stash.org.minus')} disabled={orgPadBottom <= 0} onclick={() => { orgPadBottom = Math.max(0, orgPadBottom - 1); orgDry = null }}>−</button>
              <span class="stepval">{orgPadBottom}</span>
              <button class="stepbtn" type="button" aria-label={t('stash.org.plus')} disabled={orgPadBottom >= 3} onclick={() => { orgPadBottom = Math.min(3, orgPadBottom + 1); orgDry = null }}>＋</button>
            </div>
          </div>
        </div>
        <div class="org-st" style="margin-top:12px">{t('stash.org.keep')}</div>
        <div class="stepbox">
          <button class="stepbtn" type="button" aria-label={t('stash.org.minus')} disabled={orgKeepRows <= 0} onclick={() => { orgKeepRows = Math.max(0, orgKeepRows - 1); orgDry = null }}>−</button>
          <span class="stepval">{orgKeepRows}</span>
          <button class="stepbtn" type="button" aria-label={t('stash.org.plus')} disabled={orgKeepRows >= 5} onclick={() => { orgKeepRows = Math.min(5, orgKeepRows + 1); orgDry = null }}>＋</button>
        </div>
      </div>

      <div class="org-sec">
        <div class="org-st">{t('stash.org.scope')}</div>
        <div class="swrow">
          <span class="org-lbl">{t('stash.org.scope.secure')}</span>
          <PhxSwitch bind:checked={orgSecure} label={t('stash.org.scope.secure')} />
        </div>
        <div class="swrow">
          <span class="org-lbl">{t('stash.org.scope.rig')}</span>
          <PhxSwitch bind:checked={orgRig} label={t('stash.org.scope.rig')} />
        </div>
        <div class="swrow">
          <span class="org-lbl">{t('stash.org.scope.pockets')}</span>
          <PhxSwitch bind:checked={orgPockets} label={t('stash.org.scope.pockets')} />
        </div>
        <div class="swrow">
          <span class="org-lbl">{t('stash.org.scope.shrink')}</span>
          <PhxSwitch bind:checked={orgShrink} label={t('stash.org.scope.shrink')} />
        </div>
        <div class="org-next">{t('stash.org.scope.hint')}</div>
      </div>

      <div class="org-sec">
        <div class="org-head-row">
          <span class="org-st">{t('stash.org.collect')}</span>
          <PhxSwitch bind:checked={orgCollect} label={t('stash.org.collect')} />
        </div>
        {#if orgCollect}
          <div class="org-pills">
            {#each ORG_BOXES as k (k)}
              <button class="org-pill" class:on={orgBoxSel.includes(k)} type="button" onclick={() => toggleBox(k)}>
                {t(`stash.org.box.${k}` as MessageKey)}
              </button>
            {/each}
          </div>
          <div class="org-check">
            <PhxSwitch bind:checked={orgMerge} label={t('stash.org.merge')} />
            <span>{t('stash.org.merge')}</span>
          </div>
          <div class="org-check">
            <PhxSwitch bind:checked={orgRepack} label={t('stash.org.repack')} />
            <span>{t('stash.org.repack')}</span>
          </div>
        {:else}
          <div class="org-next">{t('stash.org.collect.hint')}</div>
        {/if}
      </div>

      <div class="org-sec">
        <div class="org-head-row">
          <span class="org-st">{t('stash.org.create')}</span>
          <PhxSwitch bind:checked={orgCreate} label={t('stash.org.create')} />
        </div>
        <div class="org-next">{t('stash.org.create.hint')}</div>
      </div>

      <div class="org-sec">
        <div class="org-head-row">
          <span class="org-st">{t('stash.org.plan')}</span>
          <span class="org-plan-count">{Object.keys(orgPlans).length}</span>
        </div>
        <div class="org-plan-row">
          <input
            class="org-plan-name"
            type="text"
            maxlength="16"
            placeholder={t('stash.org.plan.ph')}
            aria-label={t('stash.org.plan.ph')}
            bind:value={orgPlanName}
            onkeydown={(e) => e.key === 'Enter' && orgSavePlan()}
          />
          <button class="btn ghost sm" type="button" onclick={orgSavePlan}>{t('stash.org.plan.save')}</button>
        </div>
        {#if Object.keys(orgPlans).length}
          <div class="org-plans">
            {#each Object.keys(orgPlans) as name (name)}
              {#if orgPlanDel === name}
                <span class="org-plan-del">
                  <span class="org-plan-ask">{t('stash.org.plan.delAsk', { name })}</span>
                  <button class="org-plan-x" type="button" onclick={() => orgDeletePlan(name)}>{t('stash.org.confirmYes')}</button>
                  <button class="org-plan-x" type="button" onclick={() => (orgPlanDel = '')}>{t('stash.org.cancel')}</button>
                </span>
              {:else}
                <span class="org-plan-chip" class:on={orgPlanActive === name}>
                  <button class="org-plan-pick" type="button" onclick={() => orgApplyPlan(name)}>{name}</button>
                  <button
                    class="org-plan-x"
                    type="button"
                    aria-label={t('stash.org.plan.del')}
                    onclick={() => (orgPlanDel = name)}>✕</button
                  >
                </span>
              {/if}
            {/each}
          </div>
        {:else}
          <div class="org-next">{t('stash.org.plan.none')}</div>
        {/if}
      </div>
    </div>
    <div class="org-foot">
      {#if orgDry}
        <div class="org-report">
          {t('stash.org.report', {
            n: orgDry.moved,
            a: orgDry.rowsBefore,
            b: orgDry.rowsAfter,
            c: orgDry.largestFreeBefore,
            d: orgDry.largestFreeAfter
          })}
        </div>
        {#if orgDry.collected || orgDry.created || orgDry.merged}
          <div class="org-report">
            {t('stash.org.report.more', { a: orgDry.collected, b: orgDry.created, c: orgDry.merged })}
          </div>
        {/if}
        {#if orgDry.secureMoved}
          <div class="org-report">{t('stash.org.report.secure', { n: orgDry.secureMoved })}</div>
        {/if}
        {#if orgDry.rigFilled}
          <div class="org-report">{t('stash.org.report.rig', { n: orgDry.rigFilled })}</div>
        {/if}
        {#if orgDry.pocketFilled}
          <div class="org-report">{t('stash.org.report.pocket', { n: orgDry.pocketFilled })}</div>
        {/if}
        {#if orgDry.evicted}
          <div class="org-report">{t('stash.org.report.evicted', { n: orgDry.evicted })}</div>
        {/if}
        {#if orgDry.rowsFreed}
          <div class="org-report">{t('stash.org.report.shrink', { n: orgDry.rowsFreed })}</div>
        {/if}
        {#if orgDry.overflow}
          <div class="org-warn">{t('stash.org.overflow', { n: orgDry.overflow })}</div>
        {/if}
        {#each orgDry.warnings as w (w)}
          <div class="org-warn">{w}</div>
        {/each}
      {/if}
      {#if lastBackup}
        <div class="org-undo">
          <div class="org-report">{t('stash.org.undo')}</div>
          <button class="chip undo-btn" type="button" disabled={orgBusy} onclick={orgUndo}>
            {t('stash.org.undoDo')}
          </button>
        </div>
      {/if}
      {#if orgAsk}
        <div class="org-confirm">
          <span>{t('stash.org.confirm')}</span>
          <div class="org-cbtns">
            <button class="btn org-go" type="button" disabled={orgBusy} onclick={orgApply}>{t('stash.org.confirmYes')}</button>
            <button class="btn ghost" type="button" onclick={() => { playSound('ui'); orgAsk = false }}>{t('stash.org.cancel')}</button>
          </div>
        </div>
      {:else}
        <div class="org-btns">
          <button class="btn ghost" type="button" disabled={orgBusy} onclick={orgPreview}>{t('stash.org.preview')}</button>
          <button
            class="btn org-go"
            type="button"
            disabled={orgBusy || !orgDry || !(orgDry.moved || orgDry.collected || orgDry.created || orgDry.merged)}
            onclick={() => { playSound('ui'); orgAsk = true }}
          >
            {t('stash.org.apply')}
          </button>
        </div>
      {/if}
    </div>
  </aside>
{/if}

<svelte:window
  onkeydown={(e) => {
    // 两层浮层都按 Esc 收：先收右键菜单/正在拖的物品，再收容器卡片（与 PhxDialog 的规矩一致）
    if (e.key === 'Escape') {
      if (ctxMenu) {
        e.preventDefault()
        closeItemMenu()
        return
      }
      if (boxDrag) {
        e.preventDefault()
        cancelBoxDrag()
        return
      }
      if (boxFloatPointerId >= 0) {
        e.preventDefault()
        cancelBoxFloat()
        return
      }
      if (dragId) {
        e.preventDefault()
        cancelDrag()
        return
      }
      if (pocketDragId) {
        e.preventDefault()
        cancelPocketDrag()
        return
      }
      if (slotDragId) {
        e.preventDefault()
        cancelSlotDrag()
        return
      }
      if (boxView) {
        e.preventDefault()
        closeBox()
      }
      return
    }
    if ((!boxDrag && !dragId && !pocketDragId && !slotDragId) || e.ctrlKey || e.metaKey || e.altKey || e.repeat) return
    if (e.key.toLowerCase() === 'r') {
      e.preventDefault()
      if (boxDrag) toggleBoxRotate()
      else if (dragId) toggleStashRotate()
      else if (pocketDragId && !saving) {
        pocketDragRot = !pocketDragRot
        playSound('toggle')
      } else if (slotDragId && !saving) {
        slotDragRot = !slotDragRot
        playSound('toggle')
      }
    }
  }}
/>

{#if ctxMenu}
  <!-- 自绘右键菜单：遮罩吃掉外部点击，Esc 由上面的 svelte:window 处理 -->
  <button
    class="ctxm-mask"
    type="button"
    aria-label={t('stash.box.close')}
    onclick={closeItemMenu}
    oncontextmenu={(e) => {
      e.preventDefault()
      closeItemMenu()
    }}
  ></button>
  <div class="ctxm" role="menu" tabindex="-1" style="left:{ctxMenu.x}px;top:{ctxMenu.y}px">
    {#if ctxMenu.container}
      <button class="ctxm-row" role="menuitem" type="button" onclick={ctxOpenBox}>{t('stash.box.open')}</button>
    {/if}
    {#if ctxMenu.weapon}
      <button class="ctxm-row" role="menuitem" type="button" onclick={ctxInspect}>{t('stash.aria.inspect')}</button>
    {/if}
    <button class="ctxm-row danger" role="menuitem" type="button" onclick={ctxRemove}>{t('stash.aria.del')}</button>
  </div>
{/if}

<PhxDialog
  bind:open={dlgOpen}
  heading={dlgKind === 'one'
    ? t('stash.dlg.rm.title')
    : dlgKind === 'stash'
      ? t('stash.dlg.stash.title')
      : t('stash.dlg.equip.title')}
  text={dlgKind === 'one'
    ? t('stash.dlg.rm.text', { name: [...items, ...pockets, ...specialSlots.flatMap((s) => (s.item ? [s.item] : []))].find((i) => i.id === dlgId)?.name ?? '' })
    : dlgKind === 'stash'
      ? t('stash.dlg.stash.text', { n: items.length })
      : t('stash.dlg.equip.text')}
  danger
  confirmText={t('stash.dlg.ok')}
  onconfirm={confirmDlg}
/>

<style>
  /* ---- 公共（与 quests / skills / hideout 页同源） ---- */
  .page {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .main-head {
    padding: 24px 24px 0;
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
  }
  .large-title {
    font-size: 34px;
    font-weight: 700;
    letter-spacing: -0.4px;
    line-height: 1.15;
  }
  .head-meta {
    margin-top: 6px;
    font-size: 13px;
    color: var(--phx-text-2);
  }
  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-bottom: 2px;
  }
  .btn {
    height: 32px;
    padding: 0 15px;
    border: none;
    border-radius: var(--phx-r-btn);
    font-size: 13px;
    font-weight: 600;
    font-family: inherit;
    cursor: pointer;
  }
  .btn.ghost {
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
  }
  .btn.ghost:not(:disabled):hover {
    background: var(--phx-fill-quaternary);
  }
  .btn.danger-ghost {
    background: transparent;
    color: var(--phx-red);
    box-shadow: inset 0 0 0 0.5px var(--phx-red-dim);
  }
  .btn.danger-ghost:not(:disabled):hover {
    background: var(--phx-red-dim);
  }
  .btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 24px 104px;
  }
  .empty {
    padding: 44px 0;
    text-align: center;
    color: var(--phx-text-3);
    font-size: 13px;
  }

  /* ---- 页级内容包装：骨架层与真实内容共用定位上下文 ---- */
  .body {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /* ---- 加载骨架屏缓冲（镜像真实布局，复用原 class 几何，仅覆写控件形状） ---- */
  .boot .seg-sk {
    width: 64px;
    height: 30px;
    border-radius: 8px;
  }

  .boot .sfld-sk {
    width: 180px;
    height: 28px;
    border-radius: 8px;
  }





  .boot .abtn-sk {
    width: 26px;
    height: 26px;
    border-radius: 7px;
  }


  /* ---- 工具行：子页分段 + 过滤框 + 含描述勾选 ---- */
  .toolbar {
    margin: 12px 24px 0;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .fspacer {
    flex: 1;
  }
  .sfield {
    height: 28px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 10px;
    border-radius: 8px;
    background: var(--phx-fill-tertiary);
  }
  .sico {
    display: flex;
    color: var(--phx-text-3);
    pointer-events: none;
  }
  .sico :global(svg) {
    width: 12px;
    height: 12px;
  }
  .sfield input {
    border: none;
    outline: none;
    background: transparent;
    font-family: inherit;
    font-size: 12px;
    color: var(--phx-text);
    width: 108px;
  }
  .sfield input::placeholder {
    color: var(--phx-text-3);
  }
  .ckdesc {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--phx-text-3);
    background: transparent;
    border: none;
    cursor: pointer;
    font-family: inherit;
    padding: 0;
  }
  .ck {
    width: 16px;
    height: 16px;
    border-radius: 5px;
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
    background: var(--phx-fill-tertiary);
    position: relative;
    flex: none;
  }
  .ck.on {
    background: var(--phx-accent);
    box-shadow: none;
  }
  .ck.on::after {
    content: '';
    position: absolute;
    left: 4.5px;
    top: 1.5px;
    width: 5px;
    height: 9px;
    border: solid var(--phx-on-accent);
    border-width: 0 1.5px 1.5px 0;
    transform: rotate(45deg);
  }

  /* ---- 货币条 + 附加行数 ---- */
  .mrow {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
  }
  .msym {
    width: 18px;
    font-size: 12px;
    font-weight: 700;
    color: var(--phx-text-2);
    flex: 0 0 auto;
  }
  .mval {
    margin-left: auto;
    font-family: var(--phx-font-mono);
    font-size: 12px;
    color: var(--phx-text);
  }
  .mcur {
    display: flex;
    gap: 6px;
    margin: 10px 0 4px;
  }
  .mcur-b {
    flex: 1;
    height: 24px;
    border: 1px solid var(--phx-sep);
    border-radius: 999px;
    background: transparent;
    color: var(--phx-text-3);
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
  }
  .mcur-b.on {
    border-color: var(--phx-accent);
    background: var(--phx-accent-soft);
    color: var(--phx-text);
  }
  .mcur-b:not(:disabled):not(.on):hover {
    color: var(--phx-text-2);
    border-color: var(--phx-sep-strong);
  }
  .mcur-b:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .macts {
    display: flex;
    gap: 6px;
    margin-top: 8px;
  }
  .mcust {
    display: flex;
    gap: 6px;
    margin-top: 6px;
  }
  .minput {
    flex: 1;
    min-width: 0;
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--phx-sep-strong);
    border-radius: 7px;
    background: var(--phx-surface);
    color: var(--phx-text);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .minput::placeholder {
    color: var(--phx-text-3);
  }
  .minput:focus-visible {
    outline: none;
    border-color: var(--phx-accent);
  }
  .minput:disabled {
    opacity: 0.45;
  }
  .cust-add {
    flex: none;
    padding: 0 10px;
    white-space: nowrap;
  }
  .chip {
    flex: 1;
    height: 26px;
    border: 1px solid var(--phx-sep-strong);
    border-radius: 7px;
    background: var(--phx-surface-2);
    color: var(--phx-text-2);
    font-size: 11.5px;
    cursor: pointer;
  }
  .chip:not(:disabled):hover {
    background: var(--phx-surface-3);
    color: var(--phx-text);
  }
  .chip:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .madd {
    width: 20px;
    height: 20px;
    border: none;
    border-radius: 50%;
    cursor: pointer;
    background: var(--phx-accent-dim);
    color: var(--phx-accent);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    transition:
      filter 0.12s,
      transform var(--phx-dur-fast) var(--phx-ease-out);
  }
  .madd:not(:disabled):hover {
    filter: brightness(1.25);
  }
  .madd:disabled {
    cursor: default;
  }
  .madd :global(svg) {
    width: 10px;
    height: 10px;
  }
  .step {
    display: flex;
    align-items: center;
    background: var(--phx-surface-2);
    border-radius: 8px;
  }
  .step button {
    width: 26px;
    height: 26px;
    border: none;
    background: transparent;
    color: var(--phx-text-2);
    cursor: pointer;
    font-size: 13px;
    font-family: inherit;
    border-radius: 8px;
    padding: 0;
    transition:
      background 0.12s,
      transform var(--phx-dur-fast) var(--phx-ease-out);
  }
  .step button:hover {
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
  }
  .step .num {
    min-width: 30px;
    text-align: center;
    font-family: var(--phx-font-mono);
    font-size: 12px;
    color: var(--phx-text);
  }

  /* ---- 分组 / 警示横幅（orange 状态 token） ---- */
  .qgroup {
    margin-top: 16px;
  }
  .ghead {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 2px 8px;
  }
  .gtitle {
    font-size: 12px;
    font-weight: 600;
    color: var(--phx-text-2);
    letter-spacing: 0.3px;
  }
  .gcount {
    font-family: var(--phx-font-mono);
    font-size: 11px;
    color: var(--phx-text-3);
    background: var(--phx-fill-tertiary);
    border-radius: 999px;
    padding: 1px 8px;
  }
  .qcard {
    background: var(--phx-surface);
    border-radius: var(--phx-r-card);
    overflow: hidden;
  }
  .warn {
    margin: 16px 0 0;
    padding: 10px 14px;
    border-radius: 10px;
    background: var(--phx-orange-dim);
    border: 0.5px solid var(--phx-sep-strong);
    color: var(--phx-orange);
    font-size: 12px;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .warn-ico {
    display: flex;
    flex: none;
  }
  .warn-ico :global(svg) {
    width: 14px;
    height: 14px;
  }
  .tfoot {
    padding: 12px 14px;
    text-align: center;
    font-size: 11px;
    color: var(--phx-text-3);
  }

  /* ---- 仓库表行 ---- */
  .mrow {
    display: grid;
    grid-template-columns: 30px minmax(0, 1.35fr) 18px minmax(0, 1fr) auto;
    align-items: center;
    gap: 10px;
    padding: 8px 14px;
  }
  .mrow + .mrow {
    border-top: 0.5px solid var(--phx-sep);
  }
  .icon-b.empty-ico {
    background: var(--phx-fill-tertiary);
    color: var(--phx-text-3);
  }
  .iname {
    font-size: 12.5px;
    color: var(--phx-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .iname.dim {
    color: var(--phx-text-3);
  }
  .iid {
    font-family: var(--phx-font-mono);
    font-size: 11px;
    color: var(--phx-text-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .iid.dim {
    color: var(--phx-text-3);
    opacity: 0.5;
  }
  .mmod {
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--phx-red);
    visibility: hidden;
  }
  .mmod.show {
    visibility: visible;
  }
  .mmod :global(svg) {
    width: 14px;
    height: 14px;
  }
  .acts {
    display: flex;
    align-items: center;
    gap: 6px;
    justify-content: flex-end;
  }
  .abtn {
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 7px;
    cursor: pointer;
    background: transparent;
    color: var(--phx-text-3);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    transition:
      background 0.12s,
      color 0.12s,
      transform var(--phx-dur-fast) var(--phx-ease-out);
  }
  .abtn :global(svg) {
    width: 13px;
    height: 13px;
  }
  .abtn.del:hover {
    background: var(--phx-red-dim);
    color: var(--phx-red);
  }

  /* ---- 添加物品：分类树 + 列表 ---- */
  .addwrap {
    margin-top: 16px;
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }
  .tree {
    width: 236px;
    flex: none;
    background: var(--phx-surface);
    border-radius: var(--phx-r-card);
    padding: 8px;
  }
  .titem {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 7px 10px;
    border-radius: 8px;
    border: none;
    background: transparent;
    font-size: 12.5px;
    color: var(--phx-text-2);
    cursor: pointer;
    font-family: inherit;
    text-align: left;
    transition:
      background 0.12s,
      color 0.12s,
      transform var(--phx-dur-fast) var(--phx-ease-out);
  }
  .titem:hover {
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
  }
  .titem.on {
    background: var(--phx-accent-dim);
    color: var(--phx-accent);
    font-weight: 600;
  }
  .tico {
    width: 18px;
    height: 18px;
    border-radius: 5px;
    background: var(--phx-fill-quaternary);
    flex: none;
  }
  .titem.on .tico {
    background: var(--phx-accent-dim);
  }
  .titem.sub {
    padding-left: 28px;
    font-size: 12px;
  }
  .alist {
    flex: 1;
    min-width: 0;
  }
  .arow {
    display: grid;
    grid-template-columns: 30px minmax(0, 1fr) minmax(0, 1fr) auto;
    align-items: center;
    gap: 10px;
    padding: 8px 14px;
  }
  .arow + .arow {
    border-top: 0.5px solid var(--phx-sep);
  }
  .addbtn {
    height: 26px;
    padding: 0 12px;
    border: none;
    border-radius: 7px;
    cursor: pointer;
    background: var(--phx-accent);
    color: var(--phx-on-accent);
    font-size: 12px;
    font-family: inherit;
    font-weight: 600;
    transition:
      filter 0.12s,
      transform var(--phx-dur-fast) var(--phx-ease-out);
  }
  .addbtn:not(:disabled):hover {
    filter: brightness(1.1);
  }
  .addbtn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  /* ---- 装备槽 ---- */
  .srow {
    display: grid;
    grid-template-columns: 92px 30px minmax(0, 1.1fr) 18px minmax(0, 1fr) auto;
    align-items: center;
    gap: 10px;
    padding: 9px 14px;
  }
  .srow + .srow,
  .pitem + .pitem {
    border-top: 0.5px solid var(--phx-sep);
  }
  .slotname {
    font-size: 12px;
    font-weight: 600;
    color: var(--phx-text-2);
  }
  .pwrap {
    grid-column: 1 / -1;
    padding: 0 0 6px;
    border-top: 0.5px solid var(--phx-sep);
  }
  /* 仓库侧栏常驻口袋/特殊槽：沿用装备页行卡片，只收掉外层卡片已提供的留白。 */
  .stash-access .tray-pockets {
    border-top: 0;
    padding-bottom: 0;
  }
  .stash-access .tray-special {
    margin-top: 4px;
    padding-bottom: 0;
  }
  .stash-access .spcards {
    padding: 6px 10px 8px 13px;
  }
  .stash-access .spitem {
    flex-basis: 100%;
  }
  .stash-access .spid {
    display: none;
  }
  .phead {
    font-size: 12px;
    font-weight: 600;
    color: var(--phx-text-2);
    padding: 9px 14px 2px;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .pcount {
    color: var(--phx-text-3);
    font-weight: 400;
  }
  .pitem {
    display: grid;
    grid-template-columns: 18px 26px minmax(0, 1fr) auto auto auto;
    align-items: center;
    gap: 10px;
    padding: 7px 14px 7px 26px;
  }
  .pitem.vacant {
    opacity: 0.75;
  }
  .pno {
    font-size: 11px;
    color: var(--phx-text-3);
    text-align: right;
  }
  .pmove {
    display: flex;
    gap: 2px;
  }
  .pcell {
    width: 18px;
    height: 18px;
    border-radius: 4px;
    border: 0.5px solid var(--phx-sep);
    background: transparent;
    color: var(--phx-text-3);
    font-size: 10px;
    line-height: 1;
    cursor: pointer;
  }
  .pcell.on {
    border-color: var(--phx-accent);
    color: var(--phx-accent);
    background: color-mix(in srgb, var(--phx-accent) 12%, transparent);
  }
  .pcell:hover {
    border-color: var(--phx-accent);
  }
  .pempty {
    font-size: 12px;
    color: var(--phx-text-3);
    padding: 0;
    grid-column: 2 / -1;
  }
  /* 特殊槽：独立卡片行，只在装备页展示，不套用口袋的六列行布局。 */
  .spcards {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 8px 14px 10px;
  }
  .spitem {
    flex: 1 1 220px;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 7px 10px;
    border-radius: 8px;
    border: 0.5px solid var(--phx-sep);
    background: var(--phx-surface-2);
    color: var(--phx-text);
    font-family: inherit;
    text-align: left;
    cursor: pointer;
    transition: border-color 0.12s, background 0.12s;
  }
  .spitem:not(.vacant):hover,
  .spitem:focus-visible {
    border-color: var(--phx-accent-dim);
  }
  .spitem.on {
    border-color: var(--phx-accent);
    background: var(--phx-fill-quaternary);
  }
  .spitem.vacant {
    background: transparent;
    opacity: 0.72;
  }
  /* 口袋与特殊槽拖动：抓手只在有物品的行上，行内小按钮仍保留自己的指针光标。 */
  .pitem:not(.vacant),
  .spitem:not(.vacant) {
    cursor: grab;
    touch-action: none;
    user-select: none;
  }
  .pitem.dragging,
  .spitem.dragging {
    opacity: 0.4;
    cursor: grabbing;
  }
  .pitem.dropok,
  .spitem.dropok {
    opacity: 1;
    border-color: var(--phx-accent);
    background: var(--phx-accent-dim);
    box-shadow: inset 0 0 0 1px var(--phx-accent);
  }
  .spinfo {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1;
  }
  .spname {
    font-size: 12px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .spname.dim,
  .spid {
    color: var(--phx-text-3);
  }
  .spid {
    font-size: 10.5px;
    font-family: var(--phx-font-mono);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .spempty-ico {
    width: 26px;
    height: 26px;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--phx-text-3);
    flex: none;
  }
  .spdetail {
    margin: 0 14px 8px;
  }
  /* 选中条复用 .gsel 的排版，但实心底色用本主题已定义的 token，不沿用未定义的 surface-3。 */
  .gsel.spdetail {
    background: var(--phx-surface-2);
    padding: 7px 10px;
  }
  .spdest {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    padding: 0 14px 8px;
  }
  .splabel {
    font-size: 11.5px;
    color: var(--phx-text-2);
    margin-right: 2px;
  }
  .spmove {
    padding: 4px 10px;
    border-radius: 6px;
    border: 0.5px solid var(--phx-sep);
    background: var(--phx-surface);
    color: var(--phx-text);
    font-family: inherit;
    font-size: 11.5px;
    cursor: pointer;
  }
  .spmove:not(:disabled):hover,
  .spmove:focus-visible {
    border-color: var(--phx-accent);
    color: var(--phx-accent);
  }
  .spmove:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .sphint {
    padding: 0 14px 9px;
    font-size: 11.5px;
    color: var(--phx-text-3);
    line-height: 1.45;
  }
  /* 添加物品目标选择（仓库 / 口袋） */
  .atarget {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 2px 8px;
  }
  .atlabel {
    font-size: 12px;
    color: var(--phx-text-3);
  }
  .atchip {
    height: 24px;
    padding: 0 10px;
    border-radius: 999px;
    border: 0.5px solid var(--phx-sep);
    background: transparent;
    color: var(--phx-text-2);
    font-size: 12px;
    cursor: pointer;
  }
  .atchip.on {
    border-color: var(--phx-accent);
    color: var(--phx-accent);
    background: color-mix(in srgb, var(--phx-accent) 12%, transparent);
  }
  .atnote {
    font-size: 12px;
    color: var(--phx-text-3);
    margin-left: 2px;
  }
  /* 数量步进器：自绘 − / 数字 / +（不用原生 number 控件） */
  .stepbox {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 24px;
    padding: 0 3px;
    border-radius: 999px;
    border: 0.5px solid var(--phx-sep);
    background: var(--phx-fill-quaternary);
    margin-left: 4px;
  }
  .stepbtn {
    width: 18px;
    height: 18px;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--phx-text-2);
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
    font-family: inherit;
    display: flex;
    align-items: center;
    justify-content: center;
    transition: background 0.12s, color 0.12s;
  }
  .stepbtn:not(:disabled):hover {
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
  }
  .stepbtn:disabled {
    opacity: 0.35;
    cursor: default;
  }
  .stepin {
    width: 44px;
    height: 18px;
    border: none;
    background: transparent;
    color: var(--phx-text);
    font-size: 12px;
    text-align: center;
    font-family: inherit;
    outline: none;
    font-variant-numeric: tabular-nums;
  }

  /* ———————— 格子视图（稿图 09 屏） ———————— */
  .stashbody {
    display: grid;
    /* 主列吃掉剩余宽度、右栏固定 268：格子卡片铺满整行，格子本身按容器宽度
       自适应（recalcCell）并居中 —— 原来是 auto + justify-content:start，
       窗口一宽右侧就空出一大块（用户截图里绿框那块） */
    grid-template-columns: minmax(0, 1fr) 268px;
    gap: 14px;
    align-items: stretch;
    min-height: 0;
  }
  .stashbody .grow { min-width: 0; }
  .vsw {
    display: flex;
    gap: 2px;
    padding: 2px;
    border-radius: 7px;
    background: var(--phx-surface-3);
  }
  .vsw button {
    padding: 3px 10px;
    font-size: 11.5px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--phx-text-2);
    cursor: pointer;
  }
  .vsw button.on {
    background: var(--phx-surface);
    color: var(--phx-text);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.12);
  }
  .gskel {
    display: grid;
    grid-template-columns: repeat(10, minmax(0, 1fr));
    gap: 4px;
    padding: 12px;
  }
  .gskel-cell {
    aspect-ratio: 1;
    border-radius: 5px;
    height: auto;
  }
  .gridwrap {
    padding: 12px 14px 10px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface);
    border: 0.5px solid var(--phx-sep);
    /* 40~68 行会远超一屏：格子区自己滚，高度吃到页头与 dock 安全区之间，
       不再留出下方那片空白（原先是 -400，窗口一高就短一截） */
    max-height: calc(100vh - 332px);
    min-height: min(520px, calc(100vh - 332px));
    overflow-y: auto;
  }
  /* 格子舞台：底格撑出真实尺寸；物品层是绝对铺满的独立显式网格。
     两层只共享测得的舞台宽度/轨道间距，越界旧物品不会再生成隐式轨道挤偏底格。 */
  .gstage {
    display: grid;
    gap: 4px;
    max-width: 100%;
    position: relative;
  }
  .gitems {
    position: absolute;
    inset: 0;
    display: grid;
    gap: 4px;
    z-index: 1;
    pointer-events: none;
  }
  .gdrop,
  .box-drop {
    box-sizing: border-box;
    z-index: 0;
    pointer-events: none;
    border: 1px solid var(--phx-accent);
    border-radius: 5px;
    background: color-mix(in srgb, var(--phx-accent) 14%, transparent);
  }
  .gdrop.bad,
  .box-drop.bad {
    border-color: var(--phx-danger);
    background: color-mix(in srgb, var(--phx-danger) 14%, transparent);
  }
  .gcell {
    aspect-ratio: 1;
    border-radius: 5px;
    background: var(--phx-surface-3);
    border: 1px solid var(--phx-sep);
  }
  /* 预览：保护行（斜纹 = 这几行不会被碰）。只叠纹理不动底色，暗背景上不刺眼 */
  .gcell.org-keep {
    background-image: repeating-linear-gradient(
      135deg,
      rgba(255, 255, 255, 0.05) 0 6px,
      transparent 6px 12px
    );
  }
  /* 物品块：稿图的做法 —— 居中显示，单格给缩写、多格给全名 */
  .gitem {
    position: relative;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    padding: 3px;
    border: 1px solid var(--phx-sep-strong);
    border-radius: 5px;
    background: var(--phx-surface);
    color: var(--phx-text-2);
    text-align: center;
    cursor: pointer;
    overflow: hidden;
    transition: background 0.15s ease, border-color 0.15s ease;
  }
  .gitem:hover { background: var(--phx-surface-3); }
  /* 格子里物品图直接浮在格子底上，别再套一层灰方块（稿图里也是纯图标） */
  .gitem :global(.ico) {
    background: transparent;
  }
  .gitem.on {
    /* 选中态做成「标签页」：实心底 + 外圈描边 + 顶边指示条；
       不用 accent-soft（半透明会把格子中间透出来，看着像「变透明了」），
       也不动 font-weight（字重一变名字会重排，鼠标移进去就跳一下）。 */
    background: var(--phx-surface-3);
    border-color: var(--phx-accent);
    box-shadow: inset 0 0 0 1px var(--phx-accent);
    color: var(--phx-text);
  }
  .gitem.on::after {
    content: '';
    position: absolute;
    inset: 0 0 auto 0;
    height: 3px;
    background: var(--phx-accent);
    border-radius: 5px 5px 0 0;
    pointer-events: none;
  }
  /* 单格只给两三个字（稿图那样 AK / 甲 / 弹），多格才铺全名 */
  /* 预览叠色：蓝框 = 这件的坐标会变；绿框 + 「箱」角标 = 这件的坐标会变 */
  .gitem.org-move {
    box-shadow: inset 0 0 0 1.5px var(--phx-accent);
    border-color: var(--phx-accent);
  }
  .gitem.org-take {
    box-shadow: inset 0 0 0 1.5px var(--phx-green);
    border-color: var(--phx-green);
    background: color-mix(in srgb, var(--phx-green) 12%, var(--phx-surface-3));
  }
  .org-tag {
    position: absolute;
    top: 2px;
    right: 2px;
    padding: 1px 3px;
    border-radius: 3px;
    background: var(--phx-green);
    color: var(--phx-win-bg);
    font-size: 9px;
    line-height: 1.2;
    font-weight: 600;
    pointer-events: none;
  }
  .org-undo {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px dashed var(--phx-sep-strong);
  }
  .undo-btn {
    flex: none;
    height: 24px;
  }
  .gitem {
    cursor: grab;
    transition: none;
    pointer-events: auto;
    z-index: 1;
    touch-action: none;
    user-select: none;
  }
  .gitem.dragging {
    opacity: 0.22;
    border-style: dashed;
  }
  /* 落位成功：边框闪一下，让「放下了」看得见 */
  .gitem.pulse {
    animation: gpulse 0.7s ease-out;
  }
  @keyframes gpulse {
    0% {
      box-shadow: 0 0 0 0 var(--phx-accent);
      border-color: var(--phx-accent);
    }
    100% {
      box-shadow: 0 0 0 14px transparent;
      border-color: var(--phx-sep-strong);
    }
  }
  /* 跟随光标的幽灵块：半透明 + 轻微倾斜，抓起来的即时反馈 */
  .gdrag {
    position: fixed;
    left: 0;
    top: 0;
    box-sizing: border-box;
    z-index: 40;
    pointer-events: none;
    display: flex;
    align-items: flex-start;
    padding: 6px;
    border-radius: 7px;
    background: var(--phx-surface);
    border: 1px solid var(--phx-accent);
    box-shadow: 0 8px 22px rgba(0, 0, 0, 0.18);
    opacity: 0.92;
    will-change: transform;
  }
  .box-ghost { z-index: calc(var(--phx-z-overlay) + 2); }
  /* 容器悬浮时只放行拖拽源，其他底层按钮/输入不接收指针，避免在旧容器视图上并发改档。 */
  .page.box-open .main-head,
  .page.box-open .toolbar,
  .page.box-open .gselslot,
  .page.box-open .side > .card:not(.stash-access),
  .page.box-open .stash-access .pmove,
  .page.box-open .stash-access .abtn {
    pointer-events: none;
  }
  .slot-ghost {
    max-width: 180px;
    padding: 6px 10px;
  }
  .gdrag-name {
    font-size: 12px;
    line-height: 1.25;
    color: var(--phx-text);
    overflow: hidden;
    display: -webkit-box;
    line-clamp: 2;
    -webkit-line-clamp: 2;
  }
  .gname {
    font-size: 9.5px;
    line-height: 1.15;
    color: inherit;
    display: -webkit-box;
    line-clamp: 2;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-all;
    max-width: 100%;
  }
  .gname.wide {
    font-size: 10.5px;
    font-weight: 600;
    word-break: break-word;
  }
  .gnum {
    font-size: 10px;
    color: var(--phx-text-2);
    font-variant-numeric: tabular-nums;
  }
  .gmod {
    position: absolute;
    top: 3px;
    right: 3px;
    width: 10px;
    height: 10px;
    color: var(--phx-warn);
  }
  /* 选中条占位槽：高度＝选中条本身（29px）+ 下边距 8px，出现/消失都不改布局 */
  .gselslot {
    min-height: 37px;
  }
  .gsel {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
    padding: 6px 9px;
    border-radius: 8px;
    /* 实心底，不用半透明的 accent-soft，避免透出下面的格子 */
    background: var(--phx-surface-3);
    border: 1px solid var(--phx-accent-dim);
    font-size: 12px;
  }
  /* 没选中时占位槽里放一句操作提示，既有用又不会留下空白带 */
  .gsel.idle {
    background: transparent;
    border-color: transparent;
    color: var(--phx-text-3);
    font-size: 11.5px;
  }
  .gsname { font-weight: 600; color: var(--phx-text); }
  .gsid { color: var(--phx-text-3); font-size: 10.5px; font-family: var(--phx-mono, ui-monospace); }
  .gsbtn {
    padding: 3px 9px;
    font-size: 11.5px;
    border: 0;
    border-radius: 6px;
    background: var(--phx-surface);
    color: var(--phx-text);
    cursor: pointer;
  }
  .gsbtn.del { color: var(--phx-danger); }
  /* 余量与上限：生成草稿和已有实例共用这一套控件；只读上限直接标明模板固定。 */
  .limbox {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px 8px;
    min-width: 0;
    font-size: 11px;
    color: var(--phx-text-2);
  }
  .gsel > .limbox {
    flex: 1 1 390px;
  }
  .arow > .limbox,
  .qrow > .limbox {
    grid-column: 1 / -1;
    padding: 6px 8px;
    border-radius: 7px;
    background: var(--phx-fill-tertiary);
  }
  .limtitle {
    color: var(--phx-text-3);
    white-space: nowrap;
  }
  .limfield {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
  }
  .limin {
    width: 68px;
    height: 24px;
    padding: 0 6px;
    box-sizing: border-box;
    border-radius: 6px;
    border: 1px solid var(--phx-accent-dim);
    outline: none;
    background: var(--phx-surface);
    color: var(--phx-text);
    font: inherit;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .limin:focus {
    border-color: var(--phx-accent);
  }
  .limfixed {
    color: var(--phx-text);
    font-variant-numeric: tabular-nums;
  }
  .limapply,
  .limopen {
    height: 24px;
    padding: 0 8px;
    border: 0;
    border-radius: 6px;
    background: var(--phx-surface);
    color: var(--phx-text);
    font: inherit;
    cursor: pointer;
  }
  .limapply {
    background: var(--phx-accent);
    color: var(--phx-on-accent);
    font-weight: 600;
  }
  .limapply:disabled,
  .limopen:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .limhint {
    color: var(--phx-text-3);
    white-space: nowrap;
  }
  .limerr {
    flex-basis: 100%;
    color: var(--phx-danger);
  }
  .limglyph {
    font-size: 10px;
    font-weight: 600;
  }
  .aacts,
  .qacts {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .ghint {
    margin-top: 8px;
    font-size: 11px;
    color: var(--phx-text-3);
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 11px;
    /* 与左栏「仓库格子」标题行（.ghead）等高下移，让第一张卡与格子卡片顶边对齐 */
    margin-top: 40px;
  }
  .card.mini {
    padding: 12px 13px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface);
    border: 0.5px solid var(--phx-sep);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .mini-h {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    font-size: 12px;
    font-weight: 600;
    color: var(--phx-text);
    margin-bottom: 2px;
  }
  .card.mini .between {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 12px;
  }
  .card.mini .muted { color: var(--phx-text-2); }
  .card.mini .num { font-variant-numeric: tabular-nums; }
  .qname {
    font-size: 11.5px;
    color: var(--phx-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .qiid {
    font-size: 10px;
    color: var(--phx-text-3);
    font-family: var(--phx-mono, ui-monospace);
  }
  .qrow {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 7px;
    padding: 5px 0;
    border-top: 0.5px solid var(--phx-sep);
  }
  .qadd {
    padding: 2px 8px;
    font-size: 11px;
    border: 0;
    border-radius: 5px;
    background: var(--phx-accent);
    color: var(--phx-on-accent);
    cursor: pointer;
  }
  .qadd:disabled { opacity: 0.5; cursor: default; }
  .qnone {
    font-size: 11.5px;
    color: var(--phx-text-3);
    padding: 6px 0;
  }

  /* ———————— 一键整理抽屉（稿图 10 屏） ———————— */
  /* 入口用紫色：批量操作与「添加物品 / 切换列表 / 清空仓库」的单件动作分档 */
  .btn.org {
    color: var(--phx-orange);
    border-color: color-mix(in srgb, var(--phx-orange) 40%, transparent);
    background: var(--phx-orange-dim);
  }
  .btn.org:not(:disabled):hover { background: color-mix(in srgb, var(--phx-orange) 24%, transparent); }
  .btn.org-go {
    background: var(--phx-accent);
    border-color: transparent;
    color: var(--skin-accent-ink);
    -webkit-text-fill-color: var(--skin-accent-ink);
    font-weight: 600;
  }
  .btn.org-go:disabled { opacity: 0.45; }

  .org-scrim {
    position: fixed;
    inset: 0;
    border: 0;
    padding: 0;
    background: rgba(0, 0, 0, 0.42);
    cursor: default;
    z-index: var(--phx-z-overlay);
  }
  .org-drawer {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    width: 372px;
    display: flex;
    flex-direction: column;
    background: var(--phx-surface-2);
    border-left: 0.5px solid var(--phx-sep-strong);
    box-shadow: -18px 0 48px rgba(0, 0, 0, 0.55);
    z-index: calc(var(--phx-z-overlay) + 1);
  }
  .org-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px;
    border-bottom: 0.5px solid var(--phx-sep);
    font-size: 14px;
  }
  .org-x {
    width: 24px;
    height: 24px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--phx-text-3);
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
    font-family: inherit;
  }
  .org-x:hover { background: var(--phx-fill-tertiary); color: var(--phx-text); }
  .org-body { flex: 1; overflow: auto; padding: 4px 16px 16px; }
  .org-sec { padding: 12px 0; border-bottom: 0.5px solid var(--phx-sep); }
  .org-sec:first-child { padding-top: 2px; }
  .org-sec:last-child { border-bottom: 0; }
  .org-st { font-size: 12px; color: var(--phx-text-2); margin-bottom: 8px; }
  .org-pills { display: flex; flex-wrap: wrap; gap: 8px; }
  .org-pill {
    padding: 6px 12px;
    border-radius: 8px;
    border: 0.5px solid var(--phx-sep-strong);
    background: transparent;
    color: var(--phx-text-2);
    font-size: 11.5px;
    font-family: inherit;
    cursor: pointer;
    transition: background var(--phx-dur-fast) var(--phx-ease-out),
      border-color var(--phx-dur-fast) var(--phx-ease-out),
      color var(--phx-dur-fast) var(--phx-ease-out);
  }
  .org-pill.on {
    background: var(--phx-accent-dim);
    border-color: var(--phx-accent);
    color: var(--phx-accent);
  }
  .org-steppers { display: flex; flex-direction: column; gap: 8px; }
  .org-head-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 26px;
    margin-bottom: 8px;
  }
  .org-head-row .org-st { margin-bottom: 0; }
  /* 开关行：标签左、开关右，行高与间距都落在 8 的刻度上 */
  .swrow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 26px;
    padding: 4px 0;
  }
  .org-lbl { font-size: 12px; color: var(--phx-text-2); }
  .org-check {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
    font-size: 11.5px;
    color: var(--phx-text-2);
  }
  .org-plan-count { font-size: 11.5px; color: var(--phx-text-3); font-variant-numeric: tabular-nums; }
  .org-plan-row { display: flex; gap: 8px; align-items: center; }
  .org-plan-name {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
    color: var(--phx-text);
    background: var(--phx-surface);
    border: 1px solid var(--phx-sep);
    border-radius: var(--phx-r-chip, 8px);
  }
  .org-plan-name::placeholder { color: var(--phx-text-3); }
  .org-plan-name:focus-visible { outline: none; border-color: var(--phx-accent); }
  .org-plans { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 8px; }
  .org-plan-chip {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 0 2px 0 10px;
    height: 26px;
    border: 1px solid var(--phx-sep);
    border-radius: 999px;
    background: var(--phx-surface);
  }
  .org-plan-chip.on { border-color: var(--phx-accent); background: var(--phx-accent-soft); }
  .org-plan-pick {
    font-size: 11.5px;
    color: var(--phx-text-2);
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
  }
  .org-plan-chip.on .org-plan-pick { color: var(--phx-text); }
  .org-plan-x {
    font-size: 11px;
    line-height: 1;
    color: var(--phx-text-3);
    background: none;
    border: 0;
    padding: 0 6px;
    height: 24px;
    cursor: pointer;
  }
  .org-plan-x:hover { color: var(--phx-danger); }
  .org-plan-del {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 0 8px;
    height: 26px;
    border: 1px solid color-mix(in srgb, var(--phx-danger) 40%, transparent);
    border-radius: 999px;
    background: color-mix(in srgb, var(--phx-danger) 12%, transparent);
    font-size: 11.5px;
    color: var(--phx-text-2);
  }
  .org-plan-ask { max-width: 150px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .btn.sm { padding: 6px 12px; font-size: 11.5px; }
  .org-step {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .stepval {
    min-width: 16px;
    text-align: center;
    font-size: 12px;
    color: var(--phx-text);
    font-variant-numeric: tabular-nums;
  }
  .org-next {
    font-size: 11.5px;
    color: var(--phx-text-3);
    line-height: 1.7;
    padding: 8px 12px;
    border-radius: 8px;
    background: var(--phx-fill-tertiary);
  }
  .org-foot {
    padding: 16px;
    border-top: 0.5px solid var(--phx-sep);
    background: var(--phx-surface-2);
  }
  .org-report {
    font-size: 11.5px;
    color: var(--phx-text-2);
    line-height: 1.7;
    font-variant-numeric: tabular-nums;
    margin-bottom: 8px;
  }
  .org-warn { font-size: 11.5px; color: var(--phx-warn); line-height: 1.6; margin-bottom: 8px; }
  .org-btns { display: flex; gap: 8px; }
  .org-btns .btn { flex: 1; }
  .org-confirm { display: flex; flex-direction: column; gap: 10px; }
  .org-confirm span { font-size: 11.5px; color: var(--phx-text); line-height: 1.6; }
  .org-cbtns { display: flex; gap: 8px; }
  .org-cbtns .btn { flex: 1; }

  /* —— 容器内移动（点物品选中、点空格挪过去）—— */
  .box-mask {
    position: fixed;
    inset: 0;
    border: 0;
    padding: 0;
    background: rgba(0, 0, 0, 0.42);
    pointer-events: none;
    z-index: var(--phx-z-overlay);
  }
  .box-card {
    position: fixed;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    z-index: calc(var(--phx-z-overlay) + 1);
    width: min(560px, 92vw);
    max-height: 80vh;
    display: flex;
    flex-direction: column;
    background: var(--phx-surface-2);
    border: 0.5px solid var(--phx-sep-strong);
    border-radius: var(--phx-r-card);
    box-shadow: var(--phx-shadow-win);
    overflow: hidden;
  }
  .box-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 16px;
    border-bottom: 0.5px solid var(--phx-sep);
    cursor: grab;
    touch-action: none;
    user-select: none;
  }
  .box-card.floating .box-head { cursor: grabbing; }
  .box-card.floating { max-height: 80vh; }
  .box-name { flex: 1; min-width: 0; font-size: 14px; font-weight: 600; color: var(--phx-text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .box-dim { font-family: var(--phx-font-mono); font-size: 11px; color: var(--phx-text-3); }
  .box-tidy {
    flex: none;
    height: 24px;
    padding: 0 12px;
    border-radius: 999px;
    border: 0.5px solid var(--phx-sep-strong);
    background: var(--phx-surface);
    color: var(--phx-text-2);
    font-size: 11.5px;
    cursor: pointer;
  }
  .box-tidy:hover:not(:disabled) { color: var(--phx-text); border-color: var(--phx-accent); }
  .box-tidy:disabled { opacity: 0.45; cursor: default; }
  .box-note { font-size: 11.5px; color: var(--phx-green); }
  /* 物品层整体不吃指针事件，只有物品本身重新打开：这样指针能穿过空白落到空格层 */
  .box-item {
    position: relative;
    z-index: 1;
    margin: 2px;
    box-sizing: border-box;
    pointer-events: auto;
    cursor: grab;
    overflow: hidden;
    touch-action: none;
    user-select: none;
  }
  .box-item.dragging { opacity: 0.4; cursor: grabbing; }
  .box-drop { margin: 2px; border-radius: 6px; }
  .box-x {
    flex: none;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--phx-r-sm);
    color: var(--phx-text-3);
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
  }
  .box-x:hover { color: var(--phx-text); background: var(--phx-surface); }
  .box-note { padding: 8px 16px 0; font-size: 11px; color: var(--phx-warn); }
  /* 空格层与物品层叠在同一个舞台上，用同一套轨道尺寸，位置才对得上。
     格子边长由容器宽度算出（cqw），所以永远是正方形，且撑满卡片宽度。 */
  .box-stage {
    position: relative;
    /* 不写 width:100%：左右 16px 外边距 + 100% 会撑出卡片，网格居中后右边贴边、左边留白 */
    margin: 16px;
  }
  .box-cells {
    position: relative;
    z-index: 0;
    display: grid;
    gap: 4px;
    /* 列宽均分（内联 repeat(cols, minmax(0,1fr))），行高由格子的 aspect-ratio 撑开 */
  }
  .box-items {
    position: absolute;
    inset: 0;
    z-index: 1;
    display: grid;
    gap: 4px;
    pointer-events: none;
  }
  .box-cell {
    width: 100%;
    /* 边长等于列宽：格子恒为正方形，行高随宽度自动撑开 */
    aspect-ratio: 1;
    min-height: 0;
    border: 0.5px dashed var(--phx-sep);
    border-radius: 4px;
    background: var(--phx-surface);
    padding: 0;
    cursor: pointer;
  }
  .box-cell:hover { border-color: var(--phx-accent); background: var(--phx-accent-dim); }
  .box-item {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-width: 0;
    min-height: 0;
    padding: 4px;
    border: 0.5px solid var(--phx-sep-strong);
    border-radius: 6px;
    background: var(--phx-surface-3);
    color: var(--phx-text-2);
    cursor: grab;
    overflow: hidden;
  }
  .box-item.on { border-color: var(--phx-accent); box-shadow: inset 0 0 0 1px var(--phx-accent); }
  .box-iname { font-size: 10px; line-height: 1.2; text-align: center; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 100%; }
  .box-num { font-family: var(--phx-font-mono); font-size: 9px; color: var(--phx-text-3); }
  .box-foot {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 16px 16px;
    border-top: 0.5px solid var(--phx-sep);
  }
  .box-hint { flex: 1; font-size: 11px; color: var(--phx-text-3); }
  .box-err { font-size: 11px; color: var(--phx-danger); }
  /* 自绘右键菜单 */
  .ctxm-mask {
    position: fixed;
    inset: 0;
    z-index: calc(var(--phx-z-overlay) + 2);
    background: transparent;
    border: 0;
    padding: 0;
    cursor: default;
  }
  .ctxm {
    position: fixed;
    z-index: calc(var(--phx-z-overlay) + 3);
    min-width: 188px;
    padding: 4px;
    display: flex;
    flex-direction: column;
    background: var(--phx-surface-2);
    border: 0.5px solid var(--phx-sep-strong);
    border-radius: 8px;
    box-shadow: var(--phx-shadow-win);
  }
  .ctxm-row {
    text-align: left;
    padding: 8px 12px;
    border-radius: 6px;
    border: 0;
    background: transparent;
    color: var(--phx-text);
    font-size: 12px;
    cursor: pointer;
  }
  .ctxm-row:hover { background: var(--phx-surface-3); }
  .ctxm-row.danger { color: var(--phx-danger); }
</style>
