/**
 * 仓库 / 容器共用的格子几何与落点模型（纯函数，不读写存档）。
 *
 * CSS 轨迹宽度与 Rust `move_item_in_stash` 的矩形判定使用同一套口径：
 * 列距 = 格子宽 + 缝宽；占地 w×h 的格块跨过内部缝隙，外框宽 = w * 列距 - 缝宽。
 * 底格层只负责画出格子；物品与落点预览放在另一层、使用同一组明确的行列模板，
 * 不允许物品参与底格层的自动排布（否则越界物品会撑出隐式列，挤歪整张网格）。
 */

export const GRID_GAP = 4

export interface GridFootprint {
  w: number
  h: number
}

export interface GridItem extends GridFootprint {
  id: string
  x: number
  y: number
  rot: boolean
}

export interface GridGeometry {
  cols: number
  rows: number
  gap: number
  /** 舞台外框的 CSS 像素宽（含列间缝） */
  width: number
  /** 舞台外框的 CSS 像素高（含行间缝） */
  height: number
  /** 单条轨道的边长 */
  track: number
  /** 相邻两格轨道起点的距离 */
  step: number
}

export interface PixelRect {
  left: number
  top: number
  width: number
  height: number
}

export interface GridCellRect {
  x: number
  y: number
  w: number
  h: number
}

export interface GridGeometryInput {
  width: number
  cols: number
  rows: number
  gap?: number
}

export interface GridGhostBox {
  w: number
  h: number
  lx: number
  ly: number
}

export type GridDropReason = 'ok' | 'no-grid' | 'outside' | 'out-of-bounds' | 'occupied'

export interface GridPlacementCheck {
  valid: boolean
  reason: Exclude<GridDropReason, 'no-grid' | 'outside'>
  x: number
  y: number
  rot: boolean
  footprint: GridFootprint
  /** 吸附后的像素外框；放不下（尺寸本身超出网格）时为 null */
  rect: PixelRect | null
  changed: boolean
  blockerId: string | null
}

export interface GridDropPrediction extends Omit<GridPlacementCheck, 'reason'> {
  id: string
  reason: GridDropReason
}

export interface GridDropInput {
  geometry: GridGeometry | null
  item: GridItem
  /** 同一父格（顶层仓库或当前容器）里的其他全部物品，不能用搜索过滤后的列表 */
  others: readonly GridItem[]
  pointer: { x: number; y: number }
  /** 网格舞台左上角的视口坐标（getBoundingClientRect） */
  origin: { left: number; top: number }
  /** 按下时指针落在物品可见外框内的归一化位置（0..1） */
  anchor: { x: number; y: number }
  rot: boolean
  /** 旋转但没移动指针时留在原位评估，避免按一下 R 被指针锚点带偏一格 */
  pinOrigin?: boolean
}

/**
 * 一块可接收落点的网格（顶层仓库、打开的容器，或将来同屏显示的其它网格）。
 * `id` 由调用方定义，只用于把命中结果映射回对应的界面/请求；模型不解析其含义。
 */
export interface GridDropSurface extends PixelRect {
  id: string
  cols: number
  rows: number
  /** 该网格里的全部物品，不能用搜索过滤后的列表。 */
  items: readonly GridItem[]
}

export interface SurfaceDrop {
  surfaceId: string
  prediction: GridDropPrediction
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, v))
}

/** 模板尺寸非法时按 Rust 的 max(1) 口径兜底。 */
function span(n: number): number {
  return Number.isFinite(n) ? Math.max(1, Math.trunc(n)) : 1
}

/** 物品在给定朝向下的实际占地（旋转时宽高互换）。 */
export function footprintFor(
  item: Pick<GridItem, 'w' | 'h'>,
  rot: boolean
): GridFootprint {
  const bw = span(item.w)
  const bh = span(item.h)
  return rot ? { w: bh, h: bw } : { w: bw, h: bh }
}

export function itemFitsGrid(
  item: Pick<GridItem, 'w' | 'h' | 'rot'>,
  cols: number,
  rows: number,
  rot: boolean = item.rot
): boolean {
  if (!Number.isInteger(cols) || !Number.isInteger(rows) || cols < 1 || rows < 1) return false
  const fp = footprintFor(item, rot)
  return fp.w <= cols && fp.h <= rows
}

/**
 * 物品当前存档位置能否画在显式网格内（尺寸与坐标都合法）。
 * 越界/小数格的旧数据不进入物品层，避免 CSS Grid 为它生成隐式轨道挤歪底格。
 */
export function itemWithinGrid(
  item: Pick<GridItem, 'w' | 'h' | 'rot' | 'x' | 'y'>,
  cols: number,
  rows: number,
  rot: boolean = item.rot
): boolean {
  if (!itemFitsGrid(item, cols, rows, rot)) return false
  if (!Number.isInteger(item.x) || !Number.isInteger(item.y) || item.x < 0 || item.y < 0) return false
  const fp = footprintFor(item, rot)
  return item.x + fp.w <= cols && item.y + fp.h <= rows
}

