import type {
  MergeError as NativeMergeWireError,
  MergeErrorContext,
  MergeErrorDisposition,
  PhxNativeMergeApplyResult,
  PhxNativeMergePreview,
  PhxNativeMergeStatus,
  PhxNativeMergeUndoResult
} from './ipc'
import {
  isNativeMergeOperationId,
  newNativeMergeOperationId,
  parseMergeError
} from './ipc'

/**
 * 同模板溢出合并的纯界面状态机。它只守卫“显示哪个真实应答、何时允许发下一条命令”，
 * 不判断模板资格、不计算 moved/after，更不持有或写入存档。
 *
 * `blockedProfiles` 是当前状态对象内的客户端止损，模拟后端尚缺的恢复闸门；
 * 它不是跨窗口/重启的持久锁。真正的写拒绝与崩溃恢复仍须由 Rust 事务补齐。
 */
export type MergeOperation = 'status' | 'preview' | 'apply' | 'undo'

export interface MergeDraft {
  role: string
  targetId: string
  sourceId: string
}

export type MergeErrorPolicy =
  | 'read' | 'refused' | 'rolled_back' | 'committed' | 'conflict' | 'critical'

export interface MergeError {
  code: string
  operation: MergeOperation
  policy: MergeErrorPolicy
  requiresRefresh: boolean
  /** 以下字段仅在 Rust 返回完整结构化错误时存在；旧字符串错误保持旧形状。 */
  disposition?: MergeErrorDisposition
  stage?: string
  operationId?: string
  message?: string
  context?: MergeErrorContext
}

export interface MergeRequest {
  id: number
  profileId: string
  epoch: number
  operation: MergeOperation
  /** status/undo 为空；preview/apply 是发出命令那一刻的选择快照。 */
  draft: MergeDraft | null
  /** 仅 apply 携带：必须原样对应已展示给用户的真实预览。 */
  preview: PhxNativeMergePreview | null
  /** apply/undo 的幂等身份；status/preview 为 null。重试须复用该值。 */
  operationId: string | null
}

export interface ShownPreview {
  requestId: number
  draft: MergeDraft
  value: PhxNativeMergePreview
}

export interface MergeState {
  profileId: string
  epoch: number
  nextRequestId: number
  profileSha256: string | null
  undoAvailable: boolean
  /** 任何命令结束后都要重新读 status；写成功后也须先确认该档，才重新开放撤回。 */
  refreshRequired: boolean
  pending: MergeRequest | null
  draft: MergeDraft
  preview: ShownPreview | null
  applied: PhxNativeMergeApplyResult | null
  undone: PhxNativeMergeUndoResult | null
  error: MergeError | null
  /** 以下五项只镜像最近一次成功 status；不是本地 sticky 锁的一部分。 */
  recoveryRequired: boolean
  recoveryReason: string | null
  applyBlocked: boolean
  undoBlocked: boolean
  pendingUndoOperationId: string | null
  /** 真分叉结果：本状态对象内持续停写停撤回，直到丢弃状态；切档再回来仍锁定。 */
  writeLocked: boolean
  blockedProfiles: string[]
}

export type MergeReply<T> = { ok: true; value: T } | { ok: false; error: unknown }
export interface MergeTransition {
  state: MergeState
  request: MergeRequest | null
}

const EMPTY_DRAFT: MergeDraft = { role: '', targetId: '', sourceId: '' }
const SHA256 = /^[0-9a-f]{64}$/

const APPLY_REFUSED = new Set([
  'busy', 'not_current_profile', 'app_data_unavailable', 'database_unavailable',
  'profile_unreadable', 'profile_changed', 'gate_blocked', 'backup_failed',
  'backup_verify_failed', 'bad_role', 'item_id_invalid', 'same_item', 'invalid_count',
  'existing_count_out_of_range', 'inventory_shape_unknown', 'unsupported_item',
  'template_mismatch', 'template_unusable', 'metadata_mismatch', 'not_top_level',
  'has_children', 'target_full', 'source_would_empty', 'profile_json_invalid',
  'profile_span_lost', 'unsupported_scalar_encoding', 'plan_mismatch', 'template_changed',
  // Rust 仅在复读盘面仍与原文逐字节相同时返回 write_failed。
  'write_failed'
])
const UNDO_REFUSED = new Set([
  'busy', 'not_current_profile', 'app_data_unavailable', 'profile_unreadable'
])
const UNDO_CONFLICT = new Set([
  'nothing_to_undo', 'journal_invalid', 'undo_conflict', 'backup_unavailable', 'backup_corrupt'
])
const CRITICAL = new Set(['write_result_unknown', 'restore_failed', 'verify_after_restore_failed'])

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function nonEmpty(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0
}

function positiveInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0
}

function validSha(value: unknown): value is string {
  return typeof value === 'string' && SHA256.test(value)
}

export function sameDraft(a: MergeDraft, b: MergeDraft): boolean {
  return a.role === b.role && a.targetId === b.targetId && a.sourceId === b.sourceId
}

function validDraft(draft: MergeDraft): boolean {
  return nonEmpty(draft.role) && nonEmpty(draft.targetId) && nonEmpty(draft.sourceId)
    && draft.targetId !== draft.sourceId
}

/** 只做形状与算术自洽核对；不推导资格，也不以本地结果替换真实预览字段。 */
function validPreview(value: unknown, draft?: MergeDraft): value is PhxNativeMergePreview {
  if (!isRecord(value)) return false
  const max = value.maxCount
  const moved = value.moved
  const targetBefore = value.targetBefore
  const targetAfter = value.targetAfter
  const sourceBefore = value.sourceBefore
  const sourceAfter = value.sourceAfter
  if (!positiveInt(max) || !positiveInt(moved) || !positiveInt(targetBefore)
    || !positiveInt(targetAfter) || !positiveInt(sourceBefore)
    || !positiveInt(sourceAfter)) return false
  if (!nonEmpty(value.role) || !nonEmpty(value.templateId) || typeof value.itemName !== 'string'
    || !nonEmpty(value.targetId) || !nonEmpty(value.sourceId) || !nonEmpty(value.field)) return false
  if (draft && (value.role !== draft.role || value.targetId !== draft.targetId
    || value.sourceId !== draft.sourceId)) return false
  if (!validSha(value.beforeSha256) || !validSha(value.afterSha256)
    || !validSha(value.templateFingerprint) || !validSha(value.planDigest)
    || value.beforeSha256 === value.afterSha256) return false
  const tb = targetBefore
  const ta = targetAfter
  const sb = sourceBefore
  const sa = sourceAfter
  if (max < 2 || tb >= max || sb > max || moved <= 0 || ta !== max || sa <= 0) return false
  return ta === tb + moved && sa === sb - moved && tb + sb === ta + sa
}

function samePreview(a: PhxNativeMergePreview, b: PhxNativeMergePreview): boolean {
  const keys: (keyof PhxNativeMergePreview)[] = [
    'role', 'templateId', 'targetId', 'sourceId', 'field', 'maxCount', 'moved',
    'targetBefore', 'targetAfter', 'sourceBefore', 'sourceAfter', 'beforeSha256', 'afterSha256',
    'templateFingerprint', 'planDigest'
  ]
  // itemName 只是当前语言包的展示名，Rust 的 planDigest 有意不把它纳入执行绑定；
  // 语言包在预览与确认之间变化时，执行计划仍相同，回执保留原先展示值即可。
  return keys.every((key) => a[key] === b[key])
}

export function mergeErrorCode(error: unknown): string {
  let raw = ''
  const structured = parseMergeError(error)
  if (structured) {
    raw = structured.code.startsWith('native_merge:')
      ? structured.code.slice('native_merge:'.length)
      : structured.code
    return raw
  } else if (typeof error === 'string') raw = error
  else if (error instanceof Error) raw = error.message
  else if (isRecord(error) && typeof error.message === 'string') raw = error.message
  raw = raw.trim()
  const marker = 'native_merge:'
  const at = raw.lastIndexOf(marker)
  if (at >= 0) raw = raw.slice(at + marker.length)
  return raw.match(/^[a-z][a-z0-9_]{0,63}/)?.[0] ?? 'unknown'
}

function looksStructured(error: unknown): boolean {
  return isRecord(error) && ('disposition' in error || 'stage' in error
    || 'code' in error || 'context' in error)
}

