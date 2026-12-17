import { describe, expect, it, vi } from 'vitest'
import { readFileSync } from 'node:fs'
import type {
  MergeError as WireMergeError,
  PhxNativeMergeApplyResult,
  PhxNativeMergePreview,
  PhxNativeMergeStatus,
  PhxNativeMergeUndoResult,
  PhxNativeStackCandidate,
  PhxNativeStackInventory
} from '../src/lib/ipc'
import {
  NativeMergeCardController,
  mergeCandidatesLastWins,
  mergeErrorKey,
  type NativeMergeCardGateway
} from '../src/lib/nativeMergeCard'
import { canApply, canPreview, canUndo, type MergeError } from '../src/lib/nativeMergeState'

/** 与 Rust 输出夹具同源；状态新字段补齐为正常开放态。 */
const raw = JSON.parse(readFileSync('src-tauri/tests/fixtures/native-merge/ui-state.json', 'utf8')) as {
  profileId: string
  preview: PhxNativeMergePreview
  apply: Omit<PhxNativeMergeApplyResult, 'operationId' | 'auditPending'>
  undo: Omit<PhxNativeMergeUndoResult, 'operationId' | 'applyOperationId' | 'alreadyUndone' | 'auditPending'>
  statusBefore: Pick<PhxNativeMergeStatus, 'profileSha256' | 'field' | 'undoAvailable'>
  statusAfterApply: Pick<PhxNativeMergeStatus, 'profileSha256' | 'field' | 'undoAvailable'>
  statusAfterUndo: Pick<PhxNativeMergeStatus, 'profileSha256' | 'field' | 'undoAvailable'>
}
const profileId = raw.profileId
const preview = raw.preview
const openFlags = {
  recoveryRequired: false, recoveryReason: null, applyBlocked: false,
  undoBlocked: false, pendingUndoOperationId: null
}
const statusBefore: PhxNativeMergeStatus = { ...raw.statusBefore, ...openFlags }
const statusAfterApply: PhxNativeMergeStatus = {
  ...raw.statusAfterApply, ...openFlags, undoAvailable: true, applyBlocked: true
}
const statusAfterUndo: PhxNativeMergeStatus = {
  ...raw.statusAfterUndo, ...openFlags, undoAvailable: false, applyBlocked: false
}

const target: PhxNativeStackCandidate = {
  role: 'pmc', itemId: preview.targetId, templateId: preview.templateId,
  itemName: preview.itemName, count: preview.targetBefore, maxCount: preview.maxCount
}
const source: PhxNativeStackCandidate = {
  ...target, itemId: preview.sourceId, count: preview.sourceBefore
}
function candidate(role: string, itemId: string, count = 5): PhxNativeStackCandidate {
  return { ...target, role, itemId, count }
}
function inventory(candidates: PhxNativeStackCandidate[] = [target, source]): PhxNativeStackInventory {
  return {
    profileSha256: statusBefore.profileSha256,
    field: preview.field,
    rule: 'synthetic-test-rule',
    countCap: 128,
    candidates,
    undoAvailable: false
  }
}
function applyResult(operationId: string, auditPending = false): PhxNativeMergeApplyResult {
  return { preview, backupPath: raw.apply.backupPath, operationId, auditPending }
}
function undoResult(
  operationId: string,
  applyOperationId: string,
  alreadyUndone = false,
  auditPending = false
): PhxNativeMergeUndoResult {
  return {
    ...raw.undo, operationId, applyOperationId, alreadyUndone, auditPending
  }
}
function wire(disposition: WireMergeError['disposition'], code: string, operationId: string): WireMergeError {
  return {
    code: `native_merge:${code}`,
    disposition,
    stage: 'transaction',
    operationId,
    message: `native_merge:${code}`
  }
}
function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((yes, no) => {
    resolve = yes
    reject = no
  })
  return { promise, resolve, reject }
}
const UUID_V4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/

