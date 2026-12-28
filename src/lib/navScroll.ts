/** 底部导航横向滚动的纯几何；DOM 读取与平滑动画留给 PhxDock。 */

export interface NavScrollMetrics {
  overflowing: boolean
  atStart: boolean
  atEnd: boolean
  max: number
}

/** 容许缩放与亚像素布局造成的 1px 误差，避免已有余量却滚不到边。 */
const EDGE_EPSILON = 1

export function measureNavScroll(
  scrollLeft: number,
  clientWidth: number,
  scrollWidth: number,
): NavScrollMetrics {
  const max = Math.max(0, scrollWidth - clientWidth)
  const overflowing = max > EDGE_EPSILON
  if (!overflowing) return { overflowing: false, atStart: true, atEnd: true, max }
  return {
    overflowing,
    atStart: scrollLeft <= EDGE_EPSILON,
    atEnd: scrollLeft >= max - EDGE_EPSILON,
    max,
  }
}

/** 一次推进约七成视口：露出足够多的新入口，同时留下一个旧入口作位置参照。 */
export function navScrollStep(clientWidth: number): number {
  return Math.max(96, Math.floor(clientWidth * 0.72))
}

export function clampNavScroll(left: number, clientWidth: number, scrollWidth: number): number {
  return Math.min(Math.max(0, scrollWidth - clientWidth), Math.max(0, left))
}

/** 点击一个方向后应到达的 scrollLeft；已在边界时保持不动。 */
export function navScrollTarget(
  scrollLeft: number,
  direction: -1 | 1,
  clientWidth: number,
  scrollWidth: number,
): number {
  return clampNavScroll(scrollLeft + direction * navScrollStep(clientWidth), clientWidth, scrollWidth)
}

/** 激活项超出视口时返回最小露出位移（带边距）；已完整可见返回 0。 */
export function navRevealDelta(
  itemLeft: number,
  itemWidth: number,
  scrollLeft: number,
  clientWidth: number,
  margin = 6,
): number {
  const itemStart = itemLeft - margin
  const itemEnd = itemLeft + itemWidth + margin
  if (itemStart < scrollLeft) return itemStart - scrollLeft
  const visibleEnd = scrollLeft + clientWidth
  if (itemEnd > visibleEnd) return itemEnd - visibleEnd
  return 0
}