function structuredError(error: NativeMergeWireError, operation: MergeOperation): MergeError {
  let policy: MergeErrorPolicy
  if (operation === 'status' || operation === 'preview') policy = 'read'
  else if (error.disposition === 'W0') policy = 'refused'
  else if (error.disposition === 'W1') policy = 'rolled_back'
  else if (error.disposition === 'W2') policy = 'committed'
  else policy = 'critical'
  return {
    // 旧分类器及状态消费者只认内部码；Rust wire 的 code 可能携带 native_merge: 前缀。
    code: mergeErrorCode(error), operation, policy, requiresRefresh: true, disposition: error.disposition,
    stage: error.stage, message: error.message,
    ...(error.operationId === undefined ? {} : { operationId: error.operationId }),
    ...(error.context === undefined ? {} : { context: { ...error.context } })
  }
}

export function classifyMergeError(operation: MergeOperation, error: unknown): MergeError {
  const parsed = parseMergeError(error)
  if (parsed) return structuredError(parsed, operation)
  if (looksStructured(error)) {
    // 形似新协议却缺字段/码不一致/处置非法：写与撤回无法证明“未写”，一律本地锁闭。
    return {
      code: 'invalid_merge_error', operation, requiresRefresh: true,
      policy: operation === 'status' || operation === 'preview' ? 'read' : 'critical'
    }
  }
  const code = mergeErrorCode(error)
  let policy: MergeErrorPolicy
  if (operation === 'status' || operation === 'preview') {
    policy = 'read'
  } else if (operation === 'apply' && CRITICAL.has(code) || CRITICAL.has(code)
    || code.endsWith('_rollback_skipped') || code.endsWith('_rollback_failed')) {
    policy = 'critical'
  } else if (operation === 'apply' && code.endsWith('_rolled_back')) {
    policy = 'rolled_back'
  } else if (operation === 'apply' && APPLY_REFUSED.has(code)) {
    policy = 'refused'
  } else if (operation === 'undo' && UNDO_REFUSED.has(code)) {
    policy = 'refused'
  } else if (operation === 'undo' && UNDO_CONFLICT.has(code)) {
    policy = 'conflict'
  } else {
    // 未列出的写失败码缺少已证实未写的依据，一律保守停写，直到重新读取状态。
    policy = 'critical'
  }
  return { code, operation, policy, requiresRefresh: true }
}

export function initialMergeState(profileId = ''): MergeState {
  return {
    profileId, epoch: 0, nextRequestId: 0, profileSha256: null, undoAvailable: false,
    refreshRequired: true, pending: null, draft: { ...EMPTY_DRAFT }, preview: null,
    applied: null, undone: null, error: null, recoveryRequired: false, recoveryReason: null,
    applyBlocked: false, undoBlocked: false, pendingUndoOperationId: null,
    writeLocked: false, blockedProfiles: []
  }
}

export function isProfileBlocked(state: MergeState, profileId = state.profileId): boolean {
  return state.blockedProfiles.includes(profileId)
}

export function canStatus(state: MergeState): boolean {
  return state.pending === null
}

export function canEditDraft(state: MergeState): boolean {
  return state.pending === null || state.pending.operation === 'preview'
}

export function hasCurrentPreview(state: MergeState): boolean {
  const shown = state.preview
  return shown !== null && state.profileSha256 !== null
    && shown.value.beforeSha256 === state.profileSha256 && sameDraft(shown.draft, state.draft)
}

export function canPreview(state: MergeState): boolean {
  return state.pending === null && !isProfileBlocked(state) && !state.refreshRequired
    && validDraft(state.draft) && state.profileSha256 !== null
    && !state.recoveryRequired && !state.applyBlocked
}

export function canApply(state: MergeState): boolean {
  return canPreview(state) && hasCurrentPreview(state)
}

export function canUndo(state: MergeState): boolean {
  return state.pending === null && !isProfileBlocked(state) && !state.refreshRequired
    && state.profileSha256 !== null && state.undoAvailable
    && !state.recoveryRequired && !state.undoBlocked
}

function issue(state: MergeState, operation: MergeOperation,
  draft: MergeDraft | null, preview: PhxNativeMergePreview | null,
  operationId: string | null = null): MergeTransition {
  const request: MergeRequest = {
    id: ++state.nextRequestId, profileId: state.profileId, epoch: state.epoch,
    operation, draft, preview, operationId
  }
  return { state: { ...state, pending: request }, request }
}

