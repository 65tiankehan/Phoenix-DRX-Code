import type { PhxHealthSide, PhxHealthVital } from './ipc'

export const HEALTH_FIELDS = [
  'head',
  'chest',
  'stomach',
  'leftArm',
  'rightArm',
  'leftLeg',
  'rightLeg',
  'hydration',
  'energy'
] as const satisfies ReadonlyArray<keyof PhxHealthSide>

export type HealthField = (typeof HEALTH_FIELDS)[number]
export type HealthMetric = 'current' | 'maximum'

/** JS 可以无损表示并安全提交给后端整数字段的最大值。 */
export const HEALTH_VALUE_MAX = Number.MAX_SAFE_INTEGER

/** 数字框的原始文本：空串、NaN、±Infinity 都只是输入中间态，不写入模型。 */
export function parseHealthInput(raw: string): number | null {
  if (raw.trim() === '') return null
  const value = Number(raw)
  return Number.isFinite(value) ? value : null
}

/**
 * 健康页的编辑口径：整数、非负、不超过 JS 安全整数；只有当前值超过上限时
 * 才会抬高上限。非有限数字按空输入处理，避免它们进入待保存状态；超大数
 * 夹到安全上限，不能把界面接受的值留到提交时才让后端的整数反序列化报错。
 */
export function setHealthMetric(
  vital: PhxHealthVital,
  which: HealthMetric,
  raw: number
): boolean {
  if (!Number.isFinite(raw)) return false
  const value = Math.min(HEALTH_VALUE_MAX, Math.max(0, Math.floor(raw)))
  if (which === 'current') {
    const maximum = Math.max(vital.maximum, value)
    const changed = vital.current !== value || vital.maximum !== maximum
    vital.current = value
    vital.maximum = maximum
    return changed
  } else {
    const changed = vital.maximum !== value
    vital.maximum = value
    return changed
  }
}

export function stepHealthMetric(
  vital: PhxHealthVital,
  which: HealthMetric,
  delta: number
): boolean {
  return setHealthMetric(vital, which, vital[which] + delta)
}

/** 将一侧全部九项当前值回到各自上限；上限本身不变。 */
export function restoreHealthSide(side: PhxHealthSide): boolean {
  let changed = false
  for (const field of HEALTH_FIELDS) {
    const vital = side[field]
    if (vital.current !== vital.maximum) {
      vital.current = vital.maximum
      changed = true
    }
  }
  return changed
}
