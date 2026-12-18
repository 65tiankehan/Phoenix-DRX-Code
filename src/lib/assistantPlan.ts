import type { PhxAiOp } from './ipc'

/**
 * AI 助手计划卡的白名单校验（与 src-tauri/src/assistant.rs 的 AiOp serde 形状对齐）。
 *
 * 模型输出是不可信数据：只校验 kind 不够。questsComplete 缺 qids 时预览卡会读
 * undefined.length，渲染期抛错导致整页空白；数字/布尔形状不对则会在执行时被 Rust
 * 反序列化拒绝，让整批操作失败。这里逐字段校验，不合格的操作直接丢弃。
 */

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v)
}

function isOptionalString(v: unknown): boolean {
  return v === undefined || v === null || typeof v === 'string'
}

function isOptionalInteger(v: unknown): boolean {
  return v === undefined || v === null || (typeof v === 'number' && Number.isSafeInteger(v))
}

export function isValidOp(op: unknown): op is PhxAiOp {
  if (!isRecord(op)) return false
  switch (op.kind) {
    case 'skillsAll':
      return typeof op.level === 'number' && Number.isSafeInteger(op.level)
    case 'tradersMax':
      return true
    case 'questsComplete':
      return Array.isArray(op.qids) && op.qids.every((q) => typeof q === 'string')
    case 'moneySet':
      return isOptionalInteger(op.rub) && isOptionalInteger(op.eur) && isOptionalInteger(op.usd)
    case 'clothingUnlockAll':
    case 'setLook':
      return isOptionalString(op.head) && isOptionalString(op.voice)
    case 'arsenalApply':
      return typeof op.setId === 'string' && typeof op.weaponOnly === 'boolean'
    default:
      return false
  }
}

/** 从模型返回的 tool_calls 中收集所有形状合法的操作；坏参数跳过，不影响其它调用。 */
export function extractToolOps(calls: unknown): PhxAiOp[] {
  if (!Array.isArray(calls)) return []
  const out: PhxAiOp[] = []
  for (const c of calls) {
    const fn = isRecord(c) && isRecord(c.function) ? c.function : null
    if (!fn || typeof fn.arguments !== 'string') continue
    let args: unknown
    try {
      args = JSON.parse(fn.arguments)
    } catch {
      continue
    }
    if (!isRecord(args) || !Array.isArray(args.ops)) continue
    for (const op of args.ops) {
      if (isValidOp(op)) out.push(op)
    }
  }
  return out
}
