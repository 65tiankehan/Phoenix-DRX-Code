import type {
  PhxNativeSplitApplyResult,
  PhxNativeSplitPlan,
  PhxNativeSplitStatus,
  PhxNativeSplitUndoResult,
  SplitError as NativeSplitWireError,
  SplitErrorContext,
  SplitErrorDisposition
} from './ipc'
import {
  isNativeSplitOperationId,
  newNativeSplitOperationId,
  parseSplitError
} from './ipc'

/**
 * 单来源拆叠的纯界面状态机。它不推导空格、模板资格、计数或新 ID，只校验真实回执与
 * 已展示计划的一致性，并守住“何时允许发下一条命令”。存档读取、写前备份、事务账本、
 * 回滚与恢复锁闭全部由 Rust 命令负责；这里的客户端止损不是持久锁。
 */
export type SplitOperation = 'status' | 'preview' | 'apply' | 'undo'

export interface SplitDraft {
  role: string
  sourceId: string
  /** 从来源叠拆出并放入新叠的正整数；0 表示尚未填写有效数量。 */
  newCount: number
}

export type SplitErrorPolicy =
  | 'read' | 'refused' | 'rolled_back' | 'committed' | 'conflict' | 'critical'

export interface SplitUiError {
  code: string
  operation: SplitOperation
  policy: SplitErrorPolicy
  requiresRefresh: boolean
  disposition?: SplitErrorDisposition
  stage?: string
  operationId?: string
  message?: string
  context?: SplitErrorContext
}

export interface SplitRequest {
  id: number
  profileId: string
  epoch: number
  operation: SplitOperation
  /** status/undo 为空；preview/apply 是发令时的来源与数量快照。 */
  draft: SplitDraft | null
  /** 仅 apply：用户看过并确认的真实计划。 */
  preview: PhxNativeSplitPlan | null
  /** apply/undo 幂等身份；重试须复用。 */
  operationId: string | null
  /** 仅 undo：发令时展示的写后哈希，绑定撤回目标，防止恢复覆盖后续新保存。 */
  expectedAfterSha256: string | null
}

export interface ShownSplitPreview {
  requestId: number
  draft: SplitDraft
  value: PhxNativeSplitPlan
}

export interface SplitState {
  profileId: string
  epoch: number
  nextRequestId: number
  profileSha256: string | null
  undoAvailable: boolean
  refreshRequired: boolean
  pending: SplitRequest | null
  draft: SplitDraft
  preview: ShownSplitPreview | null
  applied: PhxNativeSplitApplyResult | null
  undone: PhxNativeSplitUndoResult | null
  error: SplitUiError | null
  /** 以下五项只镜像最近一次成功 status。 */
  recoveryRequired: boolean
  recoveryReason: string | null
  applyBlocked: boolean
  undoBlocked: boolean
  pendingUndoOperationId: string | null
  /** 结果不明或损坏应答的本地止损；只增不减，直到丢弃状态。 */
  writeLocked: boolean
  blockedProfiles: string[]
}

export type SplitReply<T> = { ok: true; value: T } | { ok: false; error: unknown }
export interface SplitTransition {
  state: SplitState
  request: SplitRequest | null
}

const EMPTY_DRAFT: SplitDraft = { role: '', sourceId: '', newCount: 0 }
const SHA256 = /^[0-9a-f]{64}$/
const ITEM_ID = /^[0-9a-f]{24}$/