export function editDraft(state: MergeState, patch: Partial<MergeDraft>): MergeState {
  if (!canEditDraft(state)) return state
  const draft = { ...state.draft, ...patch }
  if (sameDraft(draft, state.draft)) return state
  const cancelsPreview = state.pending?.operation === 'preview'
  return {
    ...state, draft, preview: null, applied: null, undone: null, error: null,
    pending: cancelsPreview ? null : state.pending,
    nextRequestId: cancelsPreview ? state.nextRequestId + 1 : state.nextRequestId
  }
}

export function switchProfile(state: MergeState, profileId: string): MergeState {
  if (profileId === state.profileId) return state
  return {
    ...state, profileId, epoch: state.epoch + 1, nextRequestId: state.nextRequestId + 1,
    profileSha256: null, undoAvailable: false, refreshRequired: true, pending: null,
    draft: { ...EMPTY_DRAFT }, preview: null, applied: null, undone: null, error: null,
    recoveryRequired: false, recoveryReason: null, applyBlocked: false, undoBlocked: false,
    pendingUndoOperationId: null,
    writeLocked: isProfileBlocked(state, profileId)
  }
}

export function beginStatus(state: MergeState): MergeTransition {
  if (!canStatus(state)) return { state, request: null }
  return issue({ ...state, error: null }, 'status', null, null)
}

export function beginPreview(state: MergeState): MergeTransition {
  if (!canPreview(state)) return { state, request: null }
  const draft = { ...state.draft }
  return issue({ ...state, preview: null, applied: null, undone: null, error: null },
    'preview', draft, null)
}

export function beginApply(state: MergeState, confirmed: boolean, operationId?: string): MergeTransition {
  if (!confirmed || !canApply(state)) return { state, request: null }
  const identity = operationId ?? newNativeMergeOperationId()
  if (!isNativeMergeOperationId(identity)) return { state, request: null }
  return issue({ ...state, applied: null, undone: null, error: null },
    'apply', { ...state.draft }, state.preview!.value, identity)
}

export function beginUndo(state: MergeState, confirmed: boolean, operationId?: string): MergeTransition {
  if (!confirmed || !canUndo(state)) return { state, request: null }
  const pending = state.pendingUndoOperationId
  // UndoPending 只能由写入口记录的同一 ID 续做；显式改派会被后端以 undo_conflict 拒绝。
  if (pending !== null && operationId !== undefined && operationId !== pending) {
    return { state, request: null }
  }
  const identity = operationId ?? pending ?? newNativeMergeOperationId()
  if (!isNativeMergeOperationId(identity)) return { state, request: null }
  return issue({ ...state, undone: null, error: null }, 'undo', null, null, identity)
}

function isCurrent(state: MergeState, request: MergeRequest): boolean {
  const pending = state.pending
  return pending !== null && pending.id === request.id && pending.epoch === request.epoch
    && pending.profileId === request.profileId && pending.profileId === state.profileId
    && pending.operation === request.operation
}

function isBlockedCritical(error: MergeError): boolean {
  return error.policy === 'critical'
}

function reject(state: MergeState, request: MergeRequest, error: MergeError): MergeState {
  const critical = isBlockedCritical(error)
  const blocked = critical && !state.blockedProfiles.includes(request.profileId)
    ? [...state.blockedProfiles, request.profileId] : state.blockedProfiles
  return {
    ...state, pending: null, preview: null, applied: null, undone: null, error,
    undoAvailable: false, refreshRequired: true, writeLocked: state.writeLocked || critical,
    blockedProfiles: blocked
  }
}

function settleError(state: MergeState, request: MergeRequest, error: unknown): MergeState {
  return reject(state, request, classifyMergeError(request.operation, error))
}