function makeGateway() {
  const status = vi.fn(async (id: string): Promise<PhxNativeMergeStatus> => {
    void id
    return statusBefore
  })
  const previewCall = vi.fn(async (
    id: string, role: string, targetId: string, sourceId: string
  ): Promise<PhxNativeMergePreview> => {
    void [id, role, targetId, sourceId]
    return preview
  })
  const apply = vi.fn(async (
    id: string, role: string, targetId: string, sourceId: string,
    before: string, fingerprint: string, digest: string, operationId: string
  ): Promise<PhxNativeMergeApplyResult> => {
    void [id, role, targetId, sourceId, before, fingerprint, digest]
    return applyResult(operationId)
  })
  const undo = vi.fn(async (
    id: string, operationId: string
  ): Promise<PhxNativeMergeUndoResult> => {
    void id
    return undoResult(operationId, 'apply-origin')
  })
  const list = vi.fn(async (id: string): Promise<PhxNativeStackInventory> => {
    void id
    return inventory()
  })
  const gateway: NativeMergeCardGateway = { status, preview: previewCall, apply, undo, listStacks: list }
  return { gateway, status, previewCall, apply, undo, list }
}

async function openSelected(gw = makeGateway()) {
  const controller = new NativeMergeCardController(gw.gateway)
  await controller.open(profileId)
  controller.selectTarget(target)
  controller.selectSource(source)
  return { controller, gw }
}