// 旧字符串拒绝仍可能来自迁移中的命令；只有明确列出“已证实未写”的码才能免于锁闭。
const APPLY_REFUSED = new Set([
  'busy', 'not_current_profile', 'app_data_unavailable', 'database_unavailable',
  'clock_unavailable', 'new_id_generation_failed', 'absolute_paths_required',
  'operation_id_invalid', 'operation_reused', 'transaction_pending', 'nothing_to_undo',
  'undo_conflict', 'stale_preview', 'template_changed', 'plan_mismatch',
  'plan_before_hash_mismatch', 'backup_failed', 'backup_verify_failed', 'write_failed',
  'bad_role', 'new_id_invalid', 'profile_json_invalid', 'inventory_shape_unknown',
  'item_id_invalid', 'item_id_ambiguous', 'new_id_collision', 'template_unusable',
  'amount_invalid', 'invalid_count', 'occupancy_unproven', 'no_empty_cell',
  'plan_digest_failed', 'profile_span_lost', 'unsupported_scalar_encoding',
  'plan_patch_failed', 'source_id_invalid', 'item_not_found', 'not_top_level',
  'has_children', 'unsupported_item', 'gate_blocked'
])
const UNDO_REFUSED = new Set([
  'busy', 'not_current_profile', 'app_data_unavailable', 'database_unavailable',
  'clock_unavailable', 'absolute_paths_required', 'operation_id_invalid',
  'operation_reused', 'transaction_pending', 'backup_failed', 'backup_verify_failed',
  'write_failed'
])
const UNDO_CONFLICT = new Set([
  'nothing_to_undo', 'undo_conflict', 'stale_preview', 'not_current_profile',
  'profile_changed'
])

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function nonEmpty(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0
}

function positiveInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0
}

function nonNegativeInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
}

function validSha(value: unknown): value is string {
  return typeof value === 'string' && SHA256.test(value)
}

function sameDraft(a: SplitDraft, b: SplitDraft): boolean {
  return a.role === b.role && a.sourceId === b.sourceId && a.newCount === b.newCount
}

function validDraft(draft: SplitDraft): boolean {
  return nonEmpty(draft.role) && nonEmpty(draft.sourceId) && positiveInt(draft.newCount)
}

/**
 * 只做线形、边界与算术自洽核对；不读取模板、不计算目标位置，也不以客户端结果替换回执。
 */
function validPreview(value: unknown, draft?: SplitDraft): value is PhxNativeSplitPlan {
  if (!isRecord(value)) return false
  if (!nonEmpty(value.rule) || !nonEmpty(value.role) || !nonEmpty(value.templateId)
    || typeof value.itemName !== 'string' || !nonEmpty(value.sourceId)
    || typeof value.newId !== 'string' || !ITEM_ID.test(value.newId)
    || !nonEmpty(value.field)) return false
  if (draft && (value.role !== draft.role || value.sourceId !== draft.sourceId
    || value.newCount !== draft.newCount)) return false
  const max = value.maxCount
  const before = value.sourceBefore
  const after = value.sourceAfter
  const moved = value.newCount
  if (!positiveInt(max) || !positiveInt(before) || !positiveInt(after)
    || !positiveInt(moved) || max < 2 || before > max || after <= 0
    || moved >= before) return false
  if (after !== before - moved) return false
  if (!nonNegativeInt(value.sourceX) || !nonNegativeInt(value.sourceY)
    || !nonNegativeInt(value.destinationX) || !nonNegativeInt(value.destinationY)
    || value.destinationR !== 0) return false
  if (value.newId === value.sourceId) return false
  if (value.destinationX === value.sourceX && value.destinationY === value.sourceY) return false
  return validSha(value.beforeSha256) && validSha(value.templateFingerprint)
    && validSha(value.planDigest)
}

export function splitErrorCode(error: unknown): string {
  let raw = ''
  const structured = parseSplitError(error)
  if (structured) {
    return structured.code.startsWith('native_split:')
      ? structured.code.slice('native_split:'.length)
      : structured.code
  }
  if (typeof error === 'string') raw = error
  else if (error instanceof Error) raw = error.message
  else if (isRecord(error) && typeof error.message === 'string') raw = error.message
  raw = raw.trim()
  const match = [...raw.matchAll(/native_split(?:_txn)?:/g)].at(-1)
  if (match?.index !== undefined) raw = raw.slice(match.index + match[0].length)
  return raw.match(/^[a-z][a-z0-9_]{0,63}/)?.[0] ?? 'unknown'
}

function looksStructured(error: unknown): boolean {
  return isRecord(error) && ('disposition' in error || 'stage' in error
    || 'code' in error || 'context' in error)
}