/**
 * 从实测舞台宽度推导轨道尺寸。宽度/行列非法或轨道被缝隙挤到非正时返回 null，
 * 调用方应放弃落位（不拿猜测的尺寸写存档）。
 */
export function gridGeometry(input: GridGeometryInput): GridGeometry | null {
  const { cols, rows } = input
  const gap = input.gap ?? GRID_GAP
  if (
    !Number.isFinite(input.width) ||
    input.width <= 0 ||
    !Number.isInteger(cols) ||
    !Number.isInteger(rows) ||
    cols < 1 ||
    rows < 1 ||
    !Number.isFinite(gap) ||
    gap < 0
  ) {
    return null
  }
  const track = (input.width - gap * (cols - 1)) / cols
  if (!(track > 0)) return null
  const step = track + gap
  const height = rows * step - gap
  return { cols, rows, gap, width: input.width, height, track, step }
}

/** 格坐标 → 舞台内的 CSS 像素外框（与 CSS Grid 的跨轨道外框同口径）。 */
export function rectForPlacement(
  geometry: GridGeometry,
  x: number,
  y: number,
  footprint: GridFootprint
): PixelRect {
  const fw = span(footprint.w)
  const fh = span(footprint.h)
  return {
    left: x * geometry.step,
    top: y * geometry.step,
    width: fw * geometry.step - geometry.gap,
    height: fh * geometry.step - geometry.gap
  }
}

/** 两个占用矩形是否相交（边贴边不算；与后端的严格不等式一致）。 */
export function gridRectsOverlap(a: GridCellRect, b: GridCellRect): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/**
 * 评估一件物品在指定格坐标/朝向是否合法：
 * 先判越界，再按同一父格内其他物品的实际朝向判重叠（跳过自己与没有坐标的条目）。
 */
export function evaluateGridPlacement(args: {
  geometry: GridGeometry
  item: GridItem
  others: readonly GridItem[]
  x: number
  y: number
  rot: boolean
}): GridPlacementCheck {
  const { geometry, item, others, x, y, rot } = args
  const fp = footprintFor(item, rot)
  const rotated = Boolean(rot)
  const changed = x !== item.x || y !== item.y || rotated !== Boolean(item.rot)
  const base = { x, y, rot: rotated, footprint: fp, changed }

  if (!itemFitsGrid(item, geometry.cols, geometry.rows, rot)) {
    return { ...base, valid: false, reason: 'out-of-bounds', rect: null, blockerId: null }
  }
  if (!Number.isInteger(x) || !Number.isInteger(y) || x < 0 || y < 0 || x + fp.w > geometry.cols || y + fp.h > geometry.rows) {
    return { ...base, valid: false, reason: 'out-of-bounds', rect: null, blockerId: null }
  }

  const candidate: GridCellRect = { x, y, w: fp.w, h: fp.h }
  const rect = rectForPlacement(geometry, x, y, fp)
  for (const other of others) {
    if (other.id === item.id) continue
    // 没有格坐标的子件/未摆放行（后端投影为 -1）不参与占位。
    if (!Number.isFinite(other.x) || !Number.isFinite(other.y) || other.x < 0 || other.y < 0) continue
    const ofp = footprintFor(other, Boolean(other.rot))
    const occupied: GridCellRect = { x: other.x, y: other.y, w: ofp.w, h: ofp.h }
    if (gridRectsOverlap(candidate, occupied)) {
      return { ...base, valid: false, reason: 'occupied', rect, blockerId: other.id }
    }
  }
  return { ...base, valid: true, reason: 'ok', rect, blockerId: null }
}

/** 指针在元素内相对位置 → 归一化抓取锚点；尺寸为 0 时退回中心。 */
export function anchorFromRect(
  pointer: { x: number; y: number },
  rect: { left: number; top: number; width: number; height: number }
): { x: number; y: number } {
  return {
    x: rect.width > 0 ? clamp((pointer.x - rect.left) / rect.width, 0, 1) : 0.5,
    y: rect.height > 0 ? clamp((pointer.y - rect.top) / rect.height, 0, 1) : 0.5
  }
}

/** 拖拽幽灵框：按当前朝向的实际像素占地，指针保持在同一相对锚点。 */
export function ghostBox(
  geometry: GridGeometry,
  item: Pick<GridItem, 'w' | 'h'>,
  rot: boolean,
  anchor: { x: number; y: number }
): GridGhostBox {
  const fp = footprintFor(item, rot)
  const frame = rectForPlacement(geometry, 0, 0, fp)
  const ax = clamp(Number.isFinite(anchor.x) ? anchor.x : 0.5, 0, 1)
  const ay = clamp(Number.isFinite(anchor.y) ? anchor.y : 0.5, 0, 1)
  return { w: frame.width, h: frame.height, lx: frame.width * ax, ly: frame.height * ay }
}

