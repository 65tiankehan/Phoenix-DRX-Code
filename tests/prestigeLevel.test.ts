import { describe, expect, it } from 'vitest'
import { classifyPrestigeLevel, isPrestigeDirty, stepPrestigeLevel } from '../src/lib/prestige-level'

const input = (supported: boolean, prestigeLevel: number | null, prestigeMax: number | null) => ({
  supported,
  prestigeLevel,
  prestigeMax
})

describe('档内转生等级：只有同时读到合法当前值与上限才可编辑', () => {
  it('旧版只读，不猜测也不展示未知等级', () => {
    expect(classifyPrestigeLevel(input(false, 0, 6))).toEqual({
      phase: 'unsupported',
      saved: null,
      max: null,
      editable: false
    })
  })

  it('0 与上限本身都是合法值，边界内可以编辑', () => {
    expect(classifyPrestigeLevel(input(true, 0, 6))).toEqual({ phase: 'ready', saved: 0, max: 6, editable: true })
    expect(classifyPrestigeLevel(input(true, 6, 6))).toEqual({ phase: 'ready', saved: 6, max: 6, editable: true })
    expect(classifyPrestigeLevel(input(true, 2, 1))).toEqual({ phase: 'unavailable', saved: 2, max: null, editable: false })
  })

  it.each([
    [null, 6],
    [-1, 6],
    [1.5, 6],
    [Number.NaN, 6],
    [Infinity, 6],
    [Number.MAX_SAFE_INTEGER + 1, 6]
  ])('缺失或损坏的当前值 %s 保持只读', (level, max) => {
    expect(classifyPrestigeLevel(input(true, level, max))).toEqual({
      phase: 'unavailable',
      saved: null,
      max: null,
      editable: false
    })
  })

  it('上限缺失时保留读到的当前值并明确不可调整', () => {
    expect(classifyPrestigeLevel(input(true, 2, null))).toEqual({
      phase: 'nomax',
      saved: 2,
      max: null,
      editable: false
    })
    expect(stepPrestigeLevel(2, null, 1)).toBe(2)
  })

  it.each([0, -1, 1.5, Number.NaN, Infinity])('非正整数的上限 %s 视为损坏而非无上限', (max) => {
    expect(classifyPrestigeLevel(input(true, 2, max))).toEqual({
      phase: 'unavailable',
      saved: 2,
      max: null,
      editable: false
    })
  })

  it('步进夹在 0..上限内，非法草稿不参与运算', () => {
    expect(stepPrestigeLevel(0, 6, -1)).toBe(0)
    expect(stepPrestigeLevel(6, 6, 1)).toBe(6)
    expect(stepPrestigeLevel(2, 6, 1)).toBe(3)
    expect(stepPrestigeLevel(2, 6, -1)).toBe(1)
    expect(stepPrestigeLevel(Number.NaN, 6, 1)).toBeNaN()
    expect(stepPrestigeLevel(2, null, 1)).toBe(2)
    expect(stepPrestigeLevel(2, 0, 1)).toBe(2)
  })

  it('仅可编辑且草稿确实不同才算未保存调整', () => {
    expect(isPrestigeDirty('ready', 0, 2)).toBe(true)
    expect(isPrestigeDirty('ready', 2, 2)).toBe(false)
    expect(isPrestigeDirty('nomax', 2, 3)).toBe(false)
    expect(isPrestigeDirty('unavailable', null, 2)).toBe(false)
    expect(isPrestigeDirty('ready', null, 2)).toBe(false)
    expect(isPrestigeDirty('ready', 0, Number.NaN)).toBe(false)
  })
})
