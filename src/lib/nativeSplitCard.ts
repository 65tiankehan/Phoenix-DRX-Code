import type {
  PhxNativeSplitApplyResult,
  PhxNativeSplitPlan,
  PhxNativeSplitStatus,
  PhxNativeSplitUndoResult,
  PhxNativeStackCandidate,
  PhxNativeStackInventory
} from './ipc'
import type { MessageKey } from './i18n/i18n.svelte'
import {
  beginSplitApply,
  beginSplitPreview,
  beginSplitStatus,
  beginSplitUndo,
  canEditSplitDraft,
  editSplitDraft,
  initialSplitState,
  settleSplitApply,
  settleSplitPreview,
  settleSplitStatus,
  settleSplitUndo,
  switchSplitProfile,
  type SplitReply,
  type SplitRequest,
  type SplitState,
  type SplitUiError
} from './nativeSplitState'

/**
 * 最小拆叠卡片的无 DOM 控制器：只把真实回执交给 nativeSplitState，并把候选列表去重。
 * 它不选择空格、不生成新叠 ID、不计算前后数量，也不直接访问文件或 Tauri。
 */
export interface NativeSplitCardGateway {
  status(id: string): Promise<PhxNativeSplitStatus>
  preview(
    id: string,
    role: string,
    sourceId: string,
    newCount: number
  ): Promise<PhxNativeSplitPlan>
  apply(
    id: string,
    role: string,
    sourceId: string,
    newId: string,
    newCount: number,
    expectedBeforeSha256: string,
    expectedTemplateFingerprint: string,
    expectedPlanDigest: string,
    operationId: string
  ): Promise<PhxNativeSplitApplyResult>
  undo(
    id: string,
    operationId: string,
    expectedAfterSha256: string
  ): Promise<PhxNativeSplitUndoResult>
  listStacks(id: string): Promise<PhxNativeStackInventory>
}

export type SplitCandidatesLoad = 'idle' | 'loading' | 'ready' | 'failed'

export interface NativeSplitCardSnapshot {
  split: SplitState
  candidates: readonly PhxNativeStackCandidate[]
  candidatesLoad: SplitCandidatesLoad
}

function candidateKey(candidate: PhxNativeStackCandidate): string {
  return `${candidate.role}:${candidate.itemId}`
}

/** 异常重复回包按同 role+itemId 保留最后一条，只用于受控列表 key 与展示。 */
export function splitCandidatesLastWins(
  candidates: readonly PhxNativeStackCandidate[]
): PhxNativeStackCandidate[] {
  const unique = new Map<string, PhxNativeStackCandidate>()
  for (const candidate of candidates) unique.set(candidateKey(candidate), { ...candidate })
  return [...unique.values()]
}

/** 预览/错误只映射为固定多言语键；结构化处置级别优先于内部码。 */
export function splitErrorKey(error: SplitUiError | null): MessageKey | null {
  if (!error) return null
  if (error.policy === 'critical' || error.disposition === 'W3') return 'native.split.err.critical'
  if (error.policy === 'rolled_back' || error.disposition === 'W1') return 'native.split.err.rolledBack'
  if (error.policy === 'committed' || error.disposition === 'W2') return 'native.split.err.committed'
  if (error.code === 'busy') return 'native.split.err.busy'
  if (error.code === 'nothing_to_undo') return 'native.split.err.nothingToUndo'
  if (error.code === 'amount_invalid' || error.code === 'invalid_count') return 'native.split.err.amount'
  if (
    error.code === 'profile_changed' || error.code === 'undo_conflict'
    || error.code === 'operation_reused' || error.code === 'transaction_pending'
    || error.code === 'stale_preview' || error.code === 'plan_mismatch'
    || error.code === 'plan_before_hash_mismatch' || error.code === 'template_changed'
    || error.code === 'not_current_profile' || error.code === 'item_not_found'
    || error.code === 'new_id_collision'
  ) return 'native.split.err.stale'
  if (
    error.code === 'app_data_unavailable' || error.code === 'database_unavailable'
    || error.code === 'clock_unavailable' || error.code === 'profile_unreadable'
    || error.code === 'new_id_generation_failed' || error.code.startsWith('invalid_')
  ) return 'native.split.err.unavailable'
  if (error.code.includes('backup')) return 'native.split.err.backup'
  if (
    error.code === 'gate_blocked' || error.code === 'bad_role' || error.code === 'new_id_invalid'
    || error.code === 'profile_json_invalid' || error.code === 'inventory_shape_unknown'
    || error.code === 'item_id_invalid' || error.code === 'item_id_ambiguous'
    || error.code === 'template_unusable' || error.code === 'occupancy_unproven'
    || error.code === 'no_empty_cell' || error.code === 'profile_span_lost'
    || error.code === 'unsupported_scalar_encoding' || error.code === 'item_not_found'
    || error.code === 'not_top_level' || error.code === 'has_children'
    || error.code === 'unsupported_item'
  ) return 'native.split.err.unsupported'
  return 'native.split.err.generic'
}

export class NativeSplitCardController {
  private state: SplitState
  private candidates: PhxNativeStackCandidate[] = []
  private candidatesLoad: SplitCandidatesLoad = 'idle'
  private readonly listeners = new Set<(snapshot: NativeSplitCardSnapshot) => void>()
  private candidateToken = 0
  private disposed = false

  constructor(
    private readonly gateway: NativeSplitCardGateway,
    profileId = ''
  ) {
    this.state = initialSplitState(profileId)
  }

  snapshot(): NativeSplitCardSnapshot {
    return { split: this.state, candidates: this.candidates, candidatesLoad: this.candidatesLoad }
  }

