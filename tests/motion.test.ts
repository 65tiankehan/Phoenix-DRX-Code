import { describe, expect, it } from 'vitest'
import { springOut } from '../src/lib/motion'

// 侧抽屉的「弹一下」是承诺，不是装饰：曲线一旦被换成普通 ease，这条会红。
describe('springOut（侧抽屉入场曲线）', () => {
  it('两端锚定：0 处为 0，1 处为 1', () => {
    expect(springOut(0)).toBe(0)
    expect(springOut(1)).toBe(1)
  })

  it('中途只过冲一次，峰值约 1.1（看得见回弹，但不至于像卡通弹簧）', () => {
    let peak = 0
    for (let t = 0; t <= 1; t += 0.002) peak = Math.max(peak, springOut(t))
    expect(peak).toBeGreaterThan(1.05)
    expect(peak).toBeLessThan(1.15)
  })

  it('越界输入不炸：负值归 0，超 1 归 1', () => {
    expect(springOut(-0.5)).toBe(0)
    expect(springOut(2)).toBe(1)
  })
})
