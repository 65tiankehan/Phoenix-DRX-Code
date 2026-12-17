import { describe, expect, it } from 'vitest'
import { readFileSync } from 'node:fs'
import type {
  PhxNativeMergeApplyResult,
  PhxNativeMergePreview,
  PhxNativeMergeStatus,
  PhxNativeMergeUndoResult
} from '../src/lib/ipc'
import {
  beginApply, beginPreview, beginStatus, beginUndo, canApply, canPreview, canStatus, canUndo,
  classifyMergeError, editDraft, hasCurrentPreview, initialMergeState, isProfileBlocked, mergeErrorCode,
  settleApply, settlePreview, settleStatus, settleUndo, switchProfile, type MergeState, type MergeTransition
} from '../src/lib/nativeMergeState'

/** 样例来自 Rust 核心实际序列化；Rust 同名守卫在临时副本上重放并逐字段核对本夹具。 */
const raw = JSON.parse(readFileSync('src-tauri/tests/fixtures/native-merge/ui-state.json', 'utf8')) as {
  profileId: string
  draft: MergeState['draft']
  statusBefore: PhxNativeMergeStatus
  statusAfterApply: PhxNativeMergeStatus
  statusAfterUndo: PhxNativeMergeStatus
  preview: PhxNativeMergePreview
  apply: PhxNativeMergeApplyResult
  undo: PhxNativeMergeUndoResult
}
const unlocked = {
  recoveryRequired: false, recoveryReason: null, applyBlocked: false,
  undoBlocked: false, pendingUndoOperationId: null
}
// 新协议字段必填；JSON 由主代理随后用真实 Rust 输出回填，这里给旧夹具补中性值而不伪造新夹具。
const copy = {
  ...raw,
  statusBefore: { ...unlocked, ...raw.statusBefore },
  statusAfterApply: { ...unlocked, ...raw.statusAfterApply },
  statusAfterUndo: { ...unlocked, ...raw.statusAfterUndo },
  apply: Object.assign({ operationId: 'apply-fixture-1', auditPending: false }, raw.apply),
  undo: Object.assign({
    operationId: 'undo-fixture-1', applyOperationId: 'apply-fixture-1',
    alreadyUndone: false, auditPending: false
  }, raw.undo)
}

function mustRequest(t: MergeTransition): NonNullable<MergeTransition['request']> {
  expect(t.request).not.toBeNull()
  return t.request!
}

function withDraft(): MergeState {
  const s = initialMergeState(copy.profileId)
  expect(canPreview(s)).toBe(false)
  const t = beginStatus(s)
  const request = mustRequest(t)
  const loaded = settleStatus(t.state, request, { ok: true, value: copy.statusBefore })
  return editDraft(loaded, copy.draft)
}

function previewed(): MergeState {
  const t = beginPreview(withDraft())
  const s = settlePreview(t.state, mustRequest(t), { ok: true, value: copy.preview })
  return s
}

function applyPending(): { state: MergeState; request: ReturnType<typeof mustRequest> } {
  const t = beginApply(previewed(), true, copy.apply.operationId)
  return { state: t.state, request: mustRequest(t) }
}

function undoReady(): MergeState {
  const pending = applyPending()
  const applied = settleApply(pending.state, pending.request, { ok: true, value: copy.apply })
  const st = beginStatus(applied)
  return settleStatus(st.state, mustRequest(st), { ok: true, value: copy.statusAfterApply })
}