function structuredError(error: NativeSplitWireError, operation: SplitOperation): SplitUiError {
  let policy: SplitErrorPolicy
  if (operation === 'status' || operation === 'preview') policy = 'read'
  else if (error.disposition === 'W0') policy = 'refused'
  else if (error.disposition === 'W1') policy = 'rolled_back'
  else if (error.disposition === 'W2') policy = 'committed'
  else policy = 'critical'
  return {
    code: splitErrorCode(error),
    operation,
    policy,
    requiresRefresh: true,
    disposition: error.disposition,
    stage: error.stage,
    message: error.message,
    ...(error.operationId === undefined ? {} : { operationId: error.operationId }),
    ...(error.context === undefined ? {} : { context: { ...error.context } })
  }
}

export function classifySplitError(operation: SplitOperation, error: unknown): SplitUiError {
  const parsed = parseSplitError(error)
  if (parsed) return structuredError(parsed, operation)
  if (looksStructured(error)) {
    return {
      code: 'invalid_split_error', operation, requiresRefresh: true,
      policy: operation === 'status' || operation === 'preview' ? 'read' : 'critical'
    }
  }
  const code = splitErrorCode(error)
  let policy: SplitErrorPolicy
  if (operation === 'status' || operation === 'preview') policy = 'read'
  else if (code === 'write_outcome_unknown' || code === 'recovery_required'
    || code.includes('recovery_required') || code.endsWith('rollback_failed')
    || code.endsWith('rollback_skipped') || code.endsWith('_unknown')) policy = 'critical'
  else if (code.endsWith('_rolled_back')) policy = 'rolled_back'
  else if (code === 'already_applied' || code.includes('audit_pending')) policy = 'committed'
  else if (operation === 'apply' && APPLY_REFUSED.has(code)) policy = 'refused'
  else if (operation === 'undo' && UNDO_REFUSED.has(code)) policy = 'refused'
  else if (operation === 'undo' && UNDO_CONFLICT.has(code)) policy = 'conflict'
  else policy = 'critical'
  return { code, operation, policy, requiresRefresh: true }
}

export function initialSplitState(profileId = ''): SplitState {
  return {
    profileId, epoch: 0, nextRequestId: 0, profileSha256: null, undoAvailable: false,
    refreshRequired: true, pending: null, draft: { ...EMPTY_DRAFT }, preview: null,
    applied: null, undone: null, error: null, recoveryRequired: false, recoveryReason: null,
    applyBlocked: false, undoBlocked: false, pendingUndoOperationId: null,
    writeLocked: false, blockedProfiles: []
  }
}

export function isSplitProfileBlocked(state: SplitState, profileId = state.profileId): boolean {
  return state.blockedProfiles.includes(profileId)
}

export function canSplitStatus(state: SplitState): boolean {
  return state.pending === null
}

export function canEditSplitDraft(state: SplitState): boolean {
  return state.pending === null || state.pending.operation === 'preview'
}

export function hasCurrentSplitPreview(state: SplitState): boolean {
  const shown = state.preview
  return shown !== null && state.profileSha256 !== null
    && shown.value.beforeSha256 === state.profileSha256 && sameDraft(shown.draft, state.draft)
}

export function canPreviewSplit(state: SplitState): boolean {
  return state.pending === null && !isSplitProfileBlocked(state) && !state.refreshRequired
    && validDraft(state.draft) && state.profileSha256 !== null
    && !state.recoveryRequired && !state.applyBlocked
}

export function canApplySplit(state: SplitState): boolean {
  return canPreviewSplit(state) && hasCurrentSplitPreview(state)
}

export function canUndoSplit(state: SplitState): boolean {
  return state.pending === null && !isSplitProfileBlocked(state) && !state.refreshRequired
    && state.profileSha256 !== null && state.undoAvailable
    && !state.recoveryRequired && !state.undoBlocked
}

function issue(
  state: SplitState,
  operation: SplitOperation,
  draft: SplitDraft | null,
  preview: PhxNativeSplitPlan | null,
  operationId: string | null = null,
  expectedAfterSha256: string | null = null
): SplitTransition {
  const request: SplitRequest = {
    id: ++state.nextRequestId, profileId: state.profileId, epoch: state.epoch,
    operation, draft, preview, operationId, expectedAfterSha256
  }
  return { state: { ...state, pending: request }, request }
}