/** 指针位移是否达到拖拽阈值（纯点击不触发任何写入）。 */
export function passedDragThreshold(
  start: { x: number; y: number },
  current: { x: number; y: number },
  threshold: number = 3
): boolean {
  return Math.hypot(current.x - start.x, current.y - start.y) >= threshold
}

/**
 * 预测松手落点。
 * - 指针离开舞台：非法（红框/不写盘），不把物品硬吸到边缘。
 * - 指针在舞台内：由「指针 - 当前朝向的抓取偏移」反推左上角，round 到最近格后夹进合法范围。
 * - 仍走完整的越界 + 占位校验；返回的格坐标/朝向就是要交给后端的值。
 */
export function predictGridDrop(input: GridDropInput): GridDropPrediction {
  const { geometry, item, others, pointer, origin, anchor, rot } = input
  const rotated = Boolean(rot)
  const fp = footprintFor(item, rot)
  if (!geometry) {
    return {
      id: item.id,
      valid: false,
      reason: 'no-grid',
      x: item.x,
      y: item.y,
      rot: rotated,
      footprint: fp,
      rect: null,
      changed: false,
      blockerId: null
    }
  }

  const relX = pointer.x - origin.left
  const relY = pointer.y - origin.top
  const inside =
    Number.isFinite(relX) &&
    Number.isFinite(relY) &&
    relX >= 0 &&
    relX <= geometry.width &&
    relY >= 0 &&
    relY <= geometry.height

  let x = 0
  let y = 0
  if (input.pinOrigin && Number.isFinite(item.x) && Number.isFinite(item.y)) {
    x = item.x
    y = item.y
  } else if (fp.w <= geometry.cols && fp.h <= geometry.rows) {
    const ghost = ghostBox(geometry, item, rotated, anchor)
    const rawX = Number.isFinite(relX) ? (relX - ghost.lx) / geometry.step : 0
    const rawY = Number.isFinite(relY) ? (relY - ghost.ly) / geometry.step : 0
    x = clamp(Math.round(rawX), 0, geometry.cols - fp.w)
    y = clamp(Math.round(rawY), 0, geometry.rows - fp.h)
    // Math.round(-0.2) 在 JS 里是 -0；转成普通 0，避免序列化/比较里出现负零。
    if (Object.is(x, -0)) x = 0
    if (Object.is(y, -0)) y = 0
  }

  const checked = evaluateGridPlacement({ geometry, item, others, x, y, rot: rotated })
  if (!inside) {
    return { ...checked, id: item.id, valid: false, reason: 'outside', changed: false }
  }
  // 只有真的能落下的不同位置才算一次改动；非法预览的 changed 恒为 false。
  return { ...checked, id: item.id, changed: checked.valid && checked.changed }
}

/**
 * 在一组网格里找指针命中的那一块并预测落点。数组按视觉层级从上到下排列，
 * 后面的网格不会越过已命中的上层网格；互不重叠的网格（例如同屏的仓库与容器）
 * 各自只读取自己父级的物品，不能用源网格的物品判断目标占位。
 */
export function predictGridDropOnSurfaces(
  surfaces: readonly GridDropSurface[],
  pointer: { x: number; y: number },
  item: Pick<GridItem, 'id' | 'w' | 'h'>,
  anchor: { x: number; y: number },
  rot: boolean,
  pinOrigin?: Pick<GridItem, 'x' | 'y'>
): SurfaceDrop | null {
  if (!Number.isFinite(pointer.x) || !Number.isFinite(pointer.y)) return null
  for (const surface of surfaces) {
    const { left, top, width, height } = surface
    if (!Number.isFinite(left) || !Number.isFinite(top) || !Number.isFinite(width) || !Number.isFinite(height)) continue
    if (width <= 0 || height <= 0) continue
    if (pointer.x < left || pointer.x > left + width || pointer.y < top || pointer.y > top + height) continue
    const geometry = gridGeometry({ width, cols: surface.cols, rows: surface.rows })
    if (!geometry) continue
    const prediction = predictGridDrop({
      geometry,
      // pinOrigin 只适用于同父级旋转；跨网格调用方不传坐标，避免源坐标泄漏到目标。
      item: { ...item, x: pinOrigin?.x ?? -1, y: pinOrigin?.y ?? -1, rot },
      others: surface.items,
      pointer,
      origin: { left, top },
      anchor,
      rot,
      pinOrigin: Boolean(pinOrigin)
    })
    return { surfaceId: surface.id, prediction }
  }
  return null
}
