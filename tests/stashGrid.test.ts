import { describe, expect, it } from 'vitest'
import {
  GRID_GAP,
  anchorFromRect,
  evaluateGridPlacement,
  footprintFor,
  ghostBox,
  gridGeometry,
  gridRectsOverlap,
  itemFitsGrid,
  itemWithinGrid,
  passedDragThreshold,
  predictGridDrop,
  rectForPlacement,
  type GridGeometry,
  type GridItem
} from '../src/lib/stashGrid'

const item = (id: string, x: number, y: number, w = 1, h = 1, rot = false): GridItem => ({
  id,
  x,
  y,
  w,
  h,
  rot
})

const geo = (width: number, cols: number, rows: number, gap = GRID_GAP): GridGeometry => {
  const g = gridGeometry({ width, cols, rows, gap })
  if (!g) throw new Error('测试网格尺寸应有效')
  return g
}

describe('stashGrid 几何：显式轨道，不再产生第 11 条隐式列', () => {
  it('740.4px / 10 列的列距是 74.44px，最后一列右缘正好贴住舞台', () => {
    const g = geo(740.4, 10, 8)
    expect(g.track).toBeCloseTo(70.44, 10)
    expect(g.step).toBeCloseTo(74.44, 10)
    expect(g.cols).toBe(10)
    expect(g.rows).toBe(8)
    // 模型里没有、也不会按物品跨度生成额外轨道。
    expect(Object.keys(g)).not.toContain('implicitCols')

    const first = rectForPlacement(g, 0, 0, { w: 1, h: 1 })
    const last = rectForPlacement(g, 9, 0, { w: 1, h: 1 })
    expect(first.left).toBe(0)
    expect(first.width).toBeCloseTo(70.44, 10)
    expect(last.left).toBeCloseTo(9 * 74.44, 10)
    expect(last.left + last.width).toBeCloseTo(740.4, 10)
  })

  it('物品左缘按列距定位，跨格外框包含内部缝隙但不含尾缝', () => {
    const g = geo(740.4, 10, 8)
    const horizontal = rectForPlacement(g, 8, 2, { w: 2, h: 1 })
    expect(horizontal.left).toBeCloseTo(8 * 74.44, 10)
    expect(horizontal.top).toBeCloseTo(2 * 74.44, 10)
    expect(horizontal.width).toBeCloseTo(2 * 70.44 + 4, 10)
    expect(horizontal.width).toBeCloseTo(144.88, 10)
    expect(horizontal.left + horizontal.width).toBeCloseTo(740.4, 10)

    const vertical = rectForPlacement(g, 0, 6, { w: 1, h: 2 })
    expect(vertical.height).toBeCloseTo(144.88, 10)
    expect(vertical.top + vertical.height).toBeCloseTo(g.height, 10)
  })

  it('最底部多格保持完整高度，不随行号被压矮', () => {
    const g = geo(740.4, 10, 40)
    for (const h of [1, 2, 3, 4]) {
      const r = rectForPlacement(g, 3, 40 - h, { w: 1, h })
      const expected = h * g.track + (h - 1) * g.gap
      expect(r.height).toBeCloseTo(expected, 9)
      expect(r.top + r.height).toBeCloseTo(g.height, 9)
      // 每一行的步距一致：与同样高度的顶部物品相比没有被压缩。
      const top = rectForPlacement(g, 3, 0, { w: 1, h })
      expect(r.height).toBeCloseTo(top.height, 10)
    }
  })

  it('不同宽度、行列、间距与缩放后的小数尺寸都按同一公式推算', () => {
    const wide = geo(1100, 10, 6)
    expect(wide.step).toBeCloseTo(110.4, 10)
    expect(wide.track).toBeCloseTo(106.4, 10)
    expect(rectForPlacement(wide, 9, 5, { w: 1, h: 1 }).left + wide.track).toBeCloseTo(1100, 9)

    const narrow = geo(328.4375, 10, 20) // 125% 缩放下常见的分数像素
    expect(narrow.step).toBeCloseTo((328.4375 + 4) / 10, 10)
    const last = rectForPlacement(narrow, 9, 19, { w: 1, h: 1 })
    expect(last.left + last.width).toBeCloseTo(328.4375, 9)
    expect(last.top + last.height).toBeCloseTo(narrow.height, 9)

    const fiveCols = geo(517.25, 5, 7, 6)
    expect(fiveCols.step).toBeCloseTo((517.25 + 6) / 5, 10)
    expect(rectForPlacement(fiveCols, 4, 6, { w: 1, h: 1 }).left + fiveCols.track).toBeCloseTo(517.25, 9)
  })

  it('非法几何返回 null：零宽、非正行列、轨道被缝隙挤没', () => {
    expect(gridGeometry({ width: 0, cols: 10, rows: 8 })).toBeNull()
    expect(gridGeometry({ width: Number.NaN, cols: 10, rows: 8 })).toBeNull()
    expect(gridGeometry({ width: 740, cols: 0, rows: 8 })).toBeNull()
    expect(gridGeometry({ width: 740, cols: 10, rows: 1.5 })).toBeNull()
    expect(gridGeometry({ width: 740, cols: 10, rows: 8, gap: -1 })).toBeNull()
    expect(gridGeometry({ width: 36, cols: 10, rows: 8, gap: 4 })).toBeNull()
    expect(gridGeometry({ width: 36.01, cols: 10, rows: 8, gap: 4 })?.track).toBeCloseTo(0.001, 10)
  })

  it('旋转交换实际宽高；2×2 与正方形单格朝向变化但占地不变', () => {
    expect(footprintFor({ w: 3, h: 1 }, false)).toEqual({ w: 3, h: 1 })
    expect(footprintFor({ w: 3, h: 1 }, true)).toEqual({ w: 1, h: 3 })
    expect(footprintFor({ w: 0, h: 2 }, true)).toEqual({ w: 2, h: 1 })
    expect(footprintFor({ w: 2, h: 2 }, true)).toEqual({ w: 2, h: 2 })
    expect(itemFitsGrid(item('a', 0, 0, 3, 1), 3, 3, false)).toBe(true)
    expect(itemFitsGrid(item('a', 0, 0, 3, 1), 2, 3, false)).toBe(false)
    expect(itemFitsGrid(item('a', 0, 0, 3, 1), 2, 3, true)).toBe(true)
  })

  it('只有尺寸与坐标都在显式网格内的物品才进入物品层', () => {
    expect(itemWithinGrid(item('ok', 9, 7, 1, 1), 10, 8)).toBe(true)
    expect(itemWithinGrid(item('wide-edge', 8, 2, 2, 1), 10, 8)).toBe(true)
    expect(itemWithinGrid(item('rot-edge', 9, 6, 2, 1, true), 10, 8)).toBe(true)
    // 越界、小数格、负坐标、尺寸本身超出模板，都不能生成隐式轨道。
    expect(itemWithinGrid(item('over-x', 10, 0, 1, 1), 10, 8)).toBe(false)
    expect(itemWithinGrid(item('over-span', 9, 0, 2, 1), 10, 8)).toBe(false)
    expect(itemWithinGrid(item('rot-over', 9, 7, 2, 1, true), 10, 8)).toBe(false)
    expect(itemWithinGrid(item('fraction', 1.5, 0, 1, 1), 10, 8)).toBe(false)
    expect(itemWithinGrid(item('negative', -1, 0, 1, 1), 10, 8)).toBe(false)
    expect(itemWithinGrid(item('huge', 0, 0, 11, 1), 10, 8)).toBe(false)
  })
})