export function editSplitDraft(state: SplitState, patch: Partial<SplitDraft>): SplitState {
  if (!canEditSplitDraft(state)) return state
  const draft = { ...state.draft, ...patch }
  if (sameDraft(draft, state.draft)) return state
  const cancelsPreview = state.pending?.operation === 'preview'
  return {
    ...state, draft, preview: null, applied: null, undone: null, error: null,
    pending: cancelsPreview ? null : state.pending,
    nextRequestId: cancelsPreview ? state.nextRequestId + 1 : state.nextRequestId
  }
}

export function switchSplitProfile(state: SplitState, profileId: string): SplitState {
  if (profileId === state.profileId) return state
  return {
    ...state, profileId, epoch: state.epoch + 1, nextRequestId: state.nextRequestId + 1,
    profileSha256: null, undoAvailable: false, refreshRequired: true, pending: null,
    draft: { ...EMPTY_DRAFT }, preview: null, applied: null, undone: null, error: null,
    recoveryRequired: false, recoveryReason: null, applyBlocked: false, undoBlocked: false,
    pendingUndoOperationId: null,
    writeLocked: isSplitProfileBlocked(state, profileId)
  }
}

export function beginSplitStatus(state: SplitState): SplitTransition {
  if (!canSplitStatus(state)) return { state, request: null }
  return issue({ ...state, error: null }, 'status', null, null)
}

export function beginSplitPreview(state: SplitState): SplitTransition {
  if (!canPreviewSplit(state)) return { state, request: null }
  const draft = { ...state.draft }
  return issue(
    { ...state, preview: null, applied: null, undone: null, error: null },
    'preview', draft, null
  )
}

export function beginSplitApply(
  state: SplitState,
  confirmed: boolean,
  operationId?: string
): SplitTransition {
  if (!confirmed || !canApplySplit(state)) return { state, request: null }
  const identity = operationId ?? newNativeSplitOperationId()
  if (!isNativeSplitOperationId(identity)) return { state, request: null }
  return issue(
    { ...state, applied: null, undone: null, error: null },
    'apply', { ...state.draft }, state.preview!.value, identity
  )
}

export function beginSplitUndo(
  state: SplitState,
  confirmed: boolean,
  operationId?: string
): SplitTransition {
  if (!confirmed || !canUndoSplit(state)) return { state, request: null }
  const pending = state.pendingUndoOperationId
  if (pending !== null && operationId !== undefined && operationId !== pending) {
    return { state, request: null }
  }
  const identity = operationId ?? pending ?? newNativeSplitOperationId()
  if (!isNativeSplitOperationId(identity) || state.profileSha256 === null) {
    return { state, request: null }
  }
  return issue(
    { ...state, undone: null, error: null }, 'undo', null, null, identity, state.profileSha256
  )
}

function isCurrent(state: SplitState, request: SplitRequest): boolean {
  const pending = state.pending
  return pending !== null && pending.id === request.id && pending.epoch === request.epoch
    && pending.profileId === request.profileId && pending.profileId === state.profileId
    && pending.operation === request.operation
}

function reject(state: SplitState, request: SplitRequest, error: SplitUiError): SplitState {
  const critical = error.policy === 'critical'
  const blocked = critical && !state.blockedProfiles.includes(request.profileId)
    ? [...state.blockedProfiles, request.profileId] : state.blockedProfiles
  return {
    ...state, pending: null, preview: null, applied: null, undone: null, error,
    undoAvailable: false, refreshRequired: true, writeLocked: state.writeLocked || critical,
    blockedProfiles: blocked
  }
}

function settleError(state: SplitState, request: SplitRequest, error: unknown): SplitState {
  return reject(state, request, classifySplitError(request.operation, error))
}

export function settleSplitStatus(
  state: SplitState,
  request: SplitRequest,
  reply: SplitReply<PhxNativeSplitStatus>
): SplitState {
  if (!isCurrent(state, request) || request.operation !== 'status') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  if (!isRecord(v) || !validSha(v.profileSha256) || !nonEmpty(v.field)
    || typeof v.undoAvailable !== 'boolean'
    || typeof v.recoveryRequired !== 'boolean'
    || !(v.recoveryReason === null || typeof v.recoveryReason === 'string')
    || typeof v.applyBlocked !== 'boolean' || typeof v.undoBlocked !== 'boolean'
    || !(v.pendingUndoOperationId === null || isNativeSplitOperationId(v.pendingUndoOperationId))) {
    return reject(state, request, classifySplitError('status', 'invalid_status_result'))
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
    writeLocked: state.writeLocked, blockedProfiles: state.blockedProfiles
  }
}

