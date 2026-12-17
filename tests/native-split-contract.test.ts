import { describe, expect, it, vi } from 'vitest'
import { readFileSync } from 'node:fs'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))

import {
  isNativeSplitOperationId,
  newNativeSplitOperationId,
  parseSplitError,
  phxNativeSplit
} from '../src/lib/ipc'

describe('原生拆叠命令适配与 TypeScript IPC 契约', () => {
  const adapter = readFileSync('src-tauri/src/native_split_cmd.rs', 'utf8')
  const lib = readFileSync('src-tauri/src/lib.rs', 'utf8')
  const ipc = readFileSync('src/lib/ipc.ts', 'utf8')
  const home = readFileSync('src/routes/home/+page.svelte', 'utf8')
  const contract = JSON.parse(
    readFileSync('src-tauri/tests/fixtures/native-split/ipc-contract.json', 'utf8')
  ) as Record<string, string[]>
  const commands = ['native_split_status', 'native_split_preview', 'native_split_apply', 'native_split_undo']

  function fields(name: string): string[] {
    const start = ipc.indexOf(`export interface ${name} {`)
    expect(start, `缺少接口 ${name}`).toBeGreaterThan(-1)
    const body = ipc.slice(start, ipc.indexOf('\n}', start))
    return [...body.matchAll(/^ {2}([A-Za-z][A-Za-z0-9]*)\??:/gm)].map((m) => m[1]).sort()
  }
  const sorted = (name: string): string[] => [...contract[name]].sort()

  it('四个 Rust 命令均注册且封装只调用拆叠专属命令', async () => {
    expect(adapter.match(/#\[tauri::command\]/g) ?? []).toHaveLength(4)
    for (const command of commands) {
      expect(lib, command).toContain(`native_split_cmd::${command}`)
      expect(ipc, command).toContain(`invoke('${command}'`)
    }
    const start = ipc.indexOf('export const phxNativeSplit = {')
    const end = ipc.indexOf('\n}\n', start)
    expect(start).toBeGreaterThan(-1)
    const wrapper = ipc.slice(start, end)
    expect(wrapper).not.toContain('native_merge_')
    expect(wrapper).not.toContain('native_stack_')
    expect(wrapper).not.toContain('native_move_')
  })

  it('TS 各接口字段与 Rust 序列化夹具逐一相等', () => {
    expect(fields('PhxNativeSplitStatus')).toEqual(sorted('status'))
    expect(fields('PhxNativeSplitPlan')).toEqual(sorted('preview'))
    expect(fields('PhxNativeSplitApplyResult')).toEqual(sorted('apply'))
    expect(fields('PhxNativeSplitUndoResult')).toEqual(sorted('undo'))
    expect(fields('SplitError')).toEqual(sorted('error'))
    expect(fields('SplitErrorContext')).toEqual(sorted('errorContext'))
    expect(fields('SplitErrorContext')).toEqual(expect.arrayContaining([
      'expectedTemplateFingerprint', 'expectedPlanDigest', 'sourceId', 'newId'
    ]))
  })

  it('preview/apply/undo 传参精确对应 Rust 字段，幂等 ID 可复用', async () => {
    invoke.mockReset()
    invoke.mockResolvedValue({})
    const id = 'a'.repeat(24)
    const hashes = ['b'.repeat(64), 'c'.repeat(64), 'd'.repeat(64)] as const
    await phxNativeSplit.preview('profile', 'pmc', 'source', 20)
    expect(invoke).toHaveBeenLastCalledWith('native_split_preview', {
      id: 'profile', role: 'pmc', sourceId: 'source', newCount: 20
    })
    await phxNativeSplit.apply('profile', 'pmc', 'source', id, 20, ...hashes)
    const generated = invoke.mock.calls.at(-1)![1].operationId as string
    expect(generated).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/)
    expect(invoke).toHaveBeenLastCalledWith('native_split_apply', {
      id: 'profile', role: 'pmc', sourceId: 'source', newId: id, newCount: 20,
      expectedBeforeSha256: hashes[0], expectedTemplateFingerprint: hashes[1],
      expectedPlanDigest: hashes[2], operationId: generated
    })
    await phxNativeSplit.apply('profile', 'pmc', 'source', id, 20, ...hashes, 'retry-1')
    await phxNativeSplit.apply('profile', 'pmc', 'source', id, 20, ...hashes, 'retry-1')
    expect(invoke.mock.calls.slice(-2).map((call) => call[1].operationId)).toEqual(['retry-1', 'retry-1'])

    await phxNativeSplit.undo('profile', 'undo-1', hashes[1])
    await phxNativeSplit.undo('profile', 'undo-1', hashes[1])
    expect(invoke).toHaveBeenCalledWith('native_split_undo', {
      id: 'profile', operationId: 'undo-1', expectedAfterSha256: hashes[1]
    })
    await phxNativeSplit.undo('profile')
    const generatedUndo = invoke.mock.calls.at(-1)![1].operationId as string
    expect(generatedUndo).not.toBe(generated)
    expect(isNativeSplitOperationId(generatedUndo)).toBe(true)
    expect(newNativeSplitOperationId()).not.toBe(generatedUndo)
  })

  it('结构化错误兼容 native_split 与 native_split_txn 消息，并拒绝畸形/错配', () => {
    const base = {
      code: 'write_outcome_unknown', disposition: 'W3', stage: 'apply', operationId: 'apply-1',
      message: 'native_split:write_outcome_unknown',
      context: { role: 'pmc', sourceId: 'source', newId: 'a'.repeat(24), field: 'upd.StackObjectsCount' }
    }
    expect(parseSplitError(base)).toEqual(base)
    const prefixed = { ...base, code: 'native_split:write_outcome_unknown' }
    expect(parseSplitError(prefixed)).toEqual(prefixed)
    const txn = { ...base, message: 'native_split:outer: native_split_txn:write_outcome_unknown', disposition: 'W0' }
    expect(parseSplitError(txn)).toEqual(txn)
    const future = { ...base, code: 'Future_Split_v2', message: 'native_split:Future_Split_v2' }
    expect(parseSplitError(future)).toEqual(future)
    for (const bad of [
      null, [], {}, 'native_split:profile_unreadable',
      { ...base, disposition: 'W4' },
      { ...base, code: 'other' },
      { ...base, code: 'native_split:other' },
      { ...base, message: 'native_split_txn:other' },
      { ...base, stage: '' },
      { ...base, operationId: 'bad id' },
      { ...base, context: [] },
      { ...base, context: { observedSha256: 1 } }
    ]) expect(parseSplitError(bad), JSON.stringify(bad)).toBeNull()
  })

  it('最小拆叠卡片已挂入原生实验区并独立消费后端命令', () => {
    expect(home).toContain('<PhxNativeSplit profileId={currentId} />')
    expect(home).toContain('import PhxNativeSplit')
    expect(readFileSync('src/lib/components/PhxNativeSplit.svelte', 'utf8'))
      .toContain('phxNativeSplit.status')
  })
})
