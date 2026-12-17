<script lang="ts">
  /**
   * 原生固定占地整叠迁移：同一组确认、备份、复验与撤回链路，v2 将来源从单件扩为整叠。
   *
   * 需要的 src/lib/ipc.ts 导出（字段逐一对应 native_move.rs 的 camelCase serde 输出）：
   *
   * export interface PhxNativeMoveCandidate {
   *   role: string; itemId: string; templateId: string; itemName: string
   *   width: number; height: number; x: number; y: number; stackCount: number
   * }
   * export interface PhxNativeMoveInventory {
   *   profileSha256: string; field: string; rule: string; candidates: PhxNativeMoveCandidate[]
   * }
   * export interface PhxNativeMovePreview {
   *   role: string; itemId: string; templateId: string; itemName: string
   *   width: number; height: number; stackCount: number
   *   fromX: number; fromY: number; toX: number; toY: number
   *   field: string; beforeSha256: string; afterSha256: string
   * }
   * export interface PhxNativeMoveApplyResult { preview: PhxNativeMovePreview; backupPath: string }
   * export interface PhxNativeMoveUndoResult {
   *   role: string; itemId: string; field: string
   *   restoredX: number; restoredY: number; profileSha256: string
   * }
   *
   * export const phxNativeMove = {
   *   list: (id: string): Promise<PhxNativeMoveInventory> =>
   *     invoke('native_move_list', { id }),
   *   preview: (id: string, role: string, itemId: string, toX: number, toY: number): Promise<PhxNativeMovePreview> =>
   *     invoke('native_move_preview', { id, role, itemId, toX, toY }),
   *   apply: (
   *     id: string, role: string, itemId: string, toX: number, toY: number, expectedBeforeSha256: string
   *   ): Promise<PhxNativeMoveApplyResult> =>
   *     invoke('native_move_apply', { id, role, itemId, toX, toY, expectedBeforeSha256 }),
   *   undo: (id: string): Promise<PhxNativeMoveUndoResult> =>
   *     invoke('native_move_undo', { id })
   * }
   *
   * 已同步九语的 native.move 键（以下为 zh-CN 文案；另复用现有 native.write.testBadge/backupAt/previewTag/
   * notWritten/askApply/cancel、native.role.pmc/scav，不新增开关）：
   *
   * native.move.title: 仓库整叠固定占地移动（实验）
   * native.move.note: 只移动同一角色仓库根内一叠未旋转、无子件且模板固定占地的普通整叠（也可只有一件），整叠原样迁移。只改它的位置坐标，保留物品编号、叠内数量、内容、旋转和占地，不交换、不拆分、不合并。写入前自动备份原档，写入后重新读取核对。本版整叠迁移已在隔离编辑器与隔离目标 5.0.0BE 完成单样本验收；原正式真实档仍只读，请只在隔离副本上试用。
   * native.move.loading: 正在读取可移动的固定占地整叠…
   * native.move.loadFailed: 读取可移动物品清单未成功。
   * native.move.retry: 重新读取
   * native.move.empty: 当前角色仓库根下没有满足固定占地、未旋转条件的普通整叠。
   * native.move.pickSource: 选作移动源
   * native.move.picked: 已选为移动源
   * native.move.sourceAt: 当前位置（{x}, {y}）· 模板固定占地 {width} × {height} · 整叠 {count} 件
   * native.move.targetTitle: 目标位置
   * native.move.targetHint: 输入仓库根网格中目标左上角的 x、y 坐标。占地沿用模板固定尺寸且不旋转；下方邻位只是快捷坐标，是否越界、与源重叠或被阻挡物占用，最终以后端预览为准。
   * native.move.targetX: 目标 x
   * native.move.targetY: 目标 y
   * native.move.targetXLabel: 「{name}」的目标横坐标 x
   * native.move.targetYLabel: 「{name}」的目标纵坐标 y
   * native.move.nearTitle: 源位置四周邻位（快捷填入，尚未证明空白）
   * native.move.nearLeft: 左侧（{x}, {y}）
   * native.move.nearRight: 右侧（{x}, {y}）
   * native.move.nearUp: 上方（{x}, {y}）
   * native.move.nearDown: 下方（{x}, {y}）
   * native.move.preview: 预览移动
   * native.move.planTitle: 待确认的移动计划
   * native.move.planMove: 「{name}」：（{fromX}, {fromY}） → （{toX}, {toY}）
   * native.move.planSize: 模板固定占地 {width} × {height}，不旋转 · 整叠 {count} 件原样保留
   * native.move.fieldLabel: 唯一改动字段
   * native.move.beforeHash: 写入前内容校验值
   * native.move.afterHash: 写入后内容校验值
   * native.move.confirmTitle: 确认移动这一整叠的位置？
   * native.move.confirmBody: 将把「{name}」的整叠 {count} 件从（{fromX}, {fromY}）移到（{toX}, {toY}），模板固定占地 {width} × {height}。只改该叠的 location.x/y 两个整数坐标，不改物品编号、占地、旋转、堆叠数量、内容或其他物品。写入前自动备份原档，写入后重新读取核对。
   * native.move.confirmApply: 确认移动
   * native.move.applied: 已写入并重新读取核对成功：「{name}」整叠 {count} 件：（{fromX}, {fromY}） → （{toX}, {toY}）。
   * native.move.undone: 已撤回上次移动，重新读取核对成功；位置恢复为（{x}, {y}）。
   * native.move.undo: 撤回上次移动
   * native.move.undoTitle: 撤回上次移动？
   * native.move.undoBody: 会把原档按移动前保留的备份整份换回并核对内容。若这之后存档又有变化，撤回会停止，不覆盖新进度。
   * native.move.undoConfirm: 撤回移动
   * native.move.err.unsafeState: 严重警告：写入后的复核、自动回滚或撤回恢复没有完成，存档可能只写入了一部分，也可能仍处于修改后的状态。请立即停止游戏和其他写入工具，不要反复重试；请在应用的备份列表中找到并保留此次操作前的备份，再核对当前存档。
   * native.move.err.nothingToUndo: 没有可撤回的移动。
   * native.move.err.undoConflict: 存档在这次移动之后又有变化，撤回已停止，不会覆盖新进度。请重新读取当前存档并核对。
   * native.move.err.changed: 存档在预览、移动或撤回之后有变化，请重新读取、预览后再操作。
   * native.move.err.backupUnreadable: 原档备份缺失或内容不一致，为安全起见没有继续。
   * native.move.err.noChange: 目标位置与当前位置相同，无需移动。
   * native.move.err.invalidCoordinate: 目标坐标要填写 0 到 1000 之间的整数。
   * native.move.err.outOfBounds: 目标位置超出该物品能放置的仓库根网格范围。
   * native.move.err.overlapsSource: 目标占地与移动源自身重叠，请换一个位置。
   * native.move.err.occupied: 目标占地与仓库已有物品重叠或被其占用。
   * native.move.err.occupancyUnproven: 仓库里还有无法证明运行时固定占地的物品，本次移动已停止。
   * native.move.err.rolledBack: 写入、复核或记录撤回点时没有完成，已按备份恢复并核对原档。请重新读取后再试。
   * native.move.err.writeFailed: 写入没有生效，原档内容与写入前一致。请重新读取后再试。
   * native.move.err.unsupported: 当前物品或位置不满足条件：须为同一角色仓库根下的普通整叠（可为叠内单件）、未旋转、无子件、模板固定占地且数量合法。
   * native.move.err.blocked: 这份存档或数据库没有通过版本识别，已停止写入。
   * native.move.err.backupFailed: 原档备份没有成功，本次没有写入。
   * native.move.err.busy: 另一个写入或撤回操作正在进行，请稍后再试。
   * native.move.err.generic: 操作没有成功，请重新读取这份存档并核对当前状态后再决定是否重试。
   */
  import { t } from '$lib/i18n/i18n.svelte'
  import {
    phxNativeMove,
    type PhxNativeMoveApplyResult,
    type PhxNativeMoveInventory,
    type PhxNativeMovePreview,
    type PhxNativeMoveUndoResult
  } from '$lib/ipc'
  import PhxDialog from './PhxDialog.svelte'

  let { profileId }: { profileId: string } = $props()

  type Candidate = PhxNativeMoveInventory['candidates'][number]
  type NearKey = 'left' | 'right' | 'up' | 'down'
  type NearSlot = { key: NearKey; x: number; y: number }
  type ErrorView = { text: string; critical: boolean }

  let inventory = $state<PhxNativeMoveInventory | null>(null)
  let loading = $state(true)
  let failed = $state(false)
  let busy = $state(false)
  let error = $state('')
  let errorCritical = $state(false)
  let selectedKey = $state('')
  let targetX = $state('')
  let targetY = $state('')
  let preview = $state<PhxNativeMovePreview | null>(null)
  let applied = $state<PhxNativeMoveApplyResult | null>(null)
  let undone = $state<PhxNativeMoveUndoResult | null>(null)
  let confirmOpen = $state(false)
  let undoOpen = $state(false)
  // 计数器只用于异步应答归属；generation 在换档时递增，旧档应答不得污染新档。
  let generation = 0
  let opSeq = 0
  let loadSeq = 0

  const selected = $derived(inventory?.candidates.find((c) => keyOf(c) === selectedKey) ?? null)
  const nearSlots = $derived(nearby(selected))
  const canUndo = $derived(
    inventory?.undoAvailable === true && typeof phxNativeMove.undo === 'function' && !errorCritical
  )
  const confirmBody = $derived(
    preview
      ? t('native.move.confirmBody', {
          name: preview.itemName || preview.templateId,
          fromX: preview.fromX,
          fromY: preview.fromY,
          toX: preview.toX,
          toY: preview.toY,
           width: preview.width,
           height: preview.height,
           count: preview.stackCount
        })
      : ''
  )

  function keyOf(c: { role: string; itemId: string }): string {
    return `${c.role}:${c.itemId}`
  }

  function roleName(key: string): string {
    if (key === 'pmc') return t('native.role.pmc')
    if (key === 'scav') return t('native.role.scav')
    return key
  }

  function errorCode(e: unknown): string {
    return String((e as { message?: string } | null)?.message ?? e)
  }

  function parseCoordinate(raw: string): number | null {
    const text = raw.trim()
    if (!/^\d{1,4}$/.test(text)) return null
    const n = Number(text)
    return Number.isSafeInteger(n) && n >= 0 && n <= 1000 ? n : null
  }

  function nearby(c: Candidate | null): NearSlot[] {
    if (!c) return []
    const slots: NearSlot[] = [
      { key: 'left', x: c.x - c.width, y: c.y },
      { key: 'right', x: c.x + c.width, y: c.y },
      { key: 'up', x: c.x, y: c.y - c.height },
      { key: 'down', x: c.x, y: c.y + c.height }
    ]
    // 这里只去掉必为负的坐标；前端没有完整阻挡表，空白与否只能由 native_move_preview 判定。
    return slots.filter((s) => s.x >= 0 && s.y >= 0 && s.x <= 1000 && s.y <= 1000)
  }

  function nearLabel(s: NearSlot): string {
    const params = { x: s.x, y: s.y }
    if (s.key === 'left') return t('native.move.nearLeft', params)
    if (s.key === 'right') return t('native.move.nearRight', params)
    if (s.key === 'up') return t('native.move.nearUp', params)
    return t('native.move.nearDown', params)
  }

  function errView(e: unknown): ErrorView {
    const code = errorCode(e)
    // 回滚/恢复未确认完成时保持警示，直到用户重读并确认，不能谎称原档完好。
    if (
      code.includes('rollback_failed') ||
      code.includes('rollback_skipped') ||
      code.includes('restore_failed') ||
      code.includes('verify_after_restore_failed')
    )
      return { text: t('native.move.err.unsafeState'), critical: true }
    if (code.includes('nothing_to_undo'))
      return { text: t('native.move.err.nothingToUndo'), critical: false }
    if (code.includes('undo_conflict'))
      return { text: t('native.move.err.undoConflict'), critical: false }
    if (code.includes('_rolled_back'))
      return { text: t('native.move.err.rolledBack'), critical: false }
    if (code.includes('profile_changed') || code.includes('not_current_profile'))
      return { text: t('native.move.err.changed'), critical: false }
    if (code.includes('backup_corrupt') || code.includes('backup_unavailable') || code.includes('backup_verify_failed'))
      return { text: t('native.move.err.backupUnreadable'), critical: false }
    if (code.includes('no_change')) return { text: t('native.move.err.noChange'), critical: false }
    if (code.includes('target_out_of_bounds'))
      return { text: t('native.move.err.outOfBounds'), critical: false }
    if (code.includes('target_overlaps_source'))
      return { text: t('native.move.err.overlapsSource'), critical: false }
    if (code.includes('target_occupied'))
      return { text: t('native.move.err.occupied'), critical: false }
    if (code.includes('occupancy_unproven'))
      return { text: t('native.move.err.occupancyUnproven'), critical: false }
    if (code.includes('backup_failed'))
      return { text: t('native.move.err.backupFailed'), critical: false }
    if (code.endsWith('native_move:write_failed'))
      return { text: t('native.move.err.writeFailed'), critical: false }
    if (code.includes('gate_blocked')) return { text: t('native.move.err.blocked'), critical: false }
    if (code.includes('busy')) return { text: t('native.move.err.busy'), critical: false }
    if (
      code.includes('inventory_shape_unknown') ||
      code.includes('template_unusable') ||
      code.includes('item_id_invalid') ||
      code.includes('item_not_found') ||
      code.includes('item_id_ambiguous') ||
      code.includes('unsupported_item') ||
      code.includes('unsupported_rotation') ||
      code.includes('layout_invalid') ||
      code.includes('has_children') ||
      code.includes('not_top_level') ||
      code.includes('bad_role') ||
      code.includes('profile_span_lost') ||
      code.includes('unsupported_scalar_encoding')
    )
      return { text: t('native.move.err.unsupported'), critical: false }
    return { text: t('native.move.err.generic'), critical: false }
  }

  function showError(e: unknown): void {
    const view = errView(e)
    error = view.text
    errorCritical = view.critical
  }

  function clearError(): void {
    error = ''
    errorCritical = false
  }

  function setUndoAvailable(value: boolean): void {
    if (inventory) inventory = { ...inventory, undoAvailable: value }
  }

  function isCurrent(id: string, gen: number): boolean {
    return gen === generation && id === profileId
  }

  function editStarted(): void {
    if (busy) return
    preview = null
    applied = null
    undone = null
    if (!errorCritical) clearError()
  }

  async function reload(id: string, showLoading = true): Promise<void> {
    const seq = ++loadSeq
    const gen = generation
    if (showLoading) loading = true
    failed = false
    try {
      const inv = await phxNativeMove.list(id)
      if (seq !== loadSeq || !isCurrent(id, gen)) return
      inventory = inv
      preview = null
      // 仅当旧选择已不在新清单时清空；成功移动后同一实例仍保留选中状态与最新坐标。
      if (selectedKey && !inv.candidates.some((c) => keyOf(c) === selectedKey)) {
        selectedKey = ''
        targetX = ''
        targetY = ''
      }
      loading = false
    } catch {
      if (seq !== loadSeq || !isCurrent(id, gen)) return
      failed = true
      loading = false
    }
  }

  $effect(() => {
    const id = profileId
    // 换档即换代：旧档的清单、预览、确认框、成功提示和撤回资格全部失效。
    generation += 1
    opSeq += 1
    loadSeq += 1
    inventory = null
    selectedKey = ''
    targetX = ''
    targetY = ''
    preview = null
    applied = null
    undone = null
    failed = false
    busy = false
    confirmOpen = false
    undoOpen = false
    clearError()
    if (!id) {
      loading = false
      return
    }
    loading = true
    void reload(id)
    return () => {
      loadSeq += 1
      opSeq += 1
    }
  })

  function retryLoad(): void {
    if (busy) return
    if (!errorCritical) clearError()
    void reload(profileId)
  }

  function selectSource(c: Candidate): void {
    if (busy || errorCritical) return
    const key = keyOf(c)
    if (key === selectedKey) return
    selectedKey = key
    targetX = ''
    targetY = ''
    preview = null
    applied = null
    undone = null
    clearError()
  }

  function chooseNear(slot: NearSlot): void {
    if (busy || errorCritical) return
    targetX = String(slot.x)
    targetY = String(slot.y)
    editStarted()
  }

  async function previewMove(): Promise<void> {
    if (busy || errorCritical) return
    const c = selected
    if (!c) return
    const x = parseCoordinate(targetX)
    const y = parseCoordinate(targetY)
    if (x === null || y === null) {
      clearError()
      error = t('native.move.err.invalidCoordinate')
      return
    }
    const id = profileId
    const gen = generation
    const op = ++opSeq
    busy = true
    clearError()
    preview = null
    applied = null
    undone = null
    try {
      const next = await phxNativeMove.preview(id, c.role, c.itemId, x, y)
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      preview = next
    } catch (e) {
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      showError(e)
    } finally {
      if (gen === generation && op === opSeq) busy = false
    }
  }

  function askApply(): void {
    if (!preview || busy || errorCritical) return
    confirmOpen = true
  }

  async function doApply(): Promise<void> {
    const p = preview
    if (!p || busy || errorCritical) return
    const id = profileId
    const gen = generation
    const op = ++opSeq
    let accepted = false
    confirmOpen = false
    busy = true
    clearError()
    try {
      // 只提交当前这张预览的角色、实例、目标与 beforeSha256；重新计算或换用其他哈希的入口不存在。
      const result = await phxNativeMove.apply(
        id,
        p.role,
        p.itemId,
        p.toX,
        p.toY,
        p.beforeSha256
      )
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      accepted = true
      applied = result
      preview = null
      undone = null
      setUndoAvailable(true)
      await reload(id, false)
    } catch (e) {
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen) || accepted) return
      preview = null
      showError(e)
      if (errorCritical) setUndoAvailable(false)
    } finally {
      if (gen === generation && op === opSeq) busy = false
    }
  }

  function askUndo(): void {
    if (busy || !canUndo) return
    undoOpen = true
  }

  async function doUndo(): Promise<void> {
    if (busy || !canUndo) return
    if (typeof phxNativeMove.undo !== 'function') {
      setUndoAvailable(false)
      undoOpen = false
      return
    }
    const id = profileId
    const gen = generation
    const op = ++opSeq
    undoOpen = false
    busy = true
    clearError()
    setUndoAvailable(false)
    try {
      const result = await phxNativeMove.undo(id)
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      undone = result
      applied = null
      preview = null
      await reload(id, false)
    } catch (e) {
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      // 冲突或其他拒绝都说明此前“可撤回”判断已失效；保留错误提示，重新操作前需重新核验。
      setUndoAvailable(false)
      preview = null
      showError(e)
    } finally {
      if (gen === generation && op === opSeq) busy = false
    }
  }
