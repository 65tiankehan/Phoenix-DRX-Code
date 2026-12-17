import { describe, expect, it } from 'vitest'
import type {
  PhxNativeSplitApplyResult, PhxNativeSplitPlan, PhxNativeSplitStatus, PhxNativeSplitUndoResult
} from '../src/lib/ipc'
import {
  beginSplitApply, beginSplitPreview, beginSplitStatus, beginSplitUndo,
  canApplySplit, canEditSplitDraft, canPreviewSplit, canUndoSplit,
  classifySplitError, editSplitDraft, initialSplitState,
  settleSplitApply, settleSplitPreview, settleSplitStatus, settleSplitUndo,
  switchSplitProfile, type SplitRequest, type SplitState
} from '../src/lib/nativeSplitState'
import { splitErrorKey } from '../src/lib/nativeSplitCard'

const before = 'a'.repeat(64), after = 'c'.repeat(64), restored = 'b'.repeat(64)
const fingerprint = 'd'.repeat(64), digest = 'e'.repeat(64)
const sourceId = '1'.repeat(24), newId = 'f'.repeat(24), applyId = 'apply-0001', undoId = 'undo-0001'
const readyStatus: PhxNativeSplitStatus = {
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
  alreadyApplied: false, auditPending: false, operationId: applyId, backupPath: 'C:/fixture/backup.json',
  beforeSha256: before, afterSha256: after, planDigest: digest,
  sourceBefore: 100, sourceAfter: 80, newCount: 20, newId
}
const undone: PhxNativeSplitUndoResult = {
  alreadyUndone: false, auditPending: false, operationId: undoId,
  applyOperationId: applyId, restoredSha256: restored
}

function ready(state = initialSplitState('profile')): SplitState {
  const t = beginSplitStatus(state)
  expect(t.request).not.toBeNull()
  return settleSplitStatus(t.state, t.request!, { ok: true, value: readyStatus })
}
function draft(state: SplitState, newCount = 20): SplitState {
  return editSplitDraft(state, { role: 'pmc', sourceId, newCount })
}
function shown(state: SplitState, value: Partial<PhxNativeSplitPlan> = {}): SplitState {
  const t = beginSplitPreview(state)
  expect(t.request).not.toBeNull()
  return settleSplitPreview(t.state, t.request!, { ok: true, value: { ...plan, ...value } })
}
function issueApply(state: SplitState, confirmed = true): { state: SplitState; request: SplitRequest } {
  const t = beginSplitApply(state, confirmed, applyId)
  expect(t.request).not.toBeNull()
  return { state: t.state, request: t.request! }
}
function issuedUndo(state: SplitState, confirmed = true, operationId = undoId) {
  const t = beginSplitUndo(state, confirmed, operationId)
  expect(t.request).not.toBeNull()
  return { state: t.state, request: t.request! }
}
function err(code: string, disposition: 'W0' | 'W1' | 'W2' | 'W3' = 'W0') {
  return { code: `native_split:${code}`, disposition, stage: 'apply', message: `native_split:${code}` }
}

describe('拆叠纯状态：读取与预览', () => {
  it('初始需要刷新；成功 status 后才可预览；来源与数量严格校验', () => {
    const initial = initialSplitState('profile')
    expect(initial.refreshRequired).toBe(true)
    expect(canPreviewSplit(draft(initial))).toBe(false)
    const state = ready()
    expect(state.refreshRequired).toBe(false)
    expect(canEditSplitDraft(state)).toBe(true)
    expect(canPreviewSplit(state)).toBe(false)
    for (const bad of [0, -1, 1.5, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1]) {
      expect(canPreviewSplit(draft(state, bad))).toBe(false)
    }
    const withDraft = draft(state)
    expect(canPreviewSplit(withDraft)).toBe(true)
    expect(state.profileSha256).toBe(before)
  })

  it('预览只接受同档案、同草稿、算术守恒且目标不同的合法计划', () => {
    const state = draft(ready())
    for (const change of [
      { sourceAfter: 79 }, { newCount: 0 }, { sourceBefore: 81 }, { maxCount: 1 },
      { destinationX: 4, destinationY: 0 }, { destinationR: 90 }, { newId: sourceId },
      { beforeSha256: restored }, { planDigest: 'bad' }
    ]) {
      const t = beginSplitPreview(state)
      const rejected = settleSplitPreview(t.state, t.request!, { ok: true, value: { ...plan, ...change } })
      expect(rejected.preview, JSON.stringify(change)).toBeNull()
      expect(rejected.writeLocked).toBe(false)
      expect(rejected.refreshRequired).toBe(true)
    }
    expect(shown(state).preview?.value).toEqual(plan)
  })

  it('草稿变化立即取消展示与在途预览；迟到预览回包不得复活', () => {
    const state = shown(draft(ready()))
    expect(canApplySplit(state)).toBe(true)
    const changed = editSplitDraft(state, { newCount: 19 })
    expect(changed.preview).toBeNull()
    expect(canApplySplit(changed)).toBe(false)

    const base = draft(ready())
    const t = beginSplitPreview(base)
    expect(t.request).not.toBeNull()
    const during = t.state
    expect(canApplySplit(during)).toBe(false) // 在途只剩待决请求，绝无双发确认入口
    const next = editSplitDraft(during, { sourceId: '2'.repeat(24) })
    expect(next.pending).toBeNull()
    expect(settleSplitPreview(next, t.request!, { ok: true, value: plan })).toBe(next)
  })

  it('预览读取失败只要求刷新，不锁闭写入口', () => {
    const t = beginSplitPreview(draft(ready()))
    const failed = settleSplitPreview(t.state, t.request!, { ok: false, error: 'native_split:database_unavailable' })
    expect(failed.error?.policy).toBe('read')
    expect(failed.writeLocked).toBe(false)
    expect(failed.refreshRequired).toBe(true)
    expect(canApplySplit(ready(failed))).toBe(false)
  })
})

