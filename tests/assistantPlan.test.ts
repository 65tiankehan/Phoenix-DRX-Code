import { describe, expect, it } from 'vitest'
import { extractToolOps, isValidOp } from '../src/lib/assistantPlan'

function call(args: unknown) {
  return { type: 'function', function: { name: 'apply_plan', arguments: JSON.stringify(args) } }
}

describe('AI 助手计划的白名单校验', () => {
  it('接受后端可反序列化且预览卡会安全消费的全部七种操作', () => {
    const ops = [
      { kind: 'skillsAll', level: 51 },
      { kind: 'tradersMax' },
      { kind: 'questsComplete', qids: ['q1', 'q2'] },
      { kind: 'moneySet', rub: 123, eur: null, usd: 0 },
      { kind: 'clothingUnlockAll', head: 'h', voice: null },
      { kind: 'setLook', voice: 'v' },
      { kind: 'arsenalApply', setId: 'M4', weaponOnly: true }
    ]
    expect(ops.every(isValidOp)).toBe(true)
  })

  it('任务缺少 qids、数字不是安全整数或类型不符时直接拒绝', () => {
    for (const bad of [
      null,
      [],
      { kind: 'unknown' },
      { kind: 'skillsAll', level: '51' },
      { kind: 'skillsAll', level: 1.5 },
      { kind: 'skillsAll', level: Number.MAX_SAFE_INTEGER + 1 },
      { kind: 'questsComplete' },
      { kind: 'questsComplete', qids: 'q1' },
      { kind: 'questsComplete', qids: ['q1', 2] },
      { kind: 'moneySet', rub: '100' },
      { kind: 'moneySet', usd: 2.5 },
      { kind: 'setLook', head: 1 },
      { kind: 'clothingUnlockAll', voice: {} },
      { kind: 'arsenalApply', setId: 'M4' },
      { kind: 'arsenalApply', setId: 4, weaponOnly: false },
      { kind: 'arsenalApply', setId: 'M4', weaponOnly: 1 }
    ]) {
      expect(isValidOp(bad), JSON.stringify(bad)).toBe(false)
    }
  })

  it('坏 JSON、坏外层载荷单独跳过，其余工具调用中的合法操作保留顺序', () => {
    const calls = [
      null,
      { function: { arguments: '{' } },
      { function: { arguments: '"ops"' } },
      { function: { arguments: '{"ops":{}}' } },
      call({ ops: [{ kind: 'questsComplete' }, { kind: 'skillsAll', level: 12 }] }),
      call({ ops: [{ kind: 'tradersMax' }, { kind: 'moneySet', rub: 99 }, { kind: 'arsenalApply' }] }),
      { function: { arguments: JSON.stringify({ ops: [{ kind: 'setLook', head: 'h2' }] }) } }
    ]
    expect(extractToolOps(calls)).toEqual([
      { kind: 'skillsAll', level: 12 },
      { kind: 'tradersMax' },
      { kind: 'moneySet', rub: 99 },
      { kind: 'setLook', head: 'h2' }
    ])
    expect(extractToolOps(undefined)).toEqual([])
    expect(extractToolOps({ ops: [] })).toEqual([])
  })
})
