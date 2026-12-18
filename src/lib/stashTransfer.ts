/**
 * 跨父级/跨槽转移的纯模型（不发起请求、不读写存档）。
 *
 * 这里只把「从哪件物品、从哪个父级拖出，落在哪个目标的什么位置」整理成后端
 * `stash_transfer_item` 的请求。模板资格、保护物、过滤器、真实占地与互换裁决
 * 全部由 Rust 事务校验；前端不复制、不降级那套规则，也不拆成删除+添加。
 * 武器、modded 和普通口袋放不下的多格物品直接不给请求，避免无意义的写尝试。
 */

export type TransferZone = 'stash' | 'box' | 'pocket' | 'special'

export interface TransferItemLike {
  id: string
  w: number
  h: number
  x: number
  y: number
  rot: boolean
  isWeapon: boolean
  modded: boolean
}

export interface TransferSource {
  zone: TransferZone
  /** 源所在父级：仓库根 / 打开的容器 id / 口袋容器 id。 */
  parentId: string
  /** 网格来源为当前网格槽名（仓库顶层为空）；口袋/特殊槽为当前槽名。 */
  slotId?: string
  item: TransferItemLike
}

export type TransferTarget =
  | { zone: 'stash'; parentId: string; x: number; y: number; rot: boolean }
  | { zone: 'box'; parentId: string; slotId: string; x: number; y: number; rot: boolean }
  | { zone: 'pocket'; parentId: string; slotId: string }
  | { zone: 'special'; parentId: string; slotId: string }

export interface TransferDestination {
  slotId?: string
  x?: number
  y?: number
  rot?: boolean
}

export interface TransferRequest {
  itemId: string
  fromParentId: string
  toParentId: string
  destination: TransferDestination
}

export function isOrdinaryPocketCell(slot: string): boolean {
  return /^pocket[1-9]\d*$/.test(slot)
}

export function isSpecialSlotName(slot: string): boolean {
  return /^SpecialSlot\d+$/.test(slot)
}

function nonEmpty(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0
}

function gridCoord(n: number): boolean {
  return Number.isInteger(n) && n >= 0
}

/** 只做已知的粗筛；任务绑定、易变占地、SpecialSlotOnly 等仍由后端拒绝。 */
export function isTransferEligible(item: Pick<TransferItemLike, 'isWeapon' | 'modded' | 'w' | 'h'>): boolean {
  return (
    !item.isWeapon &&
    !item.modded &&
    Number.isInteger(item.w) &&
    Number.isInteger(item.h) &&
    item.w >= 1 &&
    item.h >= 1
  )
}

/**
 * 目标是否与源处在同一个位置/朝向。同位置不是一次可提交的转移；
 * 但口袋普通格与特殊槽同名不可能（前缀不同），换到另一槽永远算改动。
 */
export function isSameTransferPlace(source: TransferSource, target: TransferTarget): boolean {
  if (source.parentId !== target.parentId) return false
  if (target.zone === 'stash' || target.zone === 'box') {
    if (source.zone !== 'stash' && source.zone !== 'box') return false
    if (target.zone !== source.zone) return false
    if (target.zone === 'box' && target.slotId !== source.slotId) return false
    return source.item.x === target.x && source.item.y === target.y && source.item.rot === target.rot
  }
  return (source.zone === 'pocket' || source.zone === 'special') && target.slotId === source.slotId
}

/**
 * 把一次拖放整理成单次 transfer 请求：
 * - 网格目标带 `{slotId?, x, y, rot}`：仓库根不带 slotId，容器必须带当前真实网格槽名。
 * - 口袋/特殊槽目标只带 `{slotId}`，不夹带无意义的坐标。
 * - 同一网格/同一槽原位返回 null（不触发写盘）；真正跨父级即使目标格恰好同坐标也返回请求。
 * - 不构造任何删除/新增/批量操作；父级 id 缺失或直接以自身为父级时拒绝生成。
 */
export function buildTransferRequest(source: TransferSource, target: TransferTarget): TransferRequest | null {
  if (!nonEmpty(source.item.id) || !nonEmpty(source.parentId) || !nonEmpty(target.parentId)) return null
  if (source.item.id === target.parentId) return null
  if (!isTransferEligible(source.item)) return null
  if (isSameTransferPlace(source, target)) return null

  let destination: TransferDestination
  if (target.zone === 'stash') {
    if (!gridCoord(target.x) || !gridCoord(target.y) || typeof target.rot !== 'boolean') return null
    destination = { x: target.x, y: target.y, rot: target.rot }
  } else if (target.zone === 'box') {
    if (!nonEmpty(target.slotId) || !gridCoord(target.x) || !gridCoord(target.y) || typeof target.rot !== 'boolean') {
      return null
    }
    destination = { slotId: target.slotId, x: target.x, y: target.y, rot: target.rot }
  } else if (target.zone === 'pocket') {
    if (!isOrdinaryPocketCell(target.slotId) || source.item.w !== 1 || source.item.h !== 1) return null
    destination = { slotId: target.slotId }
  } else if (target.zone === 'special') {
    if (!isSpecialSlotName(target.slotId)) return null
    destination = { slotId: target.slotId }
  } else {
    return null
  }

  return {
    itemId: source.item.id,
    fromParentId: source.parentId,
    toParentId: target.parentId,
    destination
  }
}

export type TransferDropClass =
  | { kind: 'move' | 'swap'; source: TransferSource; target: TransferTarget; request: TransferRequest }
  | { kind: 'noop' }
  | { kind: 'invalid'; reason: 'ineligible' | 'geometry' | 'ambiguous' | 'destination' }

/**
 * 把落点几何 + 目标占位收敛成一次明确的界面预览与提交类别。
 * `occupied` 是目标候选矩形内的其他物品数（同网格预测已排除源自身；槽位由调用方排除自身）。
 * Rust 仍会重新判定真实占地、槽过滤器及互换的双向合法性，这里不代替后端放行。
 */
export function classifyTransferDrop(
  source: TransferSource,
  target: TransferTarget,
  occupied: number,
  geometryValid = true
): TransferDropClass {
  if (!isTransferEligible(source.item)) return { kind: 'invalid', reason: 'ineligible' }
  if (isSameTransferPlace(source, target)) return { kind: 'noop' }
  if ((target.zone === 'stash' || target.zone === 'box') && !geometryValid) {
    return { kind: 'invalid', reason: 'geometry' }
  }
  if (!Number.isInteger(occupied) || occupied < 0) return { kind: 'invalid', reason: 'destination' }
  if (occupied > 1) return { kind: 'invalid', reason: 'ambiguous' }
  const request = buildTransferRequest(source, target)
  if (!request) return { kind: 'invalid', reason: 'destination' }
  return { kind: occupied === 0 ? 'move' : 'swap', source, target, request }
}