describe('原生合并卡片 · 无 DOM 控制器与真实命令回执', () => {
  it('打开时并行核对状态与候选；同一角色和物品的重复候选按最后一条保留', async () => {
    const gw = makeGateway()
    const duplicateLast = { ...target, itemName: 'last-wins', count: 61 }
    const scavSameId = candidate('scav', target.itemId, 7)
    gw.list.mockResolvedValue(inventory([target, duplicateLast, source, scavSameId]))
    const controller = new NativeMergeCardController(gw.gateway)
    const seen: string[] = []
    const off = controller.subscribe((snap) => {
      seen.push(`${snap.merge.pending?.operation ?? 'idle'}:${snap.candidatesLoad}`)
    })

    await controller.open(profileId)
    const snap = controller.snapshot()
    expect(gw.status).toHaveBeenCalledWith(profileId)
    expect(gw.list).toHaveBeenCalledWith(profileId)
    expect(snap.merge.pending).toBeNull()
    expect(snap.merge.profileSha256).toBe(statusBefore.profileSha256)
    expect(snap.merge.refreshRequired).toBe(false)
    expect(snap.merge.error).toBeNull()
    expect(snap.candidatesLoad).toBe('ready')
    expect(snap.candidates).toHaveLength(3)
    expect(snap.candidates.find((c) => c.role === 'pmc' && c.itemId === target.itemId))
      .toMatchObject({ itemName: 'last-wins', count: 61 })
    expect(snap.candidates.filter((c) => c.itemId === target.itemId)).toHaveLength(2)
    expect(seen).toContain(`status:loading`)
    expect(seen.at(-1)).toBe(`idle:ready`)

    // 直接调纯归一化也保留不同角色下的同 ID，且不回写输入对象。
    const normalized = mergeCandidatesLastWins([target, duplicateLast, scavSameId])
    expect(normalized).toHaveLength(2)
    expect(target.itemName).toBe(preview.itemName)
    off()
    controller.dispose()
  })

  it('选择只改草稿：目标/来源须同角色同物品，切换角色清空不兼容一侧', async () => {
    const { controller, gw } = await openSelected()
    let snap = controller.snapshot()
    expect(snap.merge.draft).toEqual({ role: 'pmc', targetId: preview.targetId, sourceId: preview.sourceId })
    expect(gw.previewCall).not.toHaveBeenCalled()
    expect(gw.apply).not.toHaveBeenCalled()

    // 同一行不能同时充当来源；选择相同目标不清理已选来源。
    controller.selectSource(target)
    expect(controller.snapshot().merge).toBe(snap.merge)
    controller.selectTarget(target)
    expect(controller.snapshot().merge).toBe(snap.merge)

    const otherPmc = candidate('pmc', 'ammo_other', 10)
    controller.selectSource(otherPmc)
    expect(controller.snapshot().merge.draft).toEqual({
      role: 'pmc', targetId: preview.targetId, sourceId: 'ammo_other'
    })
    controller.selectTarget(candidate('pmc', 'ammo_other_2', 20))
    expect(controller.snapshot().merge.draft).toEqual({
      role: 'pmc', targetId: 'ammo_other_2', sourceId: 'ammo_other'
    })
    controller.selectSource(candidate('scav', 'ammo_scav', 3))
    expect(controller.snapshot().merge.draft).toEqual({
      role: 'scav', targetId: '', sourceId: 'ammo_scav'
    })
    controller.selectTarget(candidate('scav', 'ammo_scav', 3))
    // 点来源行上的“设为目标”会切换角色，不应留下旧角色的目标。
    controller.selectSource(candidate('pmc', preview.sourceId, 50))
    expect(controller.snapshot().merge.draft).toEqual({
      role: 'pmc', targetId: '', sourceId: preview.sourceId
    })
    controller.clearSelection()
    expect(controller.snapshot().merge.draft).toEqual({ role: '', targetId: '', sourceId: '' })
    snap = controller.snapshot()
    expect(canApply(snap.merge)).toBe(false)
  })

  it('预览在途可改选并取消旧请求；迟到真回执不会重新显示为当前预览', async () => {
    const { controller, gw } = await openSelected()
    const d = deferred<PhxNativeMergePreview>()
    gw.previewCall.mockImplementationOnce(() => d.promise)
    const first = controller.preview()
    expect(controller.snapshot().merge.pending?.operation).toBe('preview')
    expect(gw.previewCall).toHaveBeenLastCalledWith(profileId, 'pmc', target.itemId, source.itemId)

    controller.selectSource(candidate('pmc', 'ammo_other', 10))
    expect(controller.snapshot().merge.pending).toBeNull()
    expect(controller.snapshot().merge.preview).toBeNull()
    d.resolve(preview)
    expect(await first).toBe(false)
    expect(controller.snapshot().merge.preview).toBeNull()

    controller.selectSource(source)
    expect(await controller.preview()).toBe(true)
    expect(controller.snapshot().merge.preview?.value).toEqual(preview)
    expect(canApply(controller.snapshot().merge)).toBe(true)
    controller.dispose()
  })

  it('预览被真实拒绝时返回失败并清除错误预览，不产生写入调用', async () => {
    const { controller, gw } = await openSelected()
    gw.previewCall.mockRejectedValueOnce(wire('W0', 'target_full', 'preview-req'))
    expect(await controller.preview()).toBe(false)
    const merge = controller.snapshot().merge
    expect(merge.pending).toBeNull()
    expect(merge.preview).toBeNull()
    expect(merge.error).toMatchObject({ code: 'target_full', disposition: 'W0', policy: 'read' })
    expect(gw.apply).not.toHaveBeenCalled()
    controller.dispose()
  })

  it('确认后原样绑定预览哈希、模板指纹、计划摘要和操作 ID；成功后只信状态重读', async () => {
    const { controller, gw } = await openSelected()
    gw.status.mockResolvedValueOnce(statusAfterApply)
    expect(await controller.preview()).toBe(true)
    const d = deferred<PhxNativeMergeApplyResult>()
    gw.apply.mockImplementationOnce(() => d.promise)

    expect(await controller.confirmApply(false)).toBe(false)
    expect(gw.apply).not.toHaveBeenCalled()
    const first = controller.confirmApply(true)
    const pending = controller.snapshot().merge
    expect(pending.pending?.operation).toBe('apply')
    expect(pending.applied).toBeNull()
    expect(pending.profileSha256).toBe(statusBefore.profileSha256)
    const call = gw.apply.mock.calls[0]
    expect(call.slice(0, 4)).toEqual([profileId, 'pmc', target.itemId, source.itemId])
    expect(call.slice(4, 7)).toEqual([preview.beforeSha256, preview.templateFingerprint, preview.planDigest])
    const operationId = call[7]
    expect(operationId).toMatch(UUID_V4)
    expect(await controller.confirmApply(true)).toBe(false)
    expect(gw.apply).toHaveBeenCalledTimes(1)

    d.resolve(applyResult(operationId, true))
    expect(await first).toBe(true)
    const done = controller.snapshot().merge
    expect(done.pending).toBeNull()
    expect(done.preview).toBeNull()
    expect(done.applied).toEqual(applyResult(operationId, true))
    expect(done.profileSha256).toBe(statusAfterApply.profileSha256)
    expect(done.undoAvailable).toBe(true)
    expect(done.applyBlocked).toBe(true)
    expect(done.refreshRequired).toBe(false)
    expect(done.error).toBeNull()
    expect(done.writeLocked).toBe(false)
    expect(gw.status).toHaveBeenCalledTimes(2)
    expect(gw.list).toHaveBeenCalledTimes(2)
    controller.dispose()
  })

  it('W1 已回滚拒绝不自动重读也不锁闭；W3 真分叉本地锁闭且新状态不能解除', async () => {
    const rolled = await openSelected()
    expect(await rolled.controller.preview()).toBe(true)
    rolled.gw.apply.mockImplementationOnce(async (
      _id, _role, _target, _source, _before, _fingerprint, _digest, operationId
    ) => {
      throw wire('W1', 'verify_failed_rolled_back', operationId)
    })
    expect(await rolled.controller.confirmApply(true)).toBe(false)
    let merge = rolled.controller.snapshot().merge
    expect(merge.pending).toBeNull()
    expect(merge.preview).toBeNull()
    expect(merge.applied).toBeNull()
    expect(merge.undoAvailable).toBe(false)
    expect(merge.refreshRequired).toBe(true)
    expect(merge.writeLocked).toBe(false)
    expect(merge.error).toMatchObject({ code: 'verify_failed_rolled_back', policy: 'rolled_back', disposition: 'W1' })
    expect(mergeErrorKey(merge.error)).toBe('native.merge.err.rolledBack')
    expect(rolled.gw.status).toHaveBeenCalledTimes(1)
    rolled.controller.dispose()

    const broken = await openSelected()
    expect(await broken.controller.preview()).toBe(true)
    broken.gw.apply.mockImplementationOnce(async (
      _id, _role, _target, _source, _before, _fingerprint, _digest, operationId
    ) => {
      throw wire('W3', 'write_result_unknown', operationId)
    })
    expect(await broken.controller.confirmApply(true)).toBe(false)
    merge = broken.controller.snapshot().merge
    expect(merge.writeLocked).toBe(true)
    expect(merge.blockedProfiles).toContain(profileId)
    expect(merge.pending).toBeNull()
    expect(merge.applied).toBeNull()
    expect(merge.error).toMatchObject({ code: 'write_result_unknown', policy: 'critical', disposition: 'W3' })
    expect(mergeErrorKey(merge.error)).toBe('native.merge.err.critical')
    expect(canUndo(merge)).toBe(false)
    expect(canApply(merge)).toBe(false)

    // 即使新 status 声称可撤回，客户端止损锁仍保留；离开再回来也还是锁着。
    broken.gw.status.mockResolvedValue(statusAfterApply)
    await broken.controller.refreshAll()
    merge = broken.controller.snapshot().merge
    expect(merge.undoAvailable).toBe(true)
    expect(merge.writeLocked).toBe(true)
    expect(merge.blockedProfiles).toContain(profileId)
    expect(canUndo(merge)).toBe(false)
    expect(canApply(merge)).toBe(false)
    await broken.controller.open('other-profile')
    expect(broken.controller.snapshot().merge.writeLocked).toBe(false)
    broken.gw.status.mockResolvedValue(statusBefore)
    await broken.controller.open(profileId)
    expect(broken.controller.snapshot().merge.writeLocked).toBe(true)
    broken.controller.dispose()
  })

  it('撤回只在确认后发独立操作 ID，以真实回执更新基线，失败不触发写后重读', async () => {
    const { controller, gw } = await openSelected()
    gw.status.mockReset()
      .mockResolvedValueOnce(statusBefore)
      .mockResolvedValueOnce(statusAfterApply)
      .mockResolvedValue(statusAfterUndo)
    await controller.refreshAll()
    expect(await controller.preview()).toBe(true)
    expect(await controller.confirmApply(true)).toBe(true)
    const applyId = gw.apply.mock.calls[0][7]
    let merge = controller.snapshot().merge
    expect(merge.undoAvailable).toBe(true)
    expect(canUndo(merge)).toBe(true)
    expect(gw.status).toHaveBeenCalledTimes(2)

    const d = deferred<PhxNativeMergeUndoResult>()
    gw.undo.mockImplementationOnce(() => d.promise)
    expect(await controller.confirmUndo(false)).toBe(false)
    expect(gw.undo).not.toHaveBeenCalled()
    const first = controller.confirmUndo(true)
    expect(controller.snapshot().merge.pending?.operation).toBe('undo')
    expect(gw.undo).toHaveBeenCalledTimes(1)
    const [idArg, undoId] = gw.undo.mock.calls[0]
    expect(idArg).toBe(profileId)
    expect(undoId).toMatch(UUID_V4)
    expect(undoId).not.toBe(applyId)
    expect(await controller.confirmUndo(true)).toBe(false)
    expect(gw.undo).toHaveBeenCalledTimes(1)

    d.resolve(undoResult(undoId, applyId, false, true))
    expect(await first).toBe(true)
    merge = controller.snapshot().merge
    expect(merge.pending).toBeNull()
    expect(merge.applied).toBeNull()
    expect(merge.undone).toEqual(undoResult(undoId, applyId, false, true))
    expect(merge.profileSha256).toBe(statusAfterUndo.profileSha256)
    expect(merge.undoAvailable).toBe(false)
    expect(merge.refreshRequired).toBe(false)
    expect(merge.writeLocked).toBe(false)
    expect(gw.status).toHaveBeenCalledTimes(3)
    controller.dispose()
  })

  it('撤回被 W0 拒绝时返回失败并清掉显示的已应用态，不自动刷新', async () => {
    const { controller, gw } = await openSelected()
    gw.status.mockResolvedValueOnce(statusAfterApply)
    expect(await controller.preview()).toBe(true)
    expect(await controller.confirmApply(true)).toBe(true)
    expect(controller.snapshot().merge.applied).not.toBeNull()
    const statusCalls = gw.status.mock.calls.length
    gw.undo.mockImplementationOnce(async (_id, operationId) => {
      throw wire('W0', 'undo_conflict', operationId)
    })
    expect(await controller.confirmUndo(true)).toBe(false)
    const merge = controller.snapshot().merge
    expect(merge.pending).toBeNull()
    expect(merge.applied).toBeNull()
    expect(merge.undone).toBeNull()
    expect(merge.undoAvailable).toBe(false)
    expect(merge.refreshRequired).toBe(true)
    expect(merge.writeLocked).toBe(false)
    expect(merge.error).toMatchObject({ code: 'undo_conflict', policy: 'refused', disposition: 'W0' })
    expect(mergeErrorKey(merge.error)).toBe('native.merge.err.stale')
    expect(gw.status).toHaveBeenCalledTimes(statusCalls)
    controller.dispose()
  })

  it('待续做撤回沿用 status 给出的 operationId；真实重放回执保留 alreadyUndone', async () => {
    const gw = makeGateway()
    const pendingStatus: PhxNativeMergeStatus = {
      ...statusAfterApply, pendingUndoOperationId: 'undo-pending-1'
    }
    gw.status.mockResolvedValueOnce(pendingStatus).mockResolvedValue(statusAfterUndo)
    const controller = new NativeMergeCardController(gw.gateway)
    await controller.open(profileId)
    let merge = controller.snapshot().merge
    expect(merge.pendingUndoOperationId).toBe('undo-pending-1')
    expect(merge.undoAvailable).toBe(true)
    expect(merge.applyBlocked).toBe(true)
    expect(canUndo(merge)).toBe(true)
    expect(canApply(merge)).toBe(false)

    const d = deferred<PhxNativeMergeUndoResult>()
    gw.undo.mockImplementationOnce(() => d.promise)
    const first = controller.confirmUndo(true)
    expect(gw.undo).toHaveBeenCalledWith(profileId, 'undo-pending-1')
    expect(controller.snapshot().merge.pending?.operationId).toBe('undo-pending-1')
    expect(await controller.confirmUndo(true)).toBe(false)
    expect(gw.undo).toHaveBeenCalledTimes(1)
    d.resolve(undoResult('undo-pending-1', 'apply-origin', true, false))
    expect(await first).toBe(true)
    merge = controller.snapshot().merge
    expect(merge.undone).toMatchObject({
      operationId: 'undo-pending-1', applyOperationId: 'apply-origin', alreadyUndone: true
    })
    expect(merge.profileSha256).toBe(statusAfterUndo.profileSha256)
    expect(merge.pendingUndoOperationId).toBeNull()
    expect(gw.status).toHaveBeenCalledTimes(2)
    controller.dispose()
  })

  it('错误仅映射为固定本地化文案键，结构化处置优先于码名', () => {
    const error = (code: string, patch: Partial<MergeError> = {}): MergeError => ({
      code, operation: 'apply', policy: 'refused', requiresRefresh: true, ...patch
    })
    expect(mergeErrorKey(null)).toBeNull()
    expect(mergeErrorKey(error('anything', { policy: 'critical' }))).toBe('native.merge.err.critical')
    expect(mergeErrorKey(error('anything', { disposition: 'W3', policy: 'committed' })))
      .toBe('native.merge.err.critical')
    expect(mergeErrorKey(error('anything', { policy: 'rolled_back' }))).toBe('native.merge.err.rolledBack')
    expect(mergeErrorKey(error('anything', { policy: 'committed' }))).toBe('native.merge.err.committed')
    expect(mergeErrorKey(error('busy'))).toBe('native.merge.err.busy')
    expect(mergeErrorKey(error('nothing_to_undo', { operation: 'undo' }))).toBe('native.merge.err.nothingToUndo')
    for (const code of ['profile_changed', 'undo_conflict', 'plan_mismatch', 'template_changed', 'template_mismatch', 'not_current_profile']) {
      expect(mergeErrorKey(error(code))).toBe('native.merge.err.stale')
    }
    for (const code of ['app_data_unavailable', 'database_unavailable', 'profile_unreadable', 'invalid_apply_result']) {
      expect(mergeErrorKey(error(code))).toBe('native.merge.err.unavailable')
    }
    for (const code of ['backup_failed', 'backup_verify_failed', 'backup_unavailable', 'backup_corrupt', 'journal_invalid']) {
      expect(mergeErrorKey(error(code))).toBe('native.merge.err.backup')
    }
    for (const code of ['gate_blocked', 'unsupported_item', 'metadata_mismatch', 'target_full', 'source_would_empty', 'profile_json_invalid']) {
      expect(mergeErrorKey(error(code))).toBe('native.merge.err.unsupported')
    }
    expect(mergeErrorKey(error('some_new_code'))).toBe('native.merge.err.generic')
  })

  it('已有选叠但尚无当前预览时，预览入口可用，写入入口等待预览', async () => {
    const { controller } = await openSelected()
    let merge = controller.snapshot().merge
    expect(canPreview(merge)).toBe(true)
    expect(canApply(merge)).toBe(false)

    const source = readFileSync('src/lib/components/PhxNativeMerge.svelte', 'utf8')
    expect(source).toContain('disabled={busy || !canPreview(merge)}')
    expect(source).toContain('disabled={busy || !canApply(merge)}')

    expect(await controller.preview()).toBe(true)
    merge = controller.snapshot().merge
    expect(canPreview(merge)).toBe(true)
    expect(canApply(merge)).toBe(true)
    controller.dispose()
  })

  it('卡片只在自绘确认回调发真实写入，不使用原生弹窗、原生提示或硬编码颜色', () => {
    const source = readFileSync('src/lib/components/PhxNativeMerge.svelte', 'utf8')
    expect(source).toContain('bind:open={confirmOpen}')
    expect(source).toContain('onconfirm={applyConfirmed}')
    expect(source).toContain('bind:open={undoOpen}')
    expect(source).toContain('onconfirm={undoConfirmed}')
    expect(source.match(/controller\.confirmApply\([^)]*\)/g)).toEqual(['controller.confirmApply(true)'])
    expect(source.match(/controller\.confirmUndo\([^)]*\)/g)).toEqual(['controller.confirmUndo(true)'])
    expect(source).toContain('phxNativeMerge.status(id)')
    expect(source).toContain('phxNativeStack.list(id)')
    expect(source).not.toContain('invoke(')
    expect(source).not.toMatch(/\b(window\.)?(confirm|alert|prompt)\s*\(/)
    expect(source).not.toMatch(/\btitle=/)
    expect(source).not.toContain('new Audio')
    expect(source).not.toMatch(/#[0-9a-fA-F]{3,8}\b/)
    expect(source).not.toMatch(/rgba?\(/)
  })
})
