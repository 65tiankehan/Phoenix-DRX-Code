import { describe, expect, it } from 'vitest'
import type { PhxHealthSide } from '../src/lib/ipc'
import {
  HEALTH_FIELDS,
  HEALTH_VALUE_MAX,
  parseHealthInput,
  restoreHealthSide,
  setHealthMetric,
  stepHealthMetric
} from '../src/lib/healthModel'

function blankSide(): PhxHealthSide {
  return {
    head: { current: 0, maximum: 0 },
    chest: { current: 0, maximum: 0 },
    stomach: { current: 0, maximum: 0 },
    leftArm: { current: 0, maximum: 0 },
    rightArm: { current: 0, maximum: 0 },
    leftLeg: { current: 0, maximum: 0 },
    rightLeg: { current: 0, maximum: 0 },
    hydration: { current: 0, maximum: 0 },
    energy: { current: 0, maximum: 0 }
  }
}

describe('健康九项指标的编辑口径', () => {
  it('未完成或非有限的数字输入只算中间态，不覆盖模型', () => {
    for (const raw of ['', '   ', '-', '+', '.', '1e', 'abc']) expect(parseHealthInput(raw)).toBeNull()
    expect(parseHealthInput('Infinity')).toBeNull()
    expect(parseHealthInput('0')).toBe(0)
    expect(parseHealthInput(' 42.9 ')).toBe(42.9)
    expect(parseHealthInput('-3')).toBe(-3)
  })

  it('写入当前值会夹到安全非负整数，超上限才抬上限，重复写入不标脏', () => {
    const vital = { current: 15, maximum: 35 }
    expect(setHealthMetric(vital, 'current', 20.9)).toBe(true)
    expect(vital).toEqual({ current: 20, maximum: 35 })
    expect(setHealthMetric(vital, 'current', 20.1)).toBe(false)
    expect(setHealthMetric(vital, 'current', 40)).toBe(true)
    expect(vital).toEqual({ current: 40, maximum: 40 })
    expect(setHealthMetric(vital, 'current', -8)).toBe(true)
    expect(vital).toEqual({ current: 0, maximum: 40 })
    expect(setHealthMetric(vital, 'current', Infinity)).toBe(false)
    expect(setHealthMetric(vital, 'current', NaN)).toBe(false)
    expect(vital).toEqual({ current: 0, maximum: 40 })
  })

  it('上限可单独下调，不反向改当前值；非有限数不污染上限', () => {
    const vital = { current: 32, maximum: 40 }
    expect(setHealthMetric(vital, 'maximum', 30)).toBe(true)
    expect(vital).toEqual({ current: 32, maximum: 30 })
    expect(setHealthMetric(vital, 'maximum', 0)).toBe(true)
    expect(vital).toEqual({ current: 32, maximum: 0 })
    expect(setHealthMetric(vital, 'maximum', Infinity)).toBe(false)
    expect(setHealthMetric(vital, 'maximum', NaN)).toBe(false)
    expect(vital.maximum).toBe(0)
  })

  it('极大输入在界面边界夹住，不把超出后端的数送进待保存状态', () => {
    const vital = { current: 1, maximum: 1 }
    expect(setHealthMetric(vital, 'current', Number.MAX_VALUE)).toBe(true)
    expect(vital).toEqual({ current: HEALTH_VALUE_MAX, maximum: HEALTH_VALUE_MAX })
    expect(setHealthMetric(vital, 'current', HEALTH_VALUE_MAX + 1000)).toBe(false)
    expect(setHealthMetric(vital, 'maximum', Number.MIN_SAFE_INTEGER)).toBe(true)
    expect(vital.maximum).toBe(0)
  })

  it('步进基于原值加减，不跳过中间数；回满只改有差异的当前值', () => {
    const vital = { current: 99, maximum: 100 }
    expect(stepHealthMetric(vital, 'current', 1)).toBe(true)
    expect(vital.current).toBe(100)
    expect(stepHealthMetric(vital, 'current', 1)).toBe(true)
    expect(vital).toEqual({ current: 101, maximum: 101 })

    const side = blankSide()
    expect(restoreHealthSide(side)).toBe(false)
    side.head.maximum = 35
    side.energy = { current: 10, maximum: 100 }
    side.hydration = { current: 55, maximum: 100 }
    expect(HEALTH_FIELDS).toHaveLength(9)
    expect(restoreHealthSide(side)).toBe(true)
    for (const field of HEALTH_FIELDS) {
      expect(side[field].current).toBe(side[field].maximum)
    }
    expect(side.head).toEqual({ current: 35, maximum: 35 })
    expect(side.energy).toEqual({ current: 100, maximum: 100 })
    expect(side.hydration).toEqual({ current: 100, maximum: 100 })
    expect(side.chest).toEqual({ current: 0, maximum: 0 })
    expect(restoreHealthSide(side)).toBe(false)
  })
})