describe('stashGrid 放置资格与后端矩形规则一致', () => {
  const g = geo(740.4, 10, 8)

  it('贴边与越界：横向、纵向、右下角都按实际朝向判定', () => {
    const wide = item('wide', 8, 2, 2, 1)
    expect(evaluateGridPlacement({ geometry: g, item: wide, others: [], x: 8, y: 2, rot: false }).valid).toBe(true)
    const overX = evaluateGridPlacement({ geometry: g, item: wide, others: [], x: 9, y: 2, rot: false })
    expect(overX).toMatchObject({ valid: false, reason: 'out-of-bounds', rect: null })

    const tall = item('tall', 0, 6, 2, 1)
    expect(evaluateGridPlacement({ geometry: g, item: tall, others: [], x: 0, y: 6, rot: false }).valid).toBe(true)
    // 旋转后需两行高：同样在 y=6 会越界，但放到 y=6 对 2×1 原始朝向合法。
    expect(evaluateGridPlacement({ geometry: g, item: tall, others: [], x: 5, y: 6, rot: true }).valid).toBe(true)
    expect(evaluateGridPlacement({ geometry: g, item: tall, others: [], x: 5, y: 7, rot: true }).reason).toBe('out-of-bounds')

    expect(evaluateGridPlacement({ geometry: g, item: wide, others: [], x: -1, y: 0, rot: false }).reason).toBe('out-of-bounds')
    expect(evaluateGridPlacement({ geometry: g, item: wide, others: [], x: 0, y: -1, rot: false }).reason).toBe('out-of-bounds')
    expect(evaluateGridPlacement({ geometry: g, item: wide, others: [], x: 1.5, y: 0, rot: false }).reason).toBe('out-of-bounds')
    expect(evaluateGridPlacement({ geometry: g, item: item('huge', 0, 0, 11, 1), others: [], x: 0, y: 0, rot: false })).toMatchObject({
      valid: false,
      reason: 'out-of-bounds',
      rect: null
    })
  })

  it('与其他物品重叠被拒绝并给出预览矩形；贴边不算重叠', () => {
    const target = item('target', 0, 0, 1, 2)
    const blocker = item('blocker', 2, 2, 2, 1)
    const hit = evaluateGridPlacement({ geometry: g, item: target, others: [blocker], x: 2, y: 1, rot: false })
    expect(hit).toMatchObject({ valid: false, reason: 'occupied', blockerId: 'blocker' })
    expect(hit.rect).toMatchObject({ left: 2 * g.step, top: 1 * g.step })
    expect(hit.changed).toBe(true)

    // 贴着 blocker 左边或上边放下都可以。
    expect(evaluateGridPlacement({ geometry: g, item: target, others: [blocker], x: 1, y: 1, rot: false }).valid).toBe(true)
    expect(evaluateGridPlacement({ geometry: g, item: target, others: [blocker], x: 2, y: 0, rot: false }).valid).toBe(true)
  })

  it('其他物品按自己的 rot 占位；自己、无坐标子件和负坐标行不阻挡', () => {
    const target = item('target', 3, 4, 1, 2)
    const otherRotated = item('other', 1, 0, 2, 1, true) // 实际 1×2，占 (1,0)(1,1)
    expect(evaluateGridPlacement({ geometry: g, item: target, others: [otherRotated], x: 1, y: 1, rot: false }).blockerId).toBe('other')
    expect(evaluateGridPlacement({ geometry: g, item: target, others: [otherRotated], x: 2, y: 0, rot: false }).valid).toBe(true)

    const self = item('target', 3, 4, 1, 2)
    expect(evaluateGridPlacement({ geometry: g, item: target, others: [self], x: 3, y: 4, rot: false })).toMatchObject({
      valid: true,
      changed: false,
      reason: 'ok'
    })
    const unplaced = item('child', -1, -1, 4, 4)
    expect(evaluateGridPlacement({ geometry: g, item: target, others: [unplaced], x: 0, y: 0, rot: false }).valid).toBe(true)
    const negativeRow = item('loose', -5, 0, 2, 2)
    expect(evaluateGridPlacement({ geometry: g, item: target, others: [negativeRow], x: 0, y: 0, rot: false }).valid).toBe(true)
  })

  it('旋转同样走重叠检查；原位旋转被占时不能写盘', () => {
    const tall = item('tall', 2, 0, 2, 1) // 原占 (2,0)(3,0)
    const below = item('below', 2, 1, 1, 1)
    const rotated = evaluateGridPlacement({ geometry: g, item: tall, others: [below], x: 2, y: 0, rot: true })
    // 旋转后 1×2 占 (2,0)(2,1)，与 (2,1) 冲突。
    expect(rotated).toMatchObject({ valid: false, reason: 'occupied', blockerId: 'below', changed: true })
    expect(rotated.rect).not.toBeNull()

    const free = evaluateGridPlacement({ geometry: g, item: tall, others: [below], x: 3, y: 0, rot: true })
    expect(free).toMatchObject({ valid: true, reason: 'ok', changed: true, rot: true, footprint: { w: 1, h: 2 } })
  })

  it('2×2 方形物品旋转占地不变但仍是一次有效朝向改动', () => {
    const square = item('square', 4, 3, 2, 2, false)
    const r = evaluateGridPlacement({ geometry: g, item: square, others: [], x: 4, y: 3, rot: true })
    expect(r).toMatchObject({ valid: true, changed: true, rot: true, footprint: { w: 2, h: 2 } })
    expect(gridRectsOverlap({ x: 0, y: 0, w: 2, h: 2 }, { x: 2, y: 0, w: 1, h: 2 })).toBe(false)
    expect(gridRectsOverlap({ x: 0, y: 0, w: 2, h: 2 }, { x: 1, y: 1, w: 1, h: 1 })).toBe(true)
  })
})

