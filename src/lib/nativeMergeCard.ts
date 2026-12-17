import type {
  PhxNativeMergeApplyResult,
  PhxNativeMergePreview,
  PhxNativeMergeStatus,
  PhxNativeMergeUndoResult,
  PhxNativeStackCandidate,
  PhxNativeStackInventory
} from './ipc'
import type { MessageKey } from './i18n/i18n.svelte'
import {
  beginApply,
  beginPreview,
  beginStatus,
  beginUndo,
  canEditDraft,
  editDraft,
  initialMergeState,
  settleApply,
  settlePreview,
  settleStatus,
  settleUndo,
  switchProfile,
  type MergeError,
  type MergeReply,
  type MergeRequest,
  type MergeState
} from './nativeMergeState'

/**
 * 最小合并卡片的无 DOM 控制器：只负责把真实命令回执交给 nativeMergeState，
 * 不推导合并资格或数量，不读写文件。界面只消费快照并调用这里的选择/预览/确认方法。
 */
export interface NativeMergeCardGateway {
  status(id: string): Promise<PhxNativeMergeStatus>
  preview(
    id: string,
    role: string,
    targetId: string,
    sourceId: string
  ): Promise<PhxNativeMergePreview>
  apply(
    id: string,
    role: string,
    targetId: string,
    sourceId: string,
    expectedBeforeSha256: string,
    expectedTemplateFingerprint: string,
    expectedPlanDigest: string,
    operationId: string
  ): Promise<PhxNativeMergeApplyResult>
  undo(id: string, operationId: string): Promise<PhxNativeMergeUndoResult>
  listStacks(id: string): Promise<PhxNativeStackInventory>
}

export type MergeCandidatesLoad = 'idle' | 'loading' | 'ready' | 'failed'

export interface NativeMergeCardSnapshot {
  merge: MergeState
  candidates: readonly PhxNativeStackCandidate[]
  candidatesLoad: MergeCandidatesLoad
}

const EMPTY_SELECTION = { role: '', targetId: '', sourceId: '' }

function candidateKey(candidate: PhxNativeStackCandidate): string {
  return `${candidate.role}:${candidate.itemId}`
}

/** 档案实体 id 只作为受控列表 key；异常重复回包按同 role+itemId 保留最后一条。 */
export function mergeCandidatesLastWins(
  candidates: readonly PhxNativeStackCandidate[]
): PhxNativeStackCandidate[] {
  const unique = new Map<string, PhxNativeStackCandidate>()
  for (const candidate of candidates) unique.set(candidateKey(candidate), { ...candidate })
  return [...unique.values()]
}

function sameSelection(a: MergeState['draft'], b: MergeState['draft']): boolean {
  return a.role === b.role && a.targetId === b.targetId && a.sourceId === b.sourceId
}

function emptySelection(draft: MergeState['draft']): boolean {
  return sameSelection(draft, EMPTY_SELECTION)
}

/** 预览/错误只映射为固定文案键；未知结构化错误按后端给出的处置级别保守显示。 */
export function mergeErrorKey(error: MergeError | null): MessageKey | null {
  if (!error) return null
  if (error.policy === 'critical' || error.disposition === 'W3') return 'native.merge.err.critical'
  if (error.policy === 'rolled_back' || error.disposition === 'W1') return 'native.merge.err.rolledBack'
  if (error.policy === 'committed' || error.disposition === 'W2') return 'native.merge.err.committed'
  if (error.code === 'busy') return 'native.merge.err.busy'
  if (error.code === 'nothing_to_undo') return 'native.merge.err.nothingToUndo'
  if (
    error.code === 'profile_changed' ||
    error.code === 'undo_conflict' ||
    error.code === 'plan_mismatch' ||
    error.code === 'template_changed' ||
    error.code === 'template_mismatch' ||
    error.code === 'not_current_profile'
  ) {
    return 'native.merge.err.stale'
  }
  if (
    error.code === 'app_data_unavailable' ||
    error.code === 'database_unavailable' ||
    error.code === 'profile_unreadable' ||
    error.code.startsWith('invalid_')
  ) {
    return 'native.merge.err.unavailable'
  }
  if (error.code.includes('backup') || error.code === 'journal_invalid') return 'native.merge.err.backup'
  if (
    error.code === 'gate_blocked' ||
    error.code === 'bad_role' ||
    error.code === 'item_id_invalid' ||
    error.code === 'same_item' ||
    error.code === 'invalid_count' ||
    error.code === 'existing_count_out_of_range' ||
    error.code === 'inventory_shape_unknown' ||
    error.code === 'unsupported_item' ||
    error.code === 'template_unusable' ||
    error.code === 'metadata_mismatch' ||
    error.code === 'not_top_level' ||
    error.code === 'has_children' ||
    error.code === 'target_full' ||
    error.code === 'source_would_empty' ||
    error.code === 'profile_json_invalid' ||
    error.code === 'profile_span_lost' ||
    error.code === 'unsupported_scalar_encoding'
  ) {
    return 'native.merge.err.unsupported'
  }
  return 'native.merge.err.generic'
}

