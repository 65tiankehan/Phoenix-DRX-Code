import { describe, expect, it } from 'vitest'
import {
  clampNavScroll,
  measureNavScroll,
  navRevealDelta,
  navScrollStep,
  navScrollTarget
} from '../src/lib/navScroll'

describe('底部导航横向滚动几何', () => {
  it('入口装得下时不显示箭头，也不需要滚动', () => {
    expect(measureNavScroll(0, 820, 820)).toEqual({ overflowing: false, atStart: true, atEnd: true, max: 0 })
    expect(measureNavScroll(0, 900, 820).overflowing).toBe(false)
    expect(measureNavScroll(80, 100, 500)).toEqual({ overflowing: true, atStart: false, atEnd: false, max: 400 })
  })

  it('只有真正离开边界才改变按钮状态，并容许亚像素误差', () => {
    expect(measureNavScroll(0.4, 100, 500)).toMatchObject({ atStart: true, atEnd: false })
    expect(measureNavScroll(399.3, 100, 500)).toMatchObject({ atStart: false, atEnd: true })
    expect(measureNavScroll(400, 100, 500)).toMatchObject({ atStart: false, atEnd: true })
  })

  it('每次推进约七成视口并留一个旧入口作参照，窄视口仍有最小步进', () => {
    expect(navScrollStep(700)).toBe(504)
    expect(navScrollStep(800)).toBe(576)
    expect(navScrollStep(80)).toBe(96)
  })

  it('连续点击左右箭头在首尾夹紧，不会越界也不会跳过末端', () => {
    const width = 700
    const total = 1800
    const positions = [0]
    while (positions.at(-1)! < total - width) {
      positions.push(navScrollTarget(positions.at(-1)!, 1, width, total))
    }
    expect(positions).toEqual([0, 504, 1008, 1100])
    expect(navScrollTarget(1100, 1, width, total)).toBe(1100)
    expect(navScrollTarget(1100, -1, width, total)).toBe(596)
    expect(navScrollTarget(0, -1, width, total)).toBe(0)
    expect(navScrollTarget(9999, -1, width, total)).toBe(1100)
  })

  it('激活项在视口左/右之外时只移动到刚好露出并带边距，完整可见时不动', () => {
    expect(navRevealDelta(660, 70, 0, 700)).toBe(36)
    expect(navRevealDelta(12, 70, 100, 700)).toBe(-94)
    expect(navRevealDelta(200, 70, 100, 700)).toBe(0)
    expect(navRevealDelta(100, 70, 100, 700, 0)).toBe(0)
    expect(navRevealDelta(744, 70, 100, 700, 0)).toBe(14)
  })

  it('把露出位移应用回滚动位置时同样夹在合法范围内', () => {
    expect(clampNavScroll(-20, 700, 1800)).toBe(0)
    expect(clampNavScroll(1400, 700, 1800)).toBe(1100)
    expect(clampNavScroll(435.5, 700, 1800)).toBe(435.5)
  })
})
