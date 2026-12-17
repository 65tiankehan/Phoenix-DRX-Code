import { describe, expect, it, vi } from 'vitest'
import { NativeSplitCardController, splitCandidatesLastWins } from '../src/lib/nativeSplitCard'
import { canApplySplit, canPreviewSplit, canUndoSplit } from '../src/lib/nativeSplitState'
import type {
  PhxNativeSplitApplyResult, PhxNativeSplitPlan, PhxNativeSplitStatus,
  PhxNativeSplitUndoResult, PhxNativeStackCandidate
} from '../src/lib/ipc'

const before = 'a'.repeat(64), after = 'c'.repeat(64), restored = 'b'.repeat(64)
const fingerprint = 'd'.repeat(64), digest = 'e'.repeat(64)
const sourceId = '1'.repeat(24), newId = 'f'.repeat(24), undoId = 'undo-0001'
const status: PhxNativeSplitStatus = {
  profileSha256: before, field: 'upd.StackObjectsCount', undoAvailable: false,
  recoveryRequired: false, recoveryReason: null, applyBlocked: false,
  undoBlocked: false, pendingUndoOperationId: null
}
const plan: PhxNativeSplitPlan = {
  rule: 'native_split_v1', role: 'pmc', templateId: '54527a984bdc2d4e668b4567',
  itemName: '5.56x45毫米 M855', sourceId, newId, field: 'upd.StackObjectsCount',
  maxCount: 120, sourceBefore: 100, sourceAfter: 80, newCount: 20,
  sourceX: 4, sourceY: 0, destinationX: 0, destinationY: 1, destinationR: 0,
  beforeSha256: before, templateFingerprint: fingerprint, planDigest: digest
}
const applied: PhxNativeSplitApplyResult = {
  alreadyApplied: false, auditPending: false, operationId: 'captured', backupPath: 'C:/fixture/backup.json',
  beforeSha256: before, afterSha256: after, planDigest: digest,
  sourceBefore: 100, sourceAfter: 80, newCount: 20, newId
}
const undone: PhxNativeSplitUndoResult = {
  alreadyUndone: false, auditPending: false, operationId: undoId,
  applyOperationId: 'apply-0001', restoredSha256: restored
}
const c1: PhxNativeStackCandidate = {
  role: 'pmc', itemId: sourceId, templateId: plan.templateId,
  itemName: plan.itemName, count: 100, maxCount: 120
}
const c2: PhxNativeStackCandidate = { ...c1, count: 90 }
const inventory = {
  profileSha256: before, field: plan.field, rule: 'native_stack_v1', countCap: 80,
  candidates: [c1, c2], undoAvailable: false
}
const deferred = <T>() => {
  let resolve!: (value: T) => void, reject!: (reason?: unknown) => void
  const promise = new Promise<T>((ok, fail) => { resolve = ok; reject = fail })
  return { promise, resolve, reject }
}

function gateway() {
  return {
    status: vi.fn(async (_id: string): Promise<PhxNativeSplitStatus> => { void _id; return status }),
    preview: vi.fn(async (
      _id: string, _role: string, _sourceId: string, _newCount: number
    ): Promise<PhxNativeSplitPlan> => { void [_id, _role, _sourceId, _newCount]; return plan }),
    apply: vi.fn(async (
      _id: string, _role: string, _sourceId: string, _newId: string, _newCount: number,
      _before: string, _fingerprint: string, _digest: string, _operationId: string
    ): Promise<PhxNativeSplitApplyResult> => {
      void [_id, _role, _sourceId, _newId, _newCount, _before, _fingerprint, _digest, _operationId]
      return applied
    }),
    undo: vi.fn(async (
      _id: string, _operationId: string, _after: string
    ): Promise<PhxNativeSplitUndoResult> => { void [_id, _operationId, _after]; return undone }),
    listStacks: vi.fn(async (_id: string) => { void _id; return inventory })
  }
}