export class NativeMergeCardController {
  private state: MergeState
  private candidates: PhxNativeStackCandidate[] = []
  private candidatesLoad: MergeCandidatesLoad = 'idle'
  private readonly listeners = new Set<(snapshot: NativeMergeCardSnapshot) => void>()
  private candidateToken = 0
  private disposed = false

  constructor(
    private readonly gateway: NativeMergeCardGateway,
    profileId = ''
  ) {
    this.state = initialMergeState(profileId)
  }

  snapshot(): NativeMergeCardSnapshot {
    return { merge: this.state, candidates: this.candidates, candidatesLoad: this.candidatesLoad }
  }

  subscribe(listener: (snapshot: NativeMergeCardSnapshot) => void): () => void {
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

  private accept(next: MergeState): boolean {
    if (this.disposed || next === this.state) return false
    this.state = next
    this.publish()
    return true
  }

  private async capture<T>(run: () => Promise<T>): Promise<MergeReply<T>> {
    try {
      return { ok: true, value: await run() }
    } catch (error) {
      return { ok: false, error }
    }
  }

  /** 切档即换代；旧档的候选、预览和迟到回执不能写进新档。 */
  async open(profileId: string): Promise<void> {
    if (this.disposed) return
    if (profileId !== this.state.profileId) {
      this.candidateToken += 1
      this.candidates = []
      this.candidatesLoad = 'idle'
      this.state = switchProfile(this.state, profileId)
      this.publish()
    }
    if (!profileId || this.state.pending !== null) return
    await Promise.all([this.refreshStatus(), this.refreshCandidates()])
  }

  async refreshStatus(): Promise<void> {
    if (this.disposed) return
    const transition = beginStatus(this.state)
    if (!transition.request) return
    const request = transition.request
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() => this.gateway.status(request.profileId))
    this.accept(settleStatus(this.state, request, reply))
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
      this.candidates = mergeCandidatesLastWins(reply.value.candidates)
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

  selectTarget(candidate: PhxNativeStackCandidate): void {
    if (!canEditDraft(this.state)) return
    const draft = this.state.draft
    const keepSource =
      draft.sourceId !== '' && draft.role === candidate.role && draft.sourceId !== candidate.itemId
    this.accept(
      editDraft(this.state, {
        role: candidate.role,
        targetId: candidate.itemId,
        sourceId: keepSource ? draft.sourceId : ''
      })
    )
  }

  selectSource(candidate: PhxNativeStackCandidate): void {
    if (!canEditDraft(this.state)) return
    const draft = this.state.draft
    if (draft.targetId === candidate.itemId && draft.role === candidate.role) return
    const keepTarget =
      draft.targetId !== '' && draft.role === candidate.role && draft.targetId !== candidate.itemId
    this.accept(
      editDraft(this.state, {
        role: candidate.role,
        targetId: keepTarget ? draft.targetId : '',
        sourceId: candidate.itemId
      })
    )
  }

  clearSelection(): void {
    if (!canEditDraft(this.state) || emptySelection(this.state.draft)) return
    this.accept(editDraft(this.state, { ...EMPTY_SELECTION }))
  }

  async preview(): Promise<boolean> {
    if (this.disposed) return false
    const transition = beginPreview(this.state)
    if (!transition.request?.draft) return false
    const request = transition.request
    const draft = request.draft
    if (!draft) return false
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() =>
      this.gateway.preview(request.profileId, draft.role, draft.targetId, draft.sourceId)
    )
    this.accept(settlePreview(this.state, request, reply))
    return this.state.preview?.requestId === request.id
  }

  private async afterWrite(
    request: MergeRequest,
    accepted: boolean
  ): Promise<void> {
    if (!accepted || this.state.profileId !== request.profileId || this.state.epoch !== request.epoch) return
    await this.refreshAll()
  }

  /** 仅由自绘确认弹层的确认动作以 confirmed=true 调用；发号与幂等身份由纯状态机生成。 */
  async confirmApply(confirmed: boolean): Promise<boolean> {
    if (this.disposed) return false
    const transition = beginApply(this.state, confirmed)
    const request = transition.request
    if (!request?.draft || !request.preview || !request.operationId) return false
    const { draft, preview, operationId } = request
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() =>
      this.gateway.apply(
        request.profileId,
        draft.role,
        draft.targetId,
        draft.sourceId,
        preview.beforeSha256,
        preview.templateFingerprint,
        preview.planDigest,
        operationId
      )
    )
    this.accept(settleApply(this.state, request, reply))
    const accepted = this.state.applied?.operationId === operationId
    await this.afterWrite(request, accepted)
    return accepted
  }

  /** 待续做撤回沿用 status 给出的操作 ID；普通撤回由状态机生成新 ID。 */
  async confirmUndo(confirmed: boolean): Promise<boolean> {
    if (this.disposed) return false
    const transition = beginUndo(this.state, confirmed)
    const request = transition.request
    if (!request?.operationId) return false
    const operationId = request.operationId
    this.state = transition.state
    this.publish()
    const reply = await this.capture(() =>
      this.gateway.undo(request.profileId, operationId)
    )
    this.accept(settleUndo(this.state, request, reply))
    const accepted = this.state.undone?.operationId === operationId
    await this.afterWrite(request, accepted)
    return accepted
  }
}
