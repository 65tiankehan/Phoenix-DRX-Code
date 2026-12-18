import { describe, expect, it } from 'vitest'
import { decideSlotDrop, slotAtPoint, type SlotHitTarget } from '../src/lib/stashSlots'

const cells: SlotHitTarget<'pocket1' | 'pocket2' | 'pocket3' | 'pocket4'>[] = [
  { id: 'pocket1', rect: { left: 100, top: 50, width: 80, height: 48 } },
  { id: 'pocket2', rect: { left: 188, top: 50, width: 80, height: 48 } },
  { id: 'pocket3', rect: { left: 100.25, top: 106.5, width: 80.125, height: 48.25 } },
  { id: 'pocket4', rect: { left: 188.25, top: 106.5, width: 80.125, height: 48.25 } }
]

describe('stashSlots 槽位命中：用真实外框决定松手目标', () => {
  it('命中每个槽位的中心与四个外缘，缝隙和卡片外都返回 null', () => {
    expect(slotAtPoint({ x: 140, y: 74 }, cells)).toBe('pocket1')
    expect(slotAtPoint({ x: 228, y: 74 }, cells)).toBe('pocket2')
    expect(slotAtPoint({ x: 140.3, y: 130.6 }, cells)).toBe('pocket3')
    expect(slotAtPoint({ x: 228.3, y: 130.6 }, cells)).toBe('pocket4')
    // 外缘包含在内（分数像素同样适用）。
    expect(slotAtPoint({ x: 100.25, y: 106.5 }, cells)).toBe('pocket3')
    expect(slotAtPoint({ x: 268.375, y: 154.75 }, cells)).toBe('pocket4')
    // 卡片之间的缝、两侧空白、上下空白均不吸附。
    expect(slotAtPoint({ x: 184, y: 74 }, cells)).toBeNull()
    expect(slotAtPoint({ x: 140, y: 102 }, cells)).toBeNull()
    expect(slotAtPoint({ x: 99.99, y: 74 }, cells)).toBeNull()
    expect(slotAtPoint({ x: 268.5, y: 74 }, cells)).toBeNull()
    expect(slotAtPoint({ x: 140, y: 200 }, cells)).toBeNull()
  })

  it('拖动到另一个槽位后返回新目标，移回来源槽也按命中结果返回', () => {
    expect(slotAtPoint({ x: 120, y: 60 }, cells)).toBe('pocket1')
    expect(slotAtPoint({ x: 260, y: 150 }, cells)).toBe('pocket4')
    expect(slotAtPoint({ x: 120, y: 60 }, cells)).toBe('pocket1')
  })

  it('空白/非法/负尺寸外框不参与命中；NaN 坐标取消', () => {
    expect(
      slotAtPoint(
        { x: 10, y: 10 },
        [
          { id: 'zero', rect: { left: 0, top: 0, width: 0, height: 30 } },
          { id: 'negative', rect: { left: 0, top: 0, width: 30, height: -1 } },
          { id: 'nan', rect: { left: Number.NaN, top: 0, width: 30, height: 30 } }
        ]
      )
    ).toBeNull()
    expect(slotAtPoint({ x: Number.NaN, y: 10 }, cells)).toBeNull()
    expect(slotAtPoint({ x: 10, y: Number.POSITIVE_INFINITY }, cells)).toBeNull()
    expect(slotAtPoint({ x: 10, y: 10 }, [])).toBeNull()
  })

  it('异常重叠时选面积更小的卡片，不会因顺序改变命中', () => {
    const overlapping: SlotHitTarget[] = [
      { id: 'wide', rect: { left: 0, top: 0, width: 200, height: 100 } },
      { id: 'small', rect: { left: 20, top: 20, width: 50, height: 40 } }
    ]
    expect(slotAtPoint({ x: 30, y: 30 }, overlapping)).toBe('small')
    expect(slotAtPoint({ x: 30, y: 30 }, [...overlapping].reverse())).toBe('small')
    expect(slotAtPoint({ x: 100, y: 30 }, overlapping)).toBe('wide')
  })
})

describe('stashSlots 松手决策：只把真实槽位变更交回现有命令', () => {
  it('同格、空白处或未达到拖拽阈值都取消', () => {
    expect(decideSlotDrop({ from: 'pocket1', target: 'pocket1', moved: true })).toEqual({ kind: 'cancel' })
    expect(decideSlotDrop({ from: 'pocket1', target: null, moved: true })).toEqual({ kind: 'cancel' })
    expect(decideSlotDrop({ from: 'pocket1', target: 'pocket2', moved: false })).toEqual({ kind: 'cancel' })
    expect(decideSlotDrop({ from: 'pocket1', target: '', moved: true })).toEqual({ kind: 'cancel' })
  })

  it('拖到不同槽位返回 move，空目标与占用目标的取舍仍由后端处理', () => {
    expect(decideSlotDrop({ from: 'pocket1', target: 'pocket2', moved: true })).toEqual({
      kind: 'move',
      slot: 'pocket2'
    })
    expect(decideSlotDrop({ from: 'SpecialSlot1', target: 'SpecialSlot3', moved: true })).toEqual({
      kind: 'move',
      slot: 'SpecialSlot3'
    })
  })
})