export function settleSplitPreview(
  state: SplitState,
  request: SplitRequest,
  reply: SplitReply<PhxNativeSplitPlan>
): SplitState {
  if (!isCurrent(state, request) || request.operation !== 'preview') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  if (!request.draft || !validPreview(v, request.draft)
    || state.profileSha256 === null || v.beforeSha256 !== state.profileSha256) {
    return reject(state, request, classifySplitError('preview', 'invalid_preview_result'))
  }
  return {
    ...state, pending: null, error: null,
    preview: { requestId: request.id, draft: { ...request.draft }, value: { ...v } }
  }
}

export function settleSplitApply(
  state: SplitState,
  request: SplitRequest,
  reply: SplitReply<PhxNativeSplitApplyResult>
): SplitState {
  if (!isCurrent(state, request) || request.operation !== 'apply') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  const plan = request.preview
  if (!isRecord(v) || !plan || !request.operationId
    || !isNativeSplitOperationId(v.operationId) || v.operationId !== request.operationId
    || typeof v.alreadyApplied !== 'boolean' || typeof v.auditPending !== 'boolean'
    || !nonEmpty(v.backupPath) || !validSha(v.beforeSha256) || !validSha(v.afterSha256)
    || !validSha(v.planDigest) || v.afterSha256 === v.beforeSha256
    || v.beforeSha256 !== plan.beforeSha256 || v.planDigest !== plan.planDigest
    || !positiveInt(v.sourceBefore) || !positiveInt(v.sourceAfter)
    || !positiveInt(v.newCount) || typeof v.newId !== 'string'
    || v.sourceBefore !== plan.sourceBefore || v.sourceAfter !== plan.sourceAfter
    || v.newCount !== plan.newCount || v.newId !== plan.newId) {
    return reject(state, request, classifySplitError('apply', 'invalid_apply_result'))
  }
  const applied: PhxNativeSplitApplyResult = {
    alreadyApplied: v.alreadyApplied,
    auditPending: v.auditPending,
    operationId: v.operationId,
    backupPath: v.backupPath,
    beforeSha256: v.beforeSha256,
    afterSha256: v.afterSha256,
    planDigest: v.planDigest,
    sourceBefore: v.sourceBefore,
    sourceAfter: v.sourceAfter,
    newCount: v.newCount,
    newId: v.newId
  }
  return {
    ...state, pending: null, error: null, preview: null, undone: null, applied,
    profileSha256: applied.afterSha256, undoAvailable: false, refreshRequired: true
  }
}

export function settleSplitUndo(
  state: SplitState,
  request: SplitRequest,
  reply: SplitReply<PhxNativeSplitUndoResult>
): SplitState {
  if (!isCurrent(state, request) || request.operation !== 'undo') return state
  if (!reply.ok) return settleError(state, request, reply.error)
  const v = reply.value as unknown
  if (!isRecord(v) || typeof v.alreadyUndone !== 'boolean'
    || typeof v.auditPending !== 'boolean'
    || !request.operationId || !isNativeSplitOperationId(v.operationId)
    || v.operationId !== request.operationId
    || !isNativeSplitOperationId(v.applyOperationId)
    || !validSha(v.restoredSha256) || request.expectedAfterSha256 === null
    || v.restoredSha256 === request.expectedAfterSha256) {
    return reject(state, request, classifySplitError('undo', 'invalid_undo_result'))
  }
  const undone: PhxNativeSplitUndoResult = {
    alreadyUndone: v.alreadyUndone,
    auditPending: v.auditPending,
    operationId: v.operationId,
    applyOperationId: v.applyOperationId,
    restoredSha256: v.restoredSha256
  }
  return {
    ...state, pending: null, error: null, preview: null, applied: null, undone,
    profileSha256: undone.restoredSha256, undoAvailable: false, refreshRequired: true
  }
}