describe('stashGrid 指针预测：幽灵尺寸、抓取锚点与松手落点', () => {
  const g = geo(740.4, 10, 8)
  const origin = { left: 120, top: 80 }
  const fields = { geometry: g, origin, others: [] as GridItem[] }

  it('幽灵框按当前朝向占据真实跨格外框，指针停在同一相对锚点', () => {
    const start = item('rifle', 0, 0, 3, 1, false)
    const width = 3 * g.step - g.gap
    const anchor = anchorFromRect({ x: origin.left + width / 2, y: origin.top + g.track * 0.5 }, { left: origin.left, top: origin.top, width, height: g.track })
    expect(anchor.x).toBeCloseTo(0.5, 6)
    expect(anchor.y).toBeCloseTo(0.5, 6)

    const horizontal = ghostBox(g, start, false, anchor)
    expect(horizontal.w).toBeCloseTo(3 * g.step - g.gap, 9)
    expect(horizontal.h).toBeCloseTo(g.track, 9)
    expect(horizontal.lx).toBeCloseTo(horizontal.w / 2, 9)
    expect(horizontal.ly).toBeCloseTo(g.track / 2, 9)

    const vertical = ghostBox(g, start, true, anchor)
    expect(vertical.w).toBeCloseTo(g.track, 9)
    expect(vertical.h).toBeCloseTo(3 * g.step - g.gap, 9)
    expect(vertical.lx).toBeCloseTo(g.track / 2, 9)
    expect(vertical.ly).toBeCloseTo(vertical.h / 2, 9)

    // 指针略超外框时锚点夹进 0..1；零尺寸退回中心。
    expect(anchorFromRect({ x: -100, y: 999 }, { left: 0, top: 0, width: 50, height: 50 })).toEqual({ x: 0, y: 1 })
    expect(anchorFromRect({ x: 10, y: 10 }, { left: 0, top: 0, width: 0, height: 0 })).toEqual({ x: 0.5, y: 0.5 })
  })

  it('单格：从抓取点反推左上角，落在边缘仍吸附当前格而不是偏到下一格', () => {
    const it = item('cell', 0, 0, 1, 1)
    for (const ratio of [0.05, 0.5, 0.95]) {
      const anchor = { x: ratio, y: ratio }
      const pointer = { x: origin.left + 3 * g.step + ratio * g.track, y: origin.top + 2 * g.step + ratio * g.track }
      const p = predictGridDrop({ ...fields, item: it, pointer, anchor, rot: false })
      expect(p).toMatchObject({ valid: true, reason: 'ok', x: 3, y: 2, changed: true })
      expect(p.rect).toMatchObject({ left: 3 * g.step, top: 2 * g.step })
    }
  })

  it('从水平 3×1 旋转成垂直 1×3 后落位，向后的后端动作为 rot:true 的 1×3', () => {
    const it = item('rifle', 0, 0, 3, 1, false)
    const anchor = { x: 0.5, y: 0.5 }
    // 先把指针移到普通水平物品会落到 (2,4) 的位置（水平抓取偏移是 1.5 格宽）。
    const anchorAtTarget = { x: origin.left + 3 * g.step, y: origin.top + 4.5 * g.step }
    const horizontal = predictGridDrop({ ...fields, item: it, pointer: anchorAtTarget, anchor, rot: false })
    expect(horizontal).toMatchObject({ valid: true, x: 2, y: 4, changed: true, rot: false })

    // 旋转后幽灵变窄变高，同一指针改按垂直 1×3 的外框与偏移推算。
    const rotated = predictGridDrop({ ...fields, item: it, pointer: anchorAtTarget, anchor, rot: true })
    expect(rotated).toMatchObject({ valid: true, reason: 'ok', x: 3, y: 3, rot: true, changed: true })
    expect(rotated.footprint).toEqual({ w: 1, h: 3 })
    expect(rotated.rect?.width).toBeCloseTo(g.track, 9)
    expect(rotated.rect?.height).toBeCloseTo(3 * g.step - g.gap, 9)
  })

  it('多格 2×2 与垂直 2×1 都按幽灵跨格尺寸计算，不被当成单格', () => {
    const twoByTwo = item('case', 0, 0, 2, 2)
    const anchor = { x: 0.5, y: 0.5 }
    const ghost = ghostBox(g, twoByTwo, false, anchor)
    const pointer = { x: origin.left + 5 * g.step + ghost.lx, y: origin.top + 3 * g.step + ghost.ly }
    expect(predictGridDrop({ ...fields, item: twoByTwo, pointer, anchor, rot: false })).toMatchObject({
      valid: true,
      x: 5,
      y: 3,
      footprint: { w: 2, h: 2 }
    })
    // 2×2 占地不变，但朝向翻转仍是一次真实改动（changed=true），后端会更新 location.r。
    expect(predictGridDrop({ ...fields, item: twoByTwo, pointer, anchor, rot: true })).toMatchObject({
      valid: true,
      x: 5,
      y: 3,
      changed: true,
      rot: true
    })
    // 已在该位置且保持原朝向才是无改动。
    expect(predictGridDrop({ ...fields, item: { ...twoByTwo, x: 5, y: 3 }, pointer, anchor, rot: false })).toMatchObject({ changed: false })

    const vertical = item('scope', 0, 0, 1, 2)
    const gv = ghostBox(g, vertical, false, anchor)
    const pv = { x: origin.left + 4 * g.step + gv.lx, y: origin.top + 2 * g.step + gv.ly }
    expect(predictGridDrop({ ...fields, item: vertical, pointer: pv, anchor, rot: false })).toMatchObject({
      valid: true,
      x: 4,
      y: 2,
      footprint: { w: 1, h: 2 }
    })
  })

  it('指针在舞台内靠右/靠下时夹进最后一个合法位置', () => {
    const wide = item('wide', 0, 0, 2, 1)
    for (const [rot, targetX] of [[false, 8], [true, 9]] as const) {
      const anchor = { x: 0.5, y: 0.5 }
      // 指针几乎贴住右缘、但仍在舞台内。
      const pointer = { x: origin.left + g.width - 0.01, y: origin.top + g.height - 0.01 }
      const p = predictGridDrop({ ...fields, item: wide, pointer, anchor, rot })
      expect(p.valid).toBe(true)
      expect(p.x).toBe(targetX)
      expect(p.x + p.footprint.w).toBeLessThanOrEqual(g.cols)
      expect(p.y + p.footprint.h).toBeLessThanOrEqual(g.rows)
      expect(p.y).toBe(rot ? g.rows - 2 : g.rows - 1)
    }
  })

  it('指针离开舞台的任何一边都判无效，不硬吸到边缘', () => {
    const it = item('cell', 0, 0, 1, 1)
    const anchor = { x: 0.5, y: 0.5 }
    const probes = [
      { x: origin.left - 0.01, y: origin.top + g.step },
      { x: origin.left + g.step, y: origin.top - 0.01 },
      { x: origin.left + g.width + 0.01, y: origin.top + g.step },
      { x: origin.left + g.step, y: origin.top + g.height + 0.01 },
      { x: Number.NaN, y: origin.top + g.step }
    ]
    for (const pointer of probes) {
      const p = predictGridDrop({ ...fields, item: it, pointer, anchor, rot: false })
      expect(p).toMatchObject({ valid: false, reason: 'outside', changed: false })
    }
  })

  it('预览阶段就识别占位冲突，仍返回红色预览用的矩形与阻挡者', () => {
    const it = item('cell', 0, 0, 1, 1)
    const blocker = item('box', 4, 2, 2, 2)
    const pointer = { x: origin.left + 5.5 * g.step, y: origin.top + 3.2 * g.step }
    const p = predictGridDrop({ ...fields, others: [blocker], item: it, pointer, anchor: { x: 0.5, y: 0.5 }, rot: false })
    expect(p).toMatchObject({ valid: false, reason: 'occupied', x: 5, y: 3, blockerId: 'box', changed: false })
    expect(p.rect).toEqual(rectForPlacement(g, 5, 3, { w: 1, h: 1 }))
  })

  it('原地松手不产生改动；只按 R 时优先留在原位旋转，被占/越界则安全拒绝', () => {
    const it = item('rifle', 8, 4, 2, 1, false)
    const anchor = { x: 0.9, y: 0.8 }
    const pointer = { x: origin.left + 9.5 * g.step, y: origin.top + 4.6 * g.step }
    expect(predictGridDrop({ ...fields, item: it, pointer, anchor: { x: 0.1, y: 0.2 }, rot: false })).toMatchObject({
      valid: true,
      x: 8,
      y: 4,
      changed: false
    })

    const pinned = predictGridDrop({ ...fields, item: it, pointer, anchor, rot: true, pinOrigin: true })
    expect(pinned).toMatchObject({ valid: true, reason: 'ok', x: 8, y: 4, rot: true, changed: true, footprint: { w: 1, h: 2 } })
    // 不固定原位时，同一锚点会按指针重新求左上角，证明 pinOrigin 确实生效。
    const free = predictGridDrop({ ...fields, item: it, pointer, anchor, rot: true })
    expect(free.x).not.toBe(8)

    const blocker = item('below', 8, 5, 1, 1)
    expect(predictGridDrop({ ...fields, others: [blocker], item: it, pointer, anchor, rot: true, pinOrigin: true })).toMatchObject({
      valid: false,
      reason: 'occupied',
      x: 8,
      y: 4,
      blockerId: 'below'
    })

    const bottom = item('long', 8, 7, 2, 1, false)
    expect(predictGridDrop({ ...fields, item: bottom, pointer, anchor, rot: true, pinOrigin: true })).toMatchObject({
      valid: false,
      reason: 'out-of-bounds',
      x: 8,
      y: 7
    })
  })

  it('没有有效几何（隐藏/零宽/非法行列）时不猜测落点', () => {
    const it = item('cell', 2, 1, 1, 1)
    expect(
      predictGridDrop({ geometry: null, item: it, others: [], pointer: { x: 300, y: 300 }, origin: { left: 0, top: 0 }, anchor: { x: 0.5, y: 0.5 }, rot: false })
    ).toMatchObject({ valid: false, reason: 'no-grid', rect: null, changed: false })
  })

  it('拖拽阈值过滤轻微手抖；纯点击不进入写盘分支', () => {
    expect(passedDragThreshold({ x: 10, y: 10 }, { x: 12, y: 11 })).toBe(false)
    expect(passedDragThreshold({ x: 10, y: 10 }, { x: 13, y: 10 })).toBe(true)
    expect(passedDragThreshold({ x: 10, y: 10 }, { x: 11, y: 12 }, 2)).toBe(true)
  })
})