/** 任何迟到/不匹配的应答原样忽略，不能清除当前请求或更新其基线。 */
export function settleStatus(state: MergeState, request: MergeRequest,
  reply: MergeReply<PhxNativeMergeStatus>): MergeState {
  if (!isCurrent(state, request) || request.operation !== 'status') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  if (!isRecord(v) || !validSha(v.profileSha256) || !nonEmpty(v.field)
    || typeof v.undoAvailable !== 'boolean'
    || typeof v.recoveryRequired !== 'boolean'
    || !(v.recoveryReason === null || typeof v.recoveryReason === 'string')
    || typeof v.applyBlocked !== 'boolean' || typeof v.undoBlocked !== 'boolean'
    || !(v.pendingUndoOperationId === null || isNativeMergeOperationId(v.pendingUndoOperationId))) {
    return reject(state, request, classifyMergeError('status', 'invalid_status_result'))
  }
  const same = state.profileSha256 === v.profileSha256
  return {
    ...state, pending: null, error: null, profileSha256: v.profileSha256,
    undoAvailable: v.undoAvailable, refreshRequired: false,
    recoveryRequired: v.recoveryRequired, recoveryReason: v.recoveryReason,
    applyBlocked: v.applyBlocked, undoBlocked: v.undoBlocked,
    pendingUndoOperationId: v.pendingUndoOperationId,
    preview: same ? state.preview : null,
    applied: same ? state.applied : null,
    undone: same ? state.undone : null,
    // 本地止损只增不减：status 再新也不能清除 writeLocked / blockedProfiles。
    writeLocked: state.writeLocked, blockedProfiles: state.blockedProfiles
  }
}

export function settlePreview(state: MergeState, request: MergeRequest,
  reply: MergeReply<PhxNativeMergePreview>): MergeState {
  if (!isCurrent(state, request) || request.operation !== 'preview') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  if (!request.draft || !validPreview(v, request.draft)
    || state.profileSha256 === null || v.beforeSha256 !== state.profileSha256) {
    return reject(state, request, classifyMergeError('preview', 'invalid_preview_result'))
  }
  return {
    ...state, pending: null, error: null,
    preview: { requestId: request.id, draft: { ...request.draft }, value: v }
  }
}

export function settleApply(state: MergeState, request: MergeRequest,
  reply: MergeReply<PhxNativeMergeApplyResult>): MergeState {
  if (!isCurrent(state, request) || request.operation !== 'apply') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  if (!isRecord(v) || !isRecord(v.preview) || !request.preview
    || !request.operationId || !isNativeMergeOperationId(v.operationId)
    || v.operationId !== request.operationId
    || typeof v.auditPending !== 'boolean'
    || !validPreview(v.preview) || !samePreview(v.preview, request.preview)
    || !nonEmpty(v.backupPath)) {
    return reject(state, request, classifyMergeError('apply', 'invalid_apply_result'))
  }
  const applied: PhxNativeMergeApplyResult = {
    preview: { ...request.preview }, backupPath: v.backupPath,
    operationId: v.operationId, auditPending: v.auditPending
  }
  return {
    ...state, pending: null, error: null, preview: null, undone: null,
    applied,
    profileSha256: request.preview.afterSha256, undoAvailable: false,
    refreshRequired: true
  }
}

export function settleUndo(state: MergeState, request: MergeRequest,
  reply: MergeReply<PhxNativeMergeUndoResult>): MergeState {
  if (!isCurrent(state, request) || request.operation !== 'undo') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  if (!isRecord(v) || !nonEmpty(v.role) || !nonEmpty(v.targetId) || !nonEmpty(v.sourceId)
    || !nonEmpty(v.field) || !positiveInt(v.restoredTargetCount)
    || !positiveInt(v.restoredSourceCount) || !validSha(v.profileSha256)
    || !request.operationId || !isNativeMergeOperationId(v.operationId)
    || v.operationId !== request.operationId
    || !isNativeMergeOperationId(v.applyOperationId)
    || typeof v.alreadyUndone !== 'boolean' || typeof v.auditPending !== 'boolean') {
    return reject(state, request, classifyMergeError('undo', 'invalid_undo_result'))
  }
  const undone: PhxNativeMergeUndoResult = {
    role: v.role,
    targetId: v.targetId,
    sourceId: v.sourceId,
    field: v.field,
    restoredTargetCount: v.restoredTargetCount,
    restoredSourceCount: v.restoredSourceCount,
    profileSha256: v.profileSha256,
    operationId: v.operationId,
    applyOperationId: v.applyOperationId,
    alreadyUndone: v.alreadyUndone,
    auditPending: v.auditPending
  }
  // 只展示真实撤回回执；不能由客户端把旧数量做减法或加法。
  return {
    ...state, pending: null, error: null, preview: null, applied: null, undone,
    profileSha256: undone.profileSha256, undoAvailable: false, refreshRequired: true
  }
}