describe('拆叠纯状态：确认、幂等与撤回', () => {
  it('确认是执行前置；同一确认重试复用 apply OperationId，成功回执绑定全部关键字段', () => {
    const shownState = shown(draft(ready()))
    const unconfirmed = beginSplitApply(shownState, false, applyId)
    expect(unconfirmed.request).toBeNull()
    expect(unconfirmed.state).toBe(shownState)
    const first = issueApply(shownState)
    expect(first.request.operationId).toBe(applyId)
    expect(first.request.preview).toEqual(plan)
    // 请求在途时另一个请求（即使同身份）无法并行发出
    expect(beginSplitApply(first.state, true, applyId).request).toBeNull()
    const done = settleSplitApply(first.state, first.request, { ok: true, value: applied })
    expect(done.pending).toBeNull()
    expect(done.profileSha256).toBe(after)
    expect(done.applied).toEqual(applied)
    expect(done.preview).toBeNull()
    expect(done.undoAvailable).toBe(false)
    expect(done.refreshRequired).toBe(true)
    expect(canUndoSplit(done)).toBe(false)
    expect(done.error).toBeNull()
  })

  it('回执错配或新 ID 改变视作结果不明，W3 锁闭；W0 拒绝与 W1 回滚不锁闭', () => {
    for (const tampered of [
      { ...applied, operationId: 'other-op-1' }, { ...applied, newId: '9'.repeat(24) },
      { ...applied, newCount: 19 }, { ...applied, sourceAfter: 81 }, { ...applied, planDigest: '1'.repeat(64) },
      { ...applied, afterSha256: before }, { ...applied, alreadyApplied: 'yes' }
    ]) {
      const t = issueApply(shown(draft(ready())))
      const bad = settleSplitApply(t.state, t.request, { ok: true, value: tampered as never })
      expect(bad.error?.policy).toBe('critical')
      expect(bad.writeLocked).toBe(true)
      expect(bad.pending).toBeNull()
      expect(bad.profileSha256).toBe(before)
      expect(canPreviewSplit(bad)).toBe(false)
      expect(canUndoSplit(bad)).toBe(false)
    }
    const t0 = issueApply(shown(draft(ready())))
    const refused = settleSplitApply(t0.state, t0.request, { ok: false, error: err('busy', 'W0') })
    expect(refused.error?.policy).toBe('refused')
    expect(refused.writeLocked).toBe(false)
    expect(canPreviewSplit(ready(refused))).toBe(true)
    const t1 = issueApply(shown(draft(ready())))
    const rolled = settleSplitApply(t1.state, t1.request, { ok: false, error: err('write_rolled_back', 'W1') })
    expect(rolled.error?.policy).toBe('rolled_back')
    expect(rolled.writeLocked).toBe(false)
    expect(canPreviewSplit(rolled)).toBe(false) // 必须先用 status 重新核对
  })

  it('旧字符串只把明确结果不明码判为 critical；畸形结构化错误从保守处置', () => {
    expect(classifySplitError('apply', 'native_split:write_outcome_unknown').policy).toBe('critical')
    expect(classifySplitError('apply', 'native_split_txn:rollback_failed').policy).toBe('critical')
    expect(classifySplitError('apply', 'native_split:stale_preview').policy).toBe('refused')
    expect(classifySplitError('undo', 'native_split:undo_conflict').policy).toBe('conflict')
    expect(classifySplitError('apply', { code: 'native_split:busy', disposition: 'W9' }).policy).toBe('critical')
    expect(classifySplitError('apply', err('write_rolled_back', 'W1')).policy).toBe('rolled_back')
    expect(classifySplitError('apply', err('write_outcome_unknown', 'W3')).policy).toBe('critical')
    expect(splitErrorKey(classifySplitError('apply', err('backup_action_failed', 'W0')))).toBe('native.split.err.backup')
    expect(splitErrorKey(classifySplitError('apply', err('write_outcome_unknown', 'W3')))).toBe('native.split.err.critical')
  })

  it('撤回沿用 status 待续操作 ID 并绑定当前写后哈希，成功后才清撤回点', () => {
    const a = issueApply(shown(draft(ready())))
    const done = settleSplitApply(a.state, a.request, { ok: true, value: applied })
    const checked = ready({ ...done, profileSha256: null })
    const pendingStatus: PhxNativeSplitStatus = {
      ...readyStatus, profileSha256: after, undoAvailable: true, pendingUndoOperationId: undoId
    }
    const s = beginSplitStatus(done)
    const withUndo = settleSplitStatus(s.state, s.request!, { ok: true, value: pendingStatus })
    expect(withUndo.profileSha256).toBe(after)
    expect(withUndo.pendingUndoOperationId).toBe(undoId)
    expect(canUndoSplit(withUndo)).toBe(true)
    expect(beginSplitUndo(withUndo, false).request).toBeNull()
    expect(beginSplitUndo(withUndo, true, 'another-undo').request).toBeNull()

    const u = issuedUndo(withUndo)
    expect(u.request.operationId).toBe(undoId)
    expect(u.request.expectedAfterSha256).toBe(after)
    expect(beginSplitUndo(u.state, true).request).toBeNull()
    const back = settleSplitUndo(u.state, u.request, { ok: true, value: undone })
    expect(back.profileSha256).toBe(restored)
    expect(back.undone).toEqual(undone)
    expect(back.applied).toBeNull()
    expect(back.pending).toBeNull()
    expect(back.undoAvailable).toBe(false)
    expect(back.refreshRequired).toBe(true)
    expect(canUndoSplit(back)).toBe(false)
    expect(checked.profileSha256).toBe(before)
  })

  it('撤回回执错配或恢复成写后原字节均被拒绝并锁闭', () => {
    const done = settleSplitApply(...(() => {
      const t = issueApply(shown(draft(ready())))
      return [t.state, t.request, { ok: true, value: applied }] as const
    })())
    const pendingStatus: PhxNativeSplitStatus = {
      ...readyStatus, profileSha256: after, undoAvailable: true, pendingUndoOperationId: undoId
    }
    const s = beginSplitStatus(done)
    const readyToUndo = settleSplitStatus(s.state, s.request!, { ok: true, value: pendingStatus })
    for (const tampered of [
      { ...undone, operationId: 'other-undo' }, { ...undone, restoredSha256: after },
      { ...undone, applyOperationId: 'bad id' }, { ...undone, alreadyUndone: 1 }
    ]) {
      const u = issuedUndo(readyToUndo)
      const rejected = settleSplitUndo(u.state, u.request, { ok: true, value: tampered as never })
      expect(rejected.error?.policy, JSON.stringify(tampered)).toBe('critical')
      expect(rejected.writeLocked, JSON.stringify(tampered)).toBe(true)
      expect(rejected.undone).toBeNull()
      expect(canUndoSplit(ready({ ...rejected, refreshRequired: true }))).toBe(false)
    }
  })

  it('档案切换后旧档案在途回执被忽略，不污染新档案状态', () => {
    const t = issueApply(shown(draft(ready())))
    const other = switchSplitProfile(t.state, 'other')
    expect(other.pending).toBeNull()
    expect(settleSplitApply(other, t.request, { ok: true, value: applied })).toBe(other)
    expect(other.profileSha256).toBeNull()
    expect(other.applied).toBeNull()
    expect(other.writeLocked).toBe(false)
  })

  it('独立档案临界锁闭不串档，切换回来仍须保留锁', () => {
    const t = issueApply(shown(draft(ready())))
    const locked = settleSplitApply(t.state, t.request, { ok: false, error: 'native_split:write_outcome_unknown' })
    expect(locked.blockedProfiles).toEqual(['profile'])
    const other = switchSplitProfile(locked, 'other')
    expect(other.writeLocked).toBe(false)
    expect(other.blockedProfiles).toEqual(['profile'])
    const back = switchSplitProfile(draft(ready(other), 20), 'profile')
    expect(back.writeLocked).toBe(true)
    expect(canPreviewSplit(back)).toBe(false)
    expect(canUndoSplit(back)).toBe(false)
  })
})