describe('拆叠无 DOM 控制器与真实回执驱动', () => {
  it('候选按角色与模板后胜去重，数量归一化，预览/确认/撤回传参精确且写后刷新', async () => {
    const g = gateway()
    const ctrl = new NativeSplitCardController(g, 'profile')
    const seen: number[] = []
    const off = ctrl.subscribe(() => seen.push(seen.length))
    await ctrl.open('profile')
    expect(g.status).toHaveBeenCalledWith('profile')
    expect(g.listStacks).toHaveBeenCalledWith('profile')
    expect(ctrl.snapshot().candidates).toEqual([c2])
    expect(splitCandidatesLastWins([c1, c2, { ...c2, role: 'scav', count: 99 }]))
      .toEqual([c2, { ...c2, role: 'scav', count: 99 }])
    const s0 = ctrl.snapshot().split
    expect(canPreviewSplit(s0)).toBe(false)
    ctrl.selectSource(c1)
    expect(ctrl.snapshot().split.draft).toEqual({ role: 'pmc', sourceId, newCount: 0 })
    ctrl.setNewCount(20.5)
    expect(ctrl.snapshot().split.draft.newCount).toBe(0)
    ctrl.setNewCount(Number.MAX_SAFE_INTEGER + 1)
    expect(ctrl.snapshot().split.draft.newCount).toBe(0)
    ctrl.setNewCount(20)
    expect(canPreviewSplit(ctrl.snapshot().split)).toBe(true)
    expect(canApplySplit(ctrl.snapshot().split)).toBe(false)
    await expect(ctrl.preview()).resolves.toBe(true)
    expect(g.preview).toHaveBeenCalledWith('profile', 'pmc', sourceId, 20)
    expect(ctrl.snapshot().split.preview?.value).toEqual(plan)
    expect(canApplySplit(ctrl.snapshot().split)).toBe(true)

    await expect(ctrl.confirmApply(false)).resolves.toBe(false)
    expect(g.apply).not.toHaveBeenCalled()
    g.apply.mockImplementation(async (...args) => {
      expect(args.slice(0, 8)).toEqual([
        'profile', 'pmc', sourceId, newId, 20, before, fingerprint, digest
      ])
      expect(args[8]).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/)
      applied.operationId = args[8]
      g.status.mockResolvedValue({
        ...status, profileSha256: after, undoAvailable: true, pendingUndoOperationId: undoId
      })
      return { ...applied }
    })
    await expect(ctrl.confirmApply(true)).resolves.toBe(true)
    expect(g.status).toHaveBeenCalledTimes(2)
    expect(g.listStacks).toHaveBeenCalledTimes(2)
    const afterApply = ctrl.snapshot().split
    expect(afterApply.applied).toMatchObject({ operationId: expect.any(String), afterSha256: after, newId })
    expect(afterApply.profileSha256).toBe(after)
    expect(afterApply.pendingUndoOperationId).toBe(undoId)
    expect(afterApply.refreshRequired).toBe(false)
    expect(canUndoSplit(afterApply)).toBe(true)
    expect(canApplySplit(afterApply)).toBe(false)

    await expect(ctrl.confirmUndo(false)).resolves.toBe(false)
    expect(g.undo).not.toHaveBeenCalled()
    g.undo.mockImplementation(async (...args) => {
      expect(args).toEqual(['profile', undoId, after])
      g.status.mockResolvedValue({ ...status, profileSha256: restored })
      return { ...undone }
    })
    await expect(ctrl.confirmUndo(true)).resolves.toBe(true)
    expect(g.status).toHaveBeenCalledTimes(3)
    expect(ctrl.snapshot().split.undone).toEqual(undone)
    expect(ctrl.snapshot().split.profileSha256).toBe(restored)
    expect(seen.length).toBeGreaterThan(5)
    off()
    const count = seen.length
    ctrl.clearSelection()
    expect(seen).toHaveLength(count)
    ctrl.dispose()
  })

  it('改草稿取消在途预览，迟到真实计划不能重新打开确认入口', async () => {
    const g = gateway()
    const ctrl = new NativeSplitCardController(g, 'profile')
    await ctrl.open('profile')
    ctrl.selectSource(c1)
    ctrl.setNewCount(20)
    const pending = deferred<PhxNativeSplitPlan>()
    g.preview.mockReturnValueOnce(pending.promise)
    const p = ctrl.preview()
    expect(ctrl.snapshot().split.pending?.operation).toBe('preview')
    ctrl.setNewCount(19)
    expect(ctrl.snapshot().split.pending).toBeNull()
    pending.resolve({ ...plan, newCount: 20 })
    await expect(p).resolves.toBe(false)
    expect(ctrl.snapshot().split.preview).toBeNull()
    expect(canApplySplit(ctrl.snapshot().split)).toBe(false)
    expect(g.apply).not.toHaveBeenCalled()
    ctrl.dispose()
  })

  it('读取失败清空候选并显示失败态，迟到回包不覆盖成功读取', async () => {
    const g = gateway()
    const ctrl = new NativeSplitCardController(g, 'profile')
    const first = deferred<typeof inventory>(), second = deferred<typeof inventory>()
    g.listStacks.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise)
    const a = ctrl.refreshCandidates()
    const b = ctrl.refreshCandidates()
    expect(ctrl.snapshot().candidatesLoad).toBe('loading')
    second.resolve({ ...inventory, candidates: [c2] })
    await b
    first.resolve({ ...inventory, candidates: [c1] })
    await a
    expect(ctrl.snapshot().candidates).toEqual([c2])
    expect(ctrl.snapshot().candidatesLoad).toBe('ready')
    g.listStacks.mockRejectedValueOnce(new Error('native_stack:read_failed'))
    await ctrl.refreshCandidates()
    expect(ctrl.snapshot().candidates).toEqual([])
    expect(ctrl.snapshot().candidatesLoad).toBe('failed')
    ctrl.dispose()
  })
})
