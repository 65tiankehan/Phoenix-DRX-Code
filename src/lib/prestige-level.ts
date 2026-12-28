/**
 * 「档内转生等级」的纯规则。这里不猜服务器的默认值：
 * 缺失、损坏、越界值与旧版本一样保持只读，只有后端同时读到当前值和有效上限才可编辑。
 */
export type PrestigeLevelPhase = 'unsupported' | 'unavailable' | 'nomax' | 'ready'

export interface PrestigeLevelCapability {
  phase: PrestigeLevelPhase
  /** 只返回经校验的非负安全整数，否则为 null。 */
  saved: number | null
  /** 只有 ready 时给出有效上限；其它状态一律 null。 */
  max: number | null
  editable: boolean
}

function isLevel(value: number | null): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
}

function isMax(value: number | null): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0
}

export function classifyPrestigeLevel(input: {
  supported: boolean
  prestigeLevel: number | null
  prestigeMax: number | null
}): PrestigeLevelCapability {
  if (!input.supported) return { phase: 'unsupported', saved: null, max: null, editable: false }

  const { prestigeLevel: level, prestigeMax: max } = input
  if (!isLevel(level)) return { phase: 'unavailable', saved: null, max: null, editable: false }
  if (max !== null && !isMax(max)) return { phase: 'unavailable', saved: level, max: null, editable: false }
  if (!isMax(max)) return { phase: 'nomax', saved: level, max: null, editable: false }
  if (level > max) return { phase: 'unavailable', saved: level, max: null, editable: false }
  return { phase: 'ready', saved: level, max, editable: true }
}

/** 加一档或减一档，始终留在 0..max；非编辑态原样返回。 */
export function stepPrestigeLevel(draft: number, max: number | null, delta: -1 | 1): number {
  if (!isLevel(draft) || !isMax(max)) return draft
  return Math.min(max, Math.max(0, draft + delta))
}

export function isPrestigeDirty(phase: PrestigeLevelPhase, saved: number | null, draft: number): boolean {
  return phase === 'ready' && saved !== null && Number.isSafeInteger(draft) && draft !== saved
}