describe('原生溢出合并 · 纯界面状态与真实应答夹具', () => {
  it('预览只是展示真实回执；确认一次、在途不重入，不乐观改数也不提前开撤回', () => {
    const ready = previewed()
    expect(ready.preview?.value).toEqual(copy.preview)
    expect(hasCurrentPreview(ready)).toBe(true)
    expect(canApply(ready)).toBe(true)
    expect(ready.applied).toBeNull()

    expect(beginApply(ready, false)).toEqual({ state: ready, request: null })
    const first = beginApply(ready, true, copy.apply.operationId)
    const request = mustRequest(first)
    expect(request).toMatchObject({
      operation: 'apply', draft: copy.draft, preview: copy.preview,
      operationId: copy.apply.operationId
    })
    expect(first.state.applied).toBeNull()
    expect(beginApply(first.state, true)).toEqual({ state: first.state, request: null })
    expect(editDraft(first.state, { sourceId: 'ammo_full' })).toBe(first.state)

    const done = settleApply(first.state, request, { ok: true, value: copy.apply })
    expect(done.applied).toEqual(copy.apply)
    expect(done.preview).toBeNull()
    expect(done.profileSha256).toBe(copy.preview.afterSha256)
    expect(done.refreshRequired).toBe(true)
    expect(done.undoAvailable).toBe(false)
    expect(canUndo(done)).toBe(false)
    expect(beginUndo(done, true).request).toBeNull()
    expect(beginPreview(done).request).toBeNull()

    const refresh = beginStatus(done)
    const confirmed = settleStatus(refresh.state, mustRequest(refresh), {
      ok: true, value: copy.statusAfterApply
    })
    expect(confirmed.applied).toEqual(copy.apply)
    expect(confirmed.undoAvailable).toBe(true)
    expect(canUndo(confirmed)).toBe(true)
    expect(canPreview(confirmed)).toBe(true)
  })

  it('编辑取消在途预览；旧应答先到、晚到或切档后到都不更新新状态', () => {
    const loaded = withDraft()
    const first = beginPreview(loaded)
    const old = mustRequest(first)
    const edited = editDraft(first.state, { sourceId: 'ammo_full' })
    expect(edited.pending).toBeNull()
    expect(edited.draft).toEqual({ ...copy.draft, sourceId: 'ammo_full' })
    expect(settlePreview(edited, old, { ok: true, value: copy.preview })).toBe(edited)

    const second = beginPreview(edited)
    const current = mustRequest(second)
    expect(current.id).not.toBe(old.id)
    const late = settlePreview(second.state, old, { ok: true, value: copy.preview })
    expect(late).toBe(second.state)
    expect(late.pending).toEqual(current)
    expect(late.preview).toBeNull()

    const failed = settlePreview(late, current, { ok: false, error: 'native_merge:target_full' })
    expect(failed.error).toMatchObject({ code: 'target_full', operation: 'preview', policy: 'read' })
    expect(failed.preview).toBeNull()
    expect(failed.refreshRequired).toBe(true)
    expect(canPreview(failed)).toBe(false)
    expect(failed.writeLocked).toBe(false)

    const pendingApply = applyPending()
    const other = switchProfile(pendingApply.state, 'scav')
    expect(settleApply(other, pendingApply.request, { ok: true, value: copy.apply })).toBe(other)
    expect(other).toMatchObject({ profileId: 'scav', profileSha256: null, applied: null, pending: null })
  })

  it('状态读取失败或档案哈希变化会作废旧预览；同哈希刷新保留方案', () => {
    const ready = previewed()
    const same = beginStatus(ready)
    const kept = settleStatus(same.state, mustRequest(same), { ok: true, value: copy.statusBefore })
    expect(kept.preview).toEqual(ready.preview)
    expect(canApply(kept)).toBe(true)

    const changed = beginStatus(kept)
    const external = { ...copy.statusBefore, profileSha256: copy.preview.afterSha256, undoAvailable: false }
    const after = settleStatus(changed.state, mustRequest(changed), { ok: true, value: external })
    expect(after.profileSha256).toBe(external.profileSha256)
    expect(after.preview).toBeNull()
    expect(after.applied).toBeNull()
    expect(after.undone).toBeNull()
    expect(canApply(after)).toBe(false)
    expect(canPreview(after)).toBe(true)

    const read = beginStatus(ready)
    const denied = settleStatus(read.state, mustRequest(read), { ok: false, error: 'native_merge:profile_unreadable' })
    expect(denied.error).toMatchObject({ code: 'profile_unreadable', policy: 'read' })
    expect(denied.preview).toBeNull()
    expect(denied.undoAvailable).toBe(false)
    expect(denied.refreshRequired).toBe(true)
    expect(denied.writeLocked).toBe(false)
    expect(canStatus(denied)).toBe(true)
  })

  it('预览回执必须绑定当前选择、写前哈希且计数自洽；坏回执不成为确认依据', () => {
    for (const bad of [
      { ...copy.preview, targetId: 'ammo_full' },
      { ...copy.preview, sourceAfter: 21 },
      { ...copy.preview, targetAfter: 79 },
      { ...copy.preview, beforeSha256: copy.preview.afterSha256 },
      { ...copy.preview, planDigest: 'not-a-digest' },
      { ...copy.preview, templateFingerprint: '' }
    ]) {
      const t = beginPreview(withDraft())
      const s = settlePreview(t.state, mustRequest(t), { ok: true, value: bad as PhxNativeMergePreview })
      expect(s.preview).toBeNull()
      expect(s.error).toMatchObject({ code: 'invalid_preview_result', policy: 'read' })
      expect(canApply(s)).toBe(false)
      expect(s.writeLocked).toBe(false)
    }
  })

  it('区分拒绝、已回滚与真分叉；只有真分叉/未知写结果粘住档案停写', () => {
    const refused = applyPending()
    const refusedState = settleApply(refused.state, refused.request, {
      ok: false, error: new Error('invoke failed: native_merge:profile_changed (expected old hash)')
    })
    expect(refusedState.error).toMatchObject({ code: 'profile_changed', policy: 'refused' })
    expect(refusedState.writeLocked).toBe(false)
    expect(refusedState.refreshRequired).toBe(true)
    expect(canPreview(refusedState)).toBe(false)
    const refresh = beginStatus(refusedState)
    const usable = settleStatus(refresh.state, mustRequest(refresh), { ok: true, value: copy.statusBefore })
    expect(canPreview(usable)).toBe(true)

    for (const code of [
      'write_result_unknown', 'verify_failed_rollback_skipped', 'verify_failed_rollback_failed',
      'journal_failed_rollback_skipped', 'journal_failed_rollback_failed', 'restore_failed',
      'verify_after_restore_failed', 'future_unknown_code'
    ]) {
      const pending = applyPending()
      const locked = settleApply(pending.state, pending.request, { ok: false, error: `native_merge:${code}` })
      expect(locked.error, code).toMatchObject({ code, policy: 'critical', requiresRefresh: true })
      expect(locked.writeLocked, code).toBe(true)
      expect(locked.blockedProfiles).toContain(copy.profileId)
      expect(locked.preview, code).toBeNull()
      expect(locked.applied, code).toBeNull()
      expect(canApply(locked), code).toBe(false)
      expect(canUndo(locked), code).toBe(false)

      const away = switchProfile(locked, 'scav')
      expect(isProfileBlocked(away), code).toBe(false)
      expect(isProfileBlocked(away, copy.profileId), code).toBe(true)
      const back = switchProfile(away, copy.profileId)
      const read = beginStatus(back)
      const status = settleStatus(read.state, mustRequest(read), { ok: true, value: copy.statusAfterApply })
      expect(status.writeLocked, code).toBe(true)
      expect(canPreview(status), code).toBe(false)
      expect(canUndo(status), code).toBe(false)
    }

    for (const code of ['verify_failed_rolled_back', 'journal_failed_rolled_back']) {
      const pending = applyPending()
      const rolled = settleApply(pending.state, pending.request, { ok: false, error: `native_merge:${code}` })
      expect(rolled.error, code).toMatchObject({ code, policy: 'rolled_back' })
      expect(rolled.writeLocked, code).toBe(false)
      expect(rolled.refreshRequired, code).toBe(true)
      expect(rolled.preview, code).toBeNull()
    }
    for (const code of ['write_failed', 'plan_mismatch', 'template_changed']) {
      const pending = applyPending()
      const refused = settleApply(pending.state, pending.request, { ok: false, error: `native_merge:${code}` })
      expect(refused.error, code).toMatchObject({ code, policy: 'refused', requiresRefresh: true })
      expect(refused.writeLocked, code).toBe(false)
      expect(refused.preview, code).toBeNull()
      expect(refused.applied, code).toBeNull()
    }
    // 客户端止损是当前状态对象的纪律，不冒充跨重启锁。
    expect(isProfileBlocked(initialMergeState(copy.profileId))).toBe(false)
  })

  it('应用成功回执必须逐字段等于已展示预览；协议不符按未确认停写', () => {
    for (const reply of [
      { ...copy.apply, preview: { ...copy.preview, sourceAfter: 21, moved: 29 } },
      { ...copy.apply, preview: { ...copy.preview, planDigest: copy.preview.afterSha256 } },
      { ...copy.apply, preview: { ...copy.preview, templateFingerprint: copy.preview.beforeSha256 } },
      { ...copy.apply, backupPath: '' },
      { ...copy.apply, operationId: 'other-apply-op' },
      { ...copy.apply, operationId: '' },
      { ...copy.apply, auditPending: 'false' }
    ]) {
      const pending = applyPending()
      const s = settleApply(pending.state, pending.request, { ok: true, value: reply as PhxNativeMergeApplyResult })
      expect(s.applied).toBeNull()
      expect(s.profileSha256).toBe(copy.preview.beforeSha256)
      expect(s.error).toMatchObject({ code: 'invalid_apply_result', policy: 'critical' })
      expect(s.writeLocked).toBe(true)
    }
    // 展示名来自可独立变化的语言包，不在执行摘要内；回执换名不改变已确认的计划。
    const renamed = applyPending()
    const settled = settleApply(renamed.state, renamed.request, {
      ok: true,
      value: { ...copy.apply, preview: { ...copy.preview, itemName: 'Renamed display only' } }
    })
    expect(settled.error).toBeNull()
    expect(settled.applied?.preview.itemName).toBe(copy.preview.itemName)
    expect(settled.applied?.preview.planDigest).toBe(copy.preview.planDigest)
    expect(settled.profileSha256).toBe(copy.preview.afterSha256)
    expect(settled.refreshRequired).toBe(true)

    // auditPending 表示已提交/幂等成功但审计待补账；保留成功回执，不能当回滚失败。
    const pendingSuccess = applyPending()
    const audited = settleApply(pendingSuccess.state, pendingSuccess.request, {
      ok: true, value: { ...copy.apply, operationId: pendingSuccess.request.operationId!, auditPending: true }
    })
    expect(audited.error).toBeNull()
    expect(audited.applied).toMatchObject({ operationId: copy.apply.operationId, auditPending: true })
    expect(audited.writeLocked).toBe(false)
    expect(audited.profileSha256).toBe(copy.preview.afterSha256)
    expect(audited.refreshRequired).toBe(true)
  })

  it('撤回只消费真实回执且不乐观加减；冲突不称成功，恢复失败保持写锁', () => {
    const pending = applyPending()
    const applied = settleApply(pending.state, pending.request, { ok: true, value: copy.apply })
    expect(canUndo(applied)).toBe(false)
    const ready = undoReady()
    expect(canUndo(ready)).toBe(true)
    expect(beginUndo(ready, false)).toEqual({ state: ready, request: null })
    const first = beginUndo(ready, true, copy.undo.operationId)
    const request = mustRequest(first)
    expect(first.state.undone).toBeNull()
    expect(beginUndo(first.state, true)).toEqual({ state: first.state, request: null })
    expect(editDraft(first.state, { sourceId: 'ammo_full' })).toBe(first.state)

    const undone = settleUndo(first.state, request, { ok: true, value: copy.undo })
    expect(undone.undone).toEqual(copy.undo)
    expect(undone.applied).toBeNull()
    expect(undone.profileSha256).toBe(copy.preview.beforeSha256)
    expect(undone.undoAvailable).toBe(false)
    expect(undone.refreshRequired).toBe(true)
    expect(canUndo(undone)).toBe(false)
    const refresh = beginStatus(undone)
    const confirmed = settleStatus(refresh.state, mustRequest(refresh), { ok: true, value: copy.statusAfterUndo })
    expect(confirmed.undone).toEqual(copy.undo)
    expect(canUndo(confirmed)).toBe(false)

    for (const code of ['undo_conflict', 'backup_corrupt', 'backup_unavailable', 'journal_invalid', 'nothing_to_undo']) {
      const t = beginUndo(undoReady(), true, copy.undo.operationId)
      const conflict = settleUndo(t.state, mustRequest(t), { ok: false, error: `native_merge:${code}` })
      expect(conflict.error, code).toMatchObject({ code, policy: 'conflict' })
      expect(conflict.writeLocked, code).toBe(false)
      expect(conflict.undoAvailable, code).toBe(false)
      expect(conflict.applied, code).toBeNull()
      expect(canUndo(conflict), code).toBe(false)
    }
    for (const code of ['restore_failed', 'verify_after_restore_failed', 'unknown_restore_code']) {
      const t = beginUndo(undoReady(), true, copy.undo.operationId)
      const broken = settleUndo(t.state, mustRequest(t), { ok: false, error: `native_merge:${code}` })
      expect(broken.error, code).toMatchObject({ code, policy: 'critical' })
      expect(broken.writeLocked, code).toBe(true)
      expect(canUndo(broken), code).toBe(false)
    }
    const malformed = beginUndo(undoReady(), true, copy.undo.operationId)
    const bad = settleUndo(malformed.state, mustRequest(malformed), {
      ok: true, value: { ...copy.undo, profileSha256: 'not-a-hash' } as PhxNativeMergeUndoResult
    })
    expect(bad.error).toMatchObject({ code: 'invalid_undo_result', policy: 'critical' })
    expect(bad.undone).toBeNull()
    expect(bad.writeLocked).toBe(true)

    const late = beginUndo(undoReady(), true, copy.undo.operationId)
    const switched = switchProfile(late.state, 'scav')
    expect(settleUndo(switched, mustRequest(late), { ok: true, value: copy.undo })).toBe(switched)
    const staleStatus = beginStatus(initialMergeState(copy.profileId))
    const moved = switchProfile(staleStatus.state, 'scav')
    expect(settleStatus(moved, mustRequest(staleStatus), { ok: true, value: copy.statusBefore })).toBe(moved)
  })

  it('status 是后端 gate 权威；本地 W3 锁闭不被较新 status 清除', () => {
    const recover = (s: MergeState, patch: Partial<PhxNativeMergeStatus>): MergeState => {
      const t = beginStatus(s)
      return settleStatus(t.state, mustRequest(t), {
        ok: true, value: { ...copy.statusBefore, ...patch }
      })
    }
    const ready = previewed()
    const gated = recover(ready, {
      recoveryRequired: true, recoveryReason: 'write_result_unknown', applyBlocked: true, undoBlocked: true
    })
    expect(gated).toMatchObject({
      recoveryRequired: true, recoveryReason: 'write_result_unknown',
      applyBlocked: true, undoBlocked: true
    })
    expect(canPreview(gated)).toBe(false)
    expect(canApply(gated)).toBe(false)
    expect(beginApply(gated, true, 'apply-op-gated').request).toBeNull()
    expect(beginApply(gated, false, 'apply-op-gated').request).toBeNull()

    const unlocked = recover(gated, {
      recoveryRequired: false, recoveryReason: null, applyBlocked: false, undoBlocked: false
    })
    expect(unlocked.recoveryRequired).toBe(false)
    expect(canApply(unlocked)).toBe(true)

    const blockedApply = recover(ready, { applyBlocked: true })
    expect(canPreview(blockedApply)).toBe(false)
    expect(canApply(blockedApply)).toBe(false)
    expect(recover(blockedApply, { applyBlocked: false }).applyBlocked).toBe(false)

    const undoGated = recover(undoReady(), {
      ...copy.statusAfterApply, recoveryRequired: true, recoveryReason: 'interrupted_journal', undoBlocked: true,
      pendingUndoOperationId: 'pending-undo-1'
    })
    expect(undoGated.pendingUndoOperationId).toBe('pending-undo-1')
    expect(canUndo(undoGated)).toBe(false)
    expect(beginUndo(undoGated, true, 'undo-op-gated').request).toBeNull()
    const onlyUndoBlocked = recover(undoReady(), { ...copy.statusAfterApply, undoBlocked: true })
    expect(onlyUndoBlocked.undoBlocked).toBe(true)
    expect(canUndo(onlyUndoBlocked)).toBe(false)

    const pending = applyPending()
    const wire = {
      code: 'write_result_unknown', disposition: 'W3', stage: 'write',
      operationId: pending.request.operationId!, message: 'native_merge:write_result_unknown'
    }
    const locallyLocked = settleApply(pending.state, pending.request, { ok: false, error: wire })
    expect(locallyLocked.writeLocked).toBe(true)
    // Rust 线形 code 带前缀时，界面错误仍归一为旧内部码；message 保留原串。
    const rustWire = { ...wire, code: `native_merge:${wire.code}` }
    const rustLocked = settleApply(pending.state, pending.request, { ok: false, error: rustWire })
    expect(rustLocked.error).toMatchObject({
      code: 'write_result_unknown', policy: 'critical', disposition: 'W3',
      message: 'native_merge:write_result_unknown'
    })
    expect(rustLocked.writeLocked).toBe(true)
    const serverLooksFree = recover(locallyLocked, {
      recoveryRequired: false, recoveryReason: null, applyBlocked: false, undoBlocked: false
    })
    expect(serverLooksFree).toMatchObject({
      recoveryRequired: false, applyBlocked: false, undoBlocked: false,
      writeLocked: true, blockedProfiles: [copy.profileId]
    })
    expect(canPreview(serverLooksFree)).toBe(false)
    expect(canApply(serverLooksFree)).toBe(false)
    expect(canUndo(serverLooksFree)).toBe(false)
  })

  it('未完成撤回只用 status 给出的原 operationId 续做；显式改派不发命令', () => {
    const ready = beginStatus(undoReady())
    const recovering = settleStatus(ready.state, mustRequest(ready), {
      ok: true,
      value: { ...copy.statusAfterApply, pendingUndoOperationId: 'pending-undo-1' }
    })
    expect(recovering).toMatchObject({
      pendingUndoOperationId: 'pending-undo-1', writeLocked: false, refreshRequired: false
    })
    expect(canUndo(recovering)).toBe(true)

    const resumed = beginUndo(recovering, true)
    expect(mustRequest(resumed).operationId).toBe('pending-undo-1')
    expect(beginUndo(recovering, true, 'pending-undo-1').request?.operationId)
      .toBe('pending-undo-1')
    expect(beginUndo(recovering, true, 'other-undo-id')).toEqual({
      state: recovering, request: null
    })
    expect(beginUndo(recovering, false, 'pending-undo-1')).toEqual({
      state: recovering, request: null
    })
  })

  it('结构化错误按 W0-W3 处置；W2 不当回滚失败，W3 与畸形结构化错误本地锁闭', () => {
    const wire = (disposition: 'W0' | 'W1' | 'W2' | 'W3', code: string, operationId: string) => ({
      code, disposition, stage: 'transaction', operationId,
      message: `native_merge:${code}`,
      context: { role: 'pmc', targetId: 'target', expectedSha256: 'a'.repeat(64), observedSha256: 'b'.repeat(64) }
    })
    const cases = [
      ['W0', 'target_full', 'refused', false],
      ['W1', 'verify_failed_rolled_back', 'rolled_back', false],
      ['W2', 'operation_already_applied', 'committed', false],
      ['W3', 'recovery_required', 'critical', true]
    ] as const
    for (const [disposition, code, policy, locked] of cases) {
      const pending = applyPending()
      const error = wire(disposition, code, pending.request.operationId!)
      const s = settleApply(pending.state, pending.request, { ok: false, error })
      expect(s.error, disposition).toMatchObject({
        code, disposition, stage: 'transaction', operationId: pending.request.operationId,
        policy, requiresRefresh: true
      })
      expect(s.error?.context?.observedSha256, disposition).toBe('b'.repeat(64))
      expect(s.applied, disposition).toBeNull()
      expect(s.writeLocked, disposition).toBe(locked)
      expect(canPreview(s), disposition).toBe(false)
      expect(mergeErrorCode(error), disposition).toBe(code)
    }
    expect(classifyMergeError('apply', wire('W2', 'operation_already_applied', 'op-2')).policy)
      .toBe('committed')
    expect(classifyMergeError('undo', wire('W1', 'verify_failed_rolled_back', 'op-1')).policy)
      .toBe('rolled_back')

    for (const error of [
      { ...wire('W3', 'recovery_required', 'op-3'), disposition: 'W9' },
      { ...wire('W3', 'recovery_required', 'op-3'), message: 'native_merge:other_code' },
      { ...wire('W3', 'recovery_required', 'op-3'), stage: '' },
      { ...wire('W3', 'recovery_required', 'op-3'), operationId: 'bad id' },
      { ...wire('W3', 'recovery_required', 'op-3'), disposition: undefined }
    ]) {
      const pending = applyPending()
      const s = settleApply(pending.state, pending.request, { ok: false, error })
      expect(s.error).toMatchObject({
        code: 'invalid_merge_error', operation: 'apply', policy: 'critical', requiresRefresh: true
      })
      expect(s.writeLocked).toBe(true)
      expect(isProfileBlocked(s, copy.profileId)).toBe(true)
      expect(s.applied).toBeNull()
    }

    // 旧字符串与 Error 仍按旧分类器消费。
    const legacy = classifyMergeError('apply', 'native_merge:target_full')
    expect(legacy).toMatchObject({ code: 'target_full', policy: 'refused' })
    expect(legacy).not.toHaveProperty('disposition')
    expect(classifyMergeError('apply', new Error('invoke failed: native_merge:verify_failed_rolled_back')))
      .toMatchObject({ code: 'verify_failed_rolled_back', policy: 'rolled_back' })

    const undo = beginUndo(undoReady(), true, copy.undo.operationId)
    const broken = settleUndo(undo.state, mustRequest(undo), {
      ok: false, error: wire('W3', 'restore_failed', copy.undo.operationId)
    })
    expect(broken.error).toMatchObject({ code: 'restore_failed', disposition: 'W3', policy: 'critical' })
    expect(broken.writeLocked).toBe(true)
    expect(broken.undone).toBeNull()
    expect(broken.applied).toBeNull()
  })

  it('成功撤回校验 operationId/applyOperationId 并保留 alreadyUndone 与 auditPending', () => {
    const ready = undoReady()
    const generated = beginApply(previewed(), true)
    expect(mustRequest(generated).operationId).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/)
    expect(beginApply(previewed(), true, '含空格 op').request).toBeNull()
    expect(beginUndo(ready, true, '含空格 op').request).toBeNull()

    const retry = beginUndo(ready, true, 'undo-retry-op')
    expect(mustRequest(retry).operationId).toBe('undo-retry-op')
    // W0 重试沿用同一身份；拒绝只清在途并要刷新，不乐观改盘面。
    const refused = settleUndo(retry.state, mustRequest(retry), {
      ok: false, error: {
        code: 'undo_conflict', disposition: 'W0', stage: 'compare', operationId: 'undo-retry-op',
        message: 'native_merge:undo_conflict'
      }
    })
    expect(refused.error).toMatchObject({ policy: 'refused', disposition: 'W0' })
    expect(refused.writeLocked).toBe(false)
    expect(refused.undone).toBeNull()
    expect(refused.applied).toBeNull()

    const pending = beginUndo(ready, true, copy.undo.operationId)
    const reply = { ...copy.undo, operationId: copy.undo.operationId, alreadyUndone: true, auditPending: true }
    const done = settleUndo(pending.state, mustRequest(pending), { ok: true, value: reply })
    expect(done.error).toBeNull()
    expect(done.writeLocked).toBe(false)
    expect(done.undone).toEqual(reply)
    expect(done.undone?.alreadyUndone).toBe(true)
    expect(done.undone?.auditPending).toBe(true)
    expect(done.profileSha256).toBe(copy.undo.profileSha256)
    expect(done.refreshRequired).toBe(true)
    expect(canUndo(done)).toBe(false)

    for (const bad of [
      { ...reply, operationId: 'wrong-undo-op' },
      { ...reply, applyOperationId: '' },
      { ...reply, alreadyUndone: 'true' },
      { ...reply, auditPending: 1 }
    ]) {
      const t = beginUndo(undoReady(), true, copy.undo.operationId)
      const rejected = settleUndo(t.state, mustRequest(t), {
        ok: true, value: bad as unknown as PhxNativeMergeUndoResult
      })
      expect(rejected.error).toMatchObject({ code: 'invalid_undo_result', policy: 'critical' })
      expect(rejected.undone).toBeNull()
      expect(rejected.applied).toBeNull()
      expect(rejected.writeLocked).toBe(true)
    }
  })
})
