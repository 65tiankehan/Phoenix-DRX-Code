/**
 * 口袋 / 特殊槽的拖放命中（纯函数，不读写存档）。
 *
 * 这些格子的资格与交换规则由 Rust 端按模板校验；前端只负责把真实 DOM 外框
 * 换算成命中的槽位，绝不凭物品名称、模板或槽位序号猜「能不能放」。
 */

export interface SlotHitRect {
  left: number
  top: number
  width: number
  height: number
}

export interface SlotHitTarget<T extends string = string> {
  id: T
  rect: SlotHitRect
}

/**
 * 返回指针命中的槽位；完全落在所有卡片之外返回 null（松手即取消）。
 * 叠在一起的异常布局里选面积更小的那一个，面积相同时保留先出现的槽位。
 */
export function slotAtPoint<T extends string>(
  point: { x: number; y: number },
  targets: readonly SlotHitTarget<T>[]
): T | null {
  if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) return null
  let hit: T | null = null
  let smallest = Number.POSITIVE_INFINITY
  for (const target of targets) {
    const { left, top, width, height } = target.rect
    if (
      !Number.isFinite(left) ||
      !Number.isFinite(top) ||
      !Number.isFinite(width) ||
      !Number.isFinite(height) ||
      width <= 0 ||
      height <= 0
    ) {
      continue
    }
    if (point.x < left || point.x > left + width || point.y < top || point.y > top + height) continue
    const area = width * height
    if (area < smallest) {
      smallest = area
      hit = target.id
    }
  }
  return hit
}

export type SlotDropDecision =
  | { kind: 'cancel' }
  | { kind: 'move'; slot: string }

/**
 * 松手决策：未越过拖拽阈值、落在卡片外、或仍指回来源槽都不写盘。
 * 这一层不判断资格；返回 move 后仍只调用 Rust 已有的槽位校验命令。
 */
export function decideSlotDrop(args: {
  from: string
  target: string | null
  moved: boolean
}): SlotDropDecision {
  if (!args.moved || !args.target || args.target === args.from) return { kind: 'cancel' }
  return { kind: 'move', slot: args.target }
}