</script>

<section class="native-move" aria-busy={busy}>
  <div class="move-head">
    <div>
      <div class="move-title">{t('native.move.title')}</div>
      <div class="move-note">{t('native.move.note')}</div>
    </div>
    <button type="button" class="wbtn ghost" disabled={busy || !canUndo} onclick={askUndo}>
      {t('native.move.undo')}
    </button>
  </div>

  <div class="move-test">{t('native.write.testBadge')}</div>

  {#if error}
    <div class="notice err" class:critical={errorCritical} role="alert">{error}</div>
  {/if}

  {#if applied}
    <div class="notice ok" role="status">
      <b>{t('native.move.applied', {
        name: applied.preview.itemName || applied.preview.templateId,
        fromX: applied.preview.fromX,
        fromY: applied.preview.fromY,
        toX: applied.preview.toX,
        toY: applied.preview.toY,
        count: applied.preview.stackCount
      })}</b>
      <span>{t('native.write.backupAt')}</span>
      <code>{applied.backupPath}</code>
    </div>
  {/if}
  {#if undone}
    <div class="notice ok" role="status">
      <b>{t('native.move.undone', { x: undone.restoredX, y: undone.restoredY })}</b>
    </div>
  {/if}

  {#if loading}
    <div class="move-state" aria-live="polite">{t('native.move.loading')}</div>
  {:else if failed}
    <div class="move-state">
      <span>{t('native.move.loadFailed')}</span>
      <button type="button" class="wbtn secondary" disabled={busy} onclick={retryLoad}>
        {t('native.move.retry')}
      </button>
    </div>
  {:else if inventory}
    {#if inventory.candidates.length === 0}
      <div class="move-state">{t('native.move.empty')}</div>
    {:else}
      <ul class="move-list">
        {#each inventory.candidates as c (`${c.role}:${c.itemId}`)}
          <li>
            <button
              type="button"
              class="move-row"
              class:picked={selectedKey === keyOf(c)}
              aria-pressed={selectedKey === keyOf(c)}
              disabled={busy || errorCritical}
              onclick={() => selectSource(c)}
            >
              <span class="move-info">
                <span class="card-top">
                  <span class="role-chip">{roleName(c.role)}</span>
                  <b class="card-name">{c.itemName || c.templateId}</b>
                  {#if selectedKey === keyOf(c)}
                    <span class="picked-chip">{t('native.move.picked')}</span>
                  {/if}
                </span>
                <span class="card-meta">{t('native.move.sourceAt', {
                  x: c.x,
                  y: c.y,
                  width: c.width,
                  height: c.height,
                  count: c.stackCount
                })}</span>
                <span class="item-id">{c.itemId}</span>
              </span>
              <span class="pick-label">{t('native.move.pickSource')}</span>
            </button>
          </li>
        {/each}
      </ul>

      {#if selected}
        <div class="target-panel" role="group" aria-label={t('native.move.targetTitle')}>
          <div class="target-head">
            <b>{t('native.move.targetTitle')}</b>
            <span>{t('native.move.targetHint')}</span>
          </div>
          <div class="target-grid">
            <label class="coord-field">
              <span>{t('native.move.targetX')}</span>
              <input
                class="coord-input mono"
                type="text"
                inputmode="numeric"
                autocomplete="off"
                aria-label={t('native.move.targetXLabel', { name: selected.itemName || selected.templateId })}
                value={targetX}
                disabled={busy || errorCritical}
                oninput={(e) => {
                  targetX = e.currentTarget.value
                  editStarted()
                }}
              />
            </label>
            <label class="coord-field">
              <span>{t('native.move.targetY')}</span>
              <input
                class="coord-input mono"
                type="text"
                inputmode="numeric"
                autocomplete="off"
                aria-label={t('native.move.targetYLabel', { name: selected.itemName || selected.templateId })}
                value={targetY}
                disabled={busy || errorCritical}
                oninput={(e) => {
                  targetY = e.currentTarget.value
                  editStarted()
                }}
              />
            </label>
            <button
              type="button"
              class="wbtn secondary"
              disabled={busy || errorCritical}
              onclick={() => void previewMove()}
            >
              {t('native.move.preview')}
            </button>
          </div>
          {#if nearSlots.length > 0}
            <div class="near-box">
              <span class="near-title">{t('native.move.nearTitle')}</span>
              <div class="near-list">
                {#each nearSlots as slot (slot.key)}
                  <button
                    type="button"
                    class="wbtn ghost"
                    disabled={busy || errorCritical}
                    onclick={() => chooseNear(slot)}
                  >
                    {nearLabel(slot)}
                  </button>
                {/each}
              </div>
            </div>
          {/if}
        </div>
      {/if}
    {/if}
  {/if}

  {#if preview}
    <div class="preview-box" role="status">
      <div class="preview-main">
        <span class="preview-tag">{t('native.write.previewTag')}</span>
        <b>{t('native.move.planTitle')}</b>
      </div>
      <div class="plan-main">
        <b>{t('native.move.planMove', {
          name: preview.itemName || preview.templateId,
          fromX: preview.fromX,
          fromY: preview.fromY,
          toX: preview.toX,
          toY: preview.toY
        })}</b>
        <span>{t('native.move.planSize', { width: preview.width, height: preview.height, count: preview.stackCount })}</span>
      </div>
      <dl class="digest-list">
        <div class="digest-line">
          <dt>{t('native.move.fieldLabel')}</dt>
          <dd><code>{preview.field}</code></dd>
        </div>
        <div class="digest-line">
          <dt>{t('native.move.beforeHash')}</dt>
          <dd><code>{preview.beforeSha256}</code></dd>
        </div>
        <div class="digest-line">
          <dt>{t('native.move.afterHash')}</dt>
          <dd><code>{preview.afterSha256}</code></dd>
        </div>
      </dl>
      <div class="preview-foot">
        <span>{t('native.write.notWritten')}</span>
        <button type="button" class="wbtn primary" disabled={busy || errorCritical} onclick={askApply}>
          {t('native.write.askApply')}
        </button>
      </div>
    </div>
  {/if}
</section>

<PhxDialog
  bind:open={confirmOpen}
  heading={t('native.move.confirmTitle')}
  text={confirmBody}
  confirmText={t('native.move.confirmApply')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doApply()}
/>

<PhxDialog
  bind:open={undoOpen}
  heading={t('native.move.undoTitle')}
  text={t('native.move.undoBody')}
  confirmText={t('native.move.undoConfirm')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doUndo()}
/>

<style>
  .native-move {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 18px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .move-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
  }
  .move-title {
    font-size: 14px;
    font-weight: 650;
    color: var(--phx-text);
  }
  .move-note {
    margin-top: 5px;
    max-width: 860px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--phx-text-2);
  }
  .move-test {
    align-self: flex-start;
    padding: 3px 9px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .move-state {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
    font-size: 13px;
    color: var(--phx-text-2);
  }
  .notice {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    border-radius: var(--phx-r-btn);
    font-size: 12.5px;
    line-height: 1.5;
  }
  .notice.ok {
    color: var(--phx-green);
    background: var(--phx-green-dim);
  }
  .notice.err {
    color: var(--phx-danger);
    background: var(--phx-danger-bg);
  }
  .notice.err.critical {
    box-shadow: inset 0 0 0 1px var(--phx-danger);
    font-weight: 600;
  }
  .notice code {
    overflow-wrap: anywhere;
    word-break: break-all;
    font-family: var(--phx-font-mono);
    font-size: 11.5px;
    color: var(--phx-text-2);
    user-select: text;
  }
  .move-list {
    display: flex;
    flex-direction: column;
    gap: 7px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .move-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    width: 100%;
    padding: 10px 12px;
    border: none;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .move-row:hover:not(:disabled) {
    background: var(--phx-fill-secondary);
  }
  .move-row.picked {
    background: var(--phx-blue-dim);
    box-shadow: inset 0 0 0 1px var(--phx-blue);
  }
  .move-row:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .move-info {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 3px;
    min-width: 0;
    font-size: 12.5px;
    color: var(--phx-text);
  }
  .card-top {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
  .card-name {
    overflow-wrap: anywhere;
  }
  .role-chip {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    color: var(--phx-blue);
    background: var(--phx-blue-dim);
  }
  .picked-chip {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    color: var(--phx-green);
    background: var(--phx-green-dim);
  }
  .card-meta,
  .item-id {
    font-size: 11.5px;
    color: var(--phx-text-2);
    overflow-wrap: anywhere;
  }
  .pick-label {
    flex-shrink: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--phx-blue);
  }
  .target-panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
  }
  .target-head {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--phx-text-2);
  }
  .target-head b {
    font-size: 13px;
    color: var(--phx-text);
  }
  .target-grid {
    display: flex;
    align-items: flex-end;
    flex-wrap: wrap;
    gap: 10px;
  }
  .coord-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .coord-input {
    width: 110px;
    height: 32px;
    padding: 0 9px;
    border: 1px solid var(--phx-sep-strong);
    border-radius: var(--phx-r-btn);
    outline: none;
    background: var(--phx-fill-secondary);
    color: var(--phx-text);
    font-family: var(--phx-font-mono);
    font-size: 12.5px;
    text-align: right;
  }
  .coord-input:focus-visible {
    border-color: var(--phx-blue);
  }
  .coord-input:disabled {
    opacity: 0.55;
  }
  .near-box {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .near-title {
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--phx-text-2);
  }
  .near-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .preview-box {
    display: flex;
    flex-direction: column;
    gap: 9px;
    padding: 12px 14px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-blue-dim);
    box-shadow: inset 0 0 0 1px var(--phx-blue);
    font-size: 12.5px;
    color: var(--phx-text);
  }
  .preview-main,
  .preview-foot {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
  .preview-tag {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    color: var(--phx-blue);
    background: var(--phx-fill-tertiary);
  }
  .plan-main {
    display: flex;
    flex-direction: column;
    gap: 4px;
    line-height: 1.55;
  }
  .plan-main b {
    overflow-wrap: anywhere;
  }
  .plan-main span {
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .digest-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
  }
  .digest-line {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    font-size: 12px;
  }
  .digest-line dt {
    color: var(--phx-text-2);
  }
  .digest-line dd {
    min-width: 0;
    margin: 0;
  }
  .digest-line code {
    display: block;
    overflow-wrap: anywhere;
    word-break: break-all;
    font-family: var(--phx-font-mono);
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--phx-text);
    user-select: text;
  }
  .preview-foot {
    justify-content: space-between;
    color: var(--phx-text-2);
  }
  @media (max-width: 760px) {
    .move-row {
      align-items: flex-start;
      flex-direction: column;
    }
    .move-head {
      flex-wrap: wrap;
    }
  }
</style>
