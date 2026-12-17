import { describe, expect, it, vi } from 'vitest'
import { readFileSync } from 'node:fs'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))

import {
  isMergeError,
  isNativeMergeOperationId,
  newNativeMergeOperationId,
  parseMergeError,
  phxNativeMerge
} from '../src/lib/ipc'

/**
 * S4 合并第三小步守卫：核心写链已接 Tauri 适配层与 TypeScript IPC 类型，
 * 但尚未渲染界面。这里只钉命令注册、锁/当前档边界、字段契约和调用参数；
 * 字节级事务语义由原生日志 fixture 与 Rust 测试覆盖。
 */
describe('原生合并命令适配与 TypeScript IPC 契约（未接界面）', () => {
  const core = readFileSync('src-tauri/src/native_merge.rs', 'utf8')
  const adapter = readFileSync('src-tauri/src/native_merge_cmd.rs', 'utf8')
  const lib = readFileSync('src-tauri/src/lib.rs', 'utf8')
  const ipc = readFileSync('src/lib/ipc.ts', 'utf8')
  const home = readFileSync('src/routes/home/+page.svelte', 'utf8')
  const contract = JSON.parse(
    readFileSync('src-tauri/tests/fixtures/native-merge/ipc-contract.json', 'utf8')
  ) as Record<string, string[]>
  const commands = ['native_merge_status', 'native_merge_preview', 'native_merge_apply', 'native_merge_undo']
  const statusAdditions = [
    'recoveryRequired', 'recoveryReason', 'applyBlocked', 'undoBlocked', 'pendingUndoOperationId'
  ]
  const applyAdditions = ['operationId', 'auditPending']
  const undoAdditions = ['operationId', 'applyOperationId', 'alreadyUndone', 'auditPending']
  function withAdditions(legacy: string[], additions: string[]): string[] {
    return [...new Set([...legacy, ...additions])].sort()
  }

  function fields(name: string): string[] {
    const start = ipc.indexOf(`export interface ${name} {`)
    expect(start, `缺少接口 ${name}`).toBeGreaterThan(-1)
    const body = ipc.slice(start, ipc.indexOf('\n}', start))
    return [...body.matchAll(/^ {2}([A-Za-z][A-Za-z0-9]*):/gm)].map((m) => m[1]).sort()
  }

  function commandBody(name: string): string {
    const start = adapter.indexOf(`pub async fn ${name}(`)
    expect(start, `缺少命令 ${name}`).toBeGreaterThan(-1)
    const end = adapter.indexOf('\n}\n', start)
    expect(end).toBeGreaterThan(start)
    return adapter.slice(start, end)
  }

  it('核心保持无 Tauri 依赖，适配层四个命令都先取应用内锁再取当前选中档案', () => {
    expect(adapter.match(/#\[tauri::command\]/g) ?? []).toHaveLength(4)
    expect(core).not.toContain('#[tauri::command]')
    expect(core).not.toContain('AppHandle')
    expect(adapter).toContain('crate::native_write::lock_op()')
    expect(adapter).toContain('crate::native_write::selected_path(app, id)')
    expect(adapter).toContain('crate::native::db_root(app)')
    expect(adapter).toContain('crate::native_write::app_data(app)')
    for (const name of commands) {
      const body = commandBody(name)
      const lock = body.indexOf('let _guard = lock_op(')
      const selected = body.indexOf('selected_path(&app, &id)')
      expect(lock, `${name} 未先取锁`).toBeGreaterThan(-1)
      expect(selected, `${name} 未校验当前档`).toBeGreaterThan(lock)
    }
  })

  it('只经四个适配命令调用既有合并核心，不新增删除、拆分或裸写入口', () => {
    expect(adapter).toContain('preview_merge(')
    expect(adapter).toContain('apply_merge_transaction(')
    expect(adapter).toContain('inspect_ledger(')
    expect(adapter).toContain('undo_merge_transaction(')
    expect(adapter).not.toContain('fs::write(')
    expect(adapter).not.toContain('atomic::write_atomic')
    expect(adapter).not.toContain('backup_original')
    for (const name of commands) {
      expect(lib).toContain(`native_merge_cmd::${name}`)
      expect(ipc).toContain(`invoke('${name}'`)
    }
  })

  it('TypeScript 接口字段与 Rust 序列化契约夹具完全一致', () => {
    // 当前夹具可能尚由主代理用新 Rust 输出回填；有旧键或全套新键都接受，缺新协议字段即失败。
    expect(fields('PhxNativeMergeStatus')).toEqual(withAdditions(contract.status, statusAdditions))
    expect(fields('PhxNativeMergePreview')).toEqual([...contract.preview].sort())
    expect(fields('PhxNativeMergePreview')).toEqual(expect.arrayContaining([
      'templateFingerprint', 'planDigest'
    ]))
    expect(fields('PhxNativeMergeApplyResult')).toEqual(withAdditions(contract.apply, applyAdditions))
    expect(fields('PhxNativeMergeUndoResult')).toEqual(withAdditions(contract.undo, undoAdditions))
    expect(ipc).toContain('backupPath: string')
    expect(ipc).toContain('preview: PhxNativeMergePreview')
    expect(ipc).toContain('auditPending: boolean')
    expect(ipc).toContain('alreadyUndone: boolean')
  })

  it('封装只传契约参数，apply 原样转交写前哈希、模板指纹与计划摘要供后端复核', () => {
    const start = ipc.indexOf('export const phxNativeMerge = {')
    expect(start).toBeGreaterThan(-1)
    const wrapper = ipc.slice(start, ipc.indexOf('\n}\n', start))
    expect(wrapper).toContain("invoke('native_merge_status', { id })")
    expect(wrapper).toContain("invoke('native_merge_preview', { id, role, targetId, sourceId })")
    expect(wrapper).toContain("invoke('native_merge_apply', {")
    for (const key of [
      'id', 'role', 'targetId', 'sourceId', 'expectedBeforeSha256',
      'expectedTemplateFingerprint', 'expectedPlanDigest', 'operationId'
    ]) {
      expect(wrapper, `apply 封装缺少参数 ${key}`).toContain(key)
    }
    expect(wrapper).toContain("invoke('native_merge_undo', {")
    expect(wrapper).toContain("id, operationId: operationId ?? newNativeMergeOperationId()")
    expect(wrapper).toContain('可重试调用方必须传入并复用同一 operationId')
    expect(wrapper).not.toContain('invoke(\'native_stack_')
    expect(wrapper).not.toContain('invoke(\'native_move_')
  })

  it('apply/undo 封装为单次调用生成 UUID；显式 operationId 原样复用并转交', async () => {
    invoke.mockReset()
    invoke.mockResolvedValue({})
    const preview = {
      role: 'pmc', templateId: 'tpl', itemName: 'Synthetic', targetId: 'target',
      sourceId: 'source', field: 'upd.StackObjectsCount', maxCount: 80, moved: 30,
      targetBefore: 50, targetAfter: 80, sourceBefore: 50, sourceAfter: 20,
      beforeSha256: 'b'.repeat(64), afterSha256: 'c'.repeat(64),
      templateFingerprint: 'd'.repeat(64), planDigest: 'e'.repeat(64)
    }
    const hashes = ['b'.repeat(64), 'd'.repeat(64), 'e'.repeat(64)] as const
    await phxNativeMerge.apply('profile', 'pmc', 'target', 'source', ...hashes)
    const generated = invoke.mock.calls[0][1].operationId as string
    expect(generated).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/)
    expect(invoke).toHaveBeenCalledWith('native_merge_apply', {
      id: 'profile', role: 'pmc', targetId: 'target', sourceId: 'source',
      expectedBeforeSha256: hashes[0], expectedTemplateFingerprint: hashes[1],
      expectedPlanDigest: hashes[2], operationId: generated
    })
    expect(preview).toBeDefined()

    invoke.mockClear()
    const retryId = 'retry-apply-1'
    await phxNativeMerge.apply('profile', 'pmc', 'target', 'source', ...hashes, retryId)
    await phxNativeMerge.apply('profile', 'pmc', 'target', 'source', ...hashes, retryId)
    expect(invoke.mock.calls.map((call) => call[1].operationId)).toEqual([retryId, retryId])

    invoke.mockClear()
    await phxNativeMerge.undo('profile')
    const undoGenerated = invoke.mock.calls[0][1].operationId as string
    expect(undoGenerated).not.toBe(generated)
    expect(invoke).toHaveBeenCalledWith('native_merge_undo', {
      id: 'profile', operationId: undoGenerated
    })
    await phxNativeMerge.undo('profile', 'undo-op-1')
    await phxNativeMerge.undo('profile', 'undo-op-1')
    expect(invoke.mock.calls.slice(1).map((call) => call[1].operationId))
      .toEqual(['undo-op-1', 'undo-op-1'])
    expect(newNativeMergeOperationId()).not.toBe(generated)
  })

  it('结构化错误守卫校验 W0-W3、兼容 message 与上下文；畸形对象不冒充结构化错误', () => {
    const valid = {
      code: 'recovery_required', disposition: 'W3', stage: 'recovery', operationId: 'apply-op-1',
      message: 'native_merge:recovery_required',
      context: { role: 'pmc', targetId: 'target', observedSha256: 'f'.repeat(64) }
    }
    expect(isMergeError(valid)).toBe(true)
    expect(parseMergeError(valid)).toEqual(valid)
    // Rust MergeError 当前携带前缀；旧候选夹具可能只有裸内部码，两种都能精确回读。
    const rustPrefixed = { ...valid, code: 'native_merge:recovery_required' }
    expect(isMergeError(rustPrefixed)).toBe(true)
    expect(parseMergeError(rustPrefixed)).toEqual(rustPrefixed)
    // 未来新增的稳定码仍按 Rust 给出的 disposition 消费，不因客户端未登记而误判畸形。
    const futureCode = { ...valid, code: 'Future_Code_v2', message: 'native_merge:Future_Code_v2' }
    expect(parseMergeError(futureCode)).toEqual(futureCode)
    expect(isMergeError('native_merge:recovery_required')).toBe(false)
    expect(isNativeMergeOperationId('a'.repeat(128))).toBe(true)
    expect(isNativeMergeOperationId('.undo-1')).toBe(true)
    expect(isNativeMergeOperationId('a'.repeat(129))).toBe(false)
    expect(isNativeMergeOperationId('')).toBe(false)
    expect(isNativeMergeOperationId('bad id')).toBe(false)
    for (const bad of [
      null, [], {},
      { ...valid, disposition: 'W4' },
      { ...valid, code: 'other_code' },
      { ...valid, message: 'native_merge:other_code' },
      { ...valid, code: 'native_merge:other_code' },
      { ...valid, stage: '' },
      { ...valid, operationId: '含中文' },
      { ...valid, operationId: 'a'.repeat(129) },
      { ...valid, context: { observedSha256: 1 } },
      { ...valid, context: [] }
    ]) {
      expect(isMergeError(bad)).toBe(false)
      expect(parseMergeError(bad)).toBeNull()
    }
  })

  it('合并卡片挂载在原生实验区，使用已声明的合并命令封装', () => {
    expect(home).toContain('<PhxNativeMerge profileId={currentId} />')
    expect(ipc).toContain('phxNativeMerge')
    expect(ipc).not.toContain('nativeMergeList')
  })
})