  subscribe(listener: (snapshot: NativeSplitCardSnapshot) => void): () => void {
    if (this.disposed) return () => {}
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  dispose(): void {
    this.disposed = true
    this.candidateToken += 1
    this.listeners.clear()
  }

  private publish(): void {
    if (this.disposed) return
    const snapshot = this.snapshot()
    for (const listener of [...this.listeners]) listener(snapshot)
  }

  private accept(next: SplitState): boolean {
    if (this.disposed || next === this.state) return false
    this.state = next
    this.publish()
    return true
  }

  private async capture<T>(run: () => Promise<T>): Promise<SplitReply<T>> {
    try {
      return { ok: true, value: await run() }
    } catch (error) {
      return { ok: false, error }
    }
  }

  async open(profileId: string): Promise<void> {
    if (this.disposed) return
    if (profileId !== this.state.profileId) {
      this.candidateToken += 1
      this.candidates = []
      this.candidatesLoad = 'idle'
      this.state = switchSplitProfile(this.state, profileId)
      this.publish()
    }
    if (!profileId || this.state.pending !== null) return
    await this.refreshAll()
  }

  async refreshStatus(): Promise<void> {
    if (this.disposed) return
    const transition = beginSplitStatus(this.state)
    if (!transition.request) return
    const request = transition.request
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() => this.gateway.status(request.profileId))
    this.accept(settleSplitStatus(this.state, request, reply))
  }

  async refreshCandidates(): Promise<void> {
    if (this.disposed) return
    const id = this.state.profileId
    const token = ++this.candidateToken
    if (!id) {
      this.candidates = []
      this.candidatesLoad = 'idle'
      this.publish()
      return
    }
    this.candidatesLoad = 'loading'
    this.publish()
    const reply = await this.capture(() => this.gateway.listStacks(id))
    if (this.disposed || token !== this.candidateToken || this.state.profileId !== id) return
    if (reply.ok && Array.isArray(reply.value?.candidates)) {
      this.candidates = splitCandidatesLastWins(reply.value.candidates)
      this.candidatesLoad = 'ready'
    } else {
      this.candidates = []
      this.candidatesLoad = 'failed'
    }
    this.publish()
  }

  async refreshAll(): Promise<void> {
    await Promise.all([this.refreshStatus(), this.refreshCandidates()])
  }

  selectSource(candidate: PhxNativeStackCandidate): void {
    if (!canEditSplitDraft(this.state)) return
    const draft = this.state.draft
    if (draft.role === candidate.role && draft.sourceId === candidate.itemId) return
    this.accept(editSplitDraft(this.state, { role: candidate.role, sourceId: candidate.itemId, newCount: 0 }))
  }

  clearSelection(): void {
    if (!canEditSplitDraft(this.state)) return
    const draft = this.state.draft
    if (draft.role === '' && draft.sourceId === '' && draft.newCount === 0) return
    this.accept(editSplitDraft(this.state, { role: '', sourceId: '', newCount: 0 }))
  }

  /** 界面先把输入解析为正安全整数；非法或空输入传 0，仅用于禁用预览。 */
  setNewCount(newCount: number): void {
    if (!canEditSplitDraft(this.state)) return
    const normalized = Number.isSafeInteger(newCount) && newCount > 0 ? newCount : 0
    if (normalized === this.state.draft.newCount) return
    this.accept(editSplitDraft(this.state, { newCount: normalized }))
  }

  async preview(): Promise<boolean> {
    if (this.disposed) return false
    const transition = beginSplitPreview(this.state)
    const request = transition.request
    const draft = request?.draft
    if (!request || !draft) return false
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() =>
      this.gateway.preview(request.profileId, draft.role, draft.sourceId, draft.newCount)
    )
    this.accept(settleSplitPreview(this.state, request, reply))
    return this.state.preview?.requestId === request.id
  }

  private async afterWrite(request: SplitRequest, accepted: boolean): Promise<void> {
    if (!accepted || this.state.profileId !== request.profileId || this.state.epoch !== request.epoch) return
    await this.refreshAll()
  }

  /** 仅由自绘确认弹层的确认动作以 confirmed=true 调用。 */
  async confirmApply(confirmed: boolean): Promise<boolean> {
    if (this.disposed) return false
    const transition = beginSplitApply(this.state, confirmed)
    const request = transition.request
    if (!request?.draft || !request.preview || !request.operationId) return false
    const { draft, preview, operationId } = request
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() =>
      this.gateway.apply(
        request.profileId,
        draft.role,
        draft.sourceId,
        preview.newId,
        preview.newCount,
        preview.beforeSha256,
        preview.templateFingerprint,
        preview.planDigest,
        operationId
      )
    )
    this.accept(settleSplitApply(this.state, request, reply))
    const accepted = this.state.applied?.operationId === operationId
    await this.afterWrite(request, accepted)
    return accepted
  }

  /** 待续做撤回沿用 status 给出的操作 ID；并把撤回绑定到当前展示的写后哈希。 */
  async confirmUndo(confirmed: boolean): Promise<boolean> {
    if (this.disposed) return false
    const transition = beginSplitUndo(this.state, confirmed)
    const request = transition.request
    if (!request?.operationId || !request.expectedAfterSha256) return false
    const operationId = request.operationId
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() =>
      this.gateway.undo(request.profileId, operationId, request.expectedAfterSha256!)
    )
    this.accept(settleSplitUndo(this.state, request, reply))
    const accepted = this.state.undone?.operationId === operationId
    await this.afterWrite(request, accepted)
    return accepted
  }
}
