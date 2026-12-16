<script lang="ts">
  import { t } from '$lib/i18n/i18n.svelte'
  import {
    phxNativeStack,
    type PhxNativeStackApplyResult,
    type PhxNativeStackCandidate,
    type PhxNativeStackInventory,
    type PhxNativeStackPreview,
    type PhxNativeStackUndoResult
  } from '$lib/ipc'
  import PhxDialog from './PhxDialog.svelte'

  let { profileId }: { profileId: string } = $props()

  // ipc.ts 的 Rust 输出类型由接线负责人并行补齐；这里容忍字段暂时缺席并按不可撤回处理。
  type StackInventoryView = PhxNativeStackInventory & { undoAvailable?: boolean }
  type ErrorView = { text: string; critical: boolean }

  let inventory = $state<StackInventoryView | null>(null)
  let inputs = $state<Record<string, string>>({})
  let loading = $state(true)
  let failed = $state(false)
  let busy = $state(false)
  let error = $state('')
  let errorCritical = $state(false)
  let preview = $state<PhxNativeStackPreview | null>(null)
  let applied = $state<PhxNativeStackApplyResult | null>(null)
  let undone = $state<PhxNativeStackUndoResult | null>(null)
  let confirmOpen = $state(false)
  let undoOpen = $state(false)
  // 这三个计数器只用于异步应答归属，不是响应式状态；generation 每次切档递增。
  let generation = 0
  let opSeq = 0
  let loadSeq = 0

  const canUndo = $derived(inventory?.undoAvailable === true)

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

  function errView(e: unknown): ErrorView {
    const code = errorCode(e)
    // 任何回滚未完成/被跳过、恢复失败或写入后 journal 异常，都不能伪装成“原档未动”。
    if (
      code.includes('rollback_failed') ||
      code.includes('rollback_skipped') ||
      code.includes('restore_failed') ||
      code.includes('verify_after_restore_failed')
    )
      return { text: t('native.stack.err.unsafeState'), critical: true }
    if (code.includes('nothing_to_undo')) return { text: t('native.stack.err.nothingToUndo'), critical: false }
    if (code.includes('profile_changed') || code.includes('undo_conflict'))
      return { text: t('native.stack.err.changed'), critical: false }
    if (code.includes('backup_corrupt') || code.includes('backup_unavailable') || code.includes('backup_verify_failed'))
      return { text: t('native.stack.err.backupUnreadable'), critical: false }
    if (code.includes('no_change')) return { text: t('native.stack.err.noChange'), critical: false }
    if (code.includes('value_out_of_range')) return { text: t('native.stack.err.outOfRange'), critical: false }
    if (
      code.includes('inventory_shape_unknown') ||
      code.includes('template_unusable') ||
      code.includes('item_id_invalid') ||
      code.includes('item_not_found') ||
      code.includes('item_id_ambiguous') ||
      code.includes('unsupported_item') ||
      code.includes('not_top_level') ||
      code.includes('has_children') ||
      code.includes('bad_role')
    )
      return { text: t('native.stack.err.unsupported'), critical: false }
    if (code.includes('gate_blocked')) return { text: t('native.stack.err.blocked'), critical: false }
    if (code.includes('backup_failed')) return { text: t('native.stack.err.backupFailed'), critical: false }
    return { text: t('native.stack.err.generic'), critical: false }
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

  function adopt(inv: StackInventoryView): void {
    inventory = inv
    preview = null
    inputs = Object.fromEntries(inv.candidates.map((c) => [keyOf(c), String(c.count)]))
  }

  async function reload(id: string, showLoading = true): Promise<void> {
    const seq = ++loadSeq
    const gen = generation
    if (showLoading) loading = true
    failed = false
    try {
      const inv = await phxNativeStack.list(id)
      if (seq !== loadSeq || !isCurrent(id, gen)) return
      adopt(inv)
      loading = false
    } catch {
      if (seq !== loadSeq || !isCurrent(id, gen)) return
      failed = true
      loading = false
    }
  }

  $effect(() => {
    const id = profileId
    // 换档即换代：旧档已发出的 IPC 不能写回新档的界面状态；两个确认框一律收起。
    generation += 1
    opSeq += 1
    loadSeq += 1
    inventory = null
    inputs = {}
    applied = null
    undone = null
    preview = null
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

  function editStarted(): void {
    if (busy) return
    preview = null
    applied = null
    undone = null
    if (!errorCritical) clearError()
  }

  async function previewCount(c: PhxNativeStackCandidate): Promise<void> {
    if (busy) return
    const raw = (inputs[keyOf(c)] ?? '').trim()
    if (!/^\d{1,7}$/.test(raw)) {
      clearError()
      error = t('native.stack.err.outOfRange')
      return
    }
    const n = Number(raw)
    if (!Number.isSafeInteger(n) || n < 1 || n > c.maxCount) {
      clearError()
      error = t('native.stack.err.outOfRange')
      return
    }
    const id = profileId
    const gen = generation
    const op = ++opSeq
    busy = true
    clearError()
    applied = null
    undone = null
    preview = null
    try {
      const next = await phxNativeStack.preview(id, c.role, c.itemId, n)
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
    if (!preview || busy) return
    confirmOpen = true
  }

  async function doApply(): Promise<void> {
    const p = preview
    if (!p || busy) return
    const id = profileId
    const gen = generation
    const op = ++opSeq
    let accepted = false
    confirmOpen = false
    busy = true
    clearError()
    try {
      const result = await phxNativeStack.apply(id, p.role, p.itemId, p.countAfter, p.beforeSha256)
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      accepted = true
      applied = result
      undone = null
      preview = null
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
    const id = profileId
    const gen = generation
    const op = ++opSeq
    undoOpen = false
    busy = true
    clearError()
    try {
      const result = await phxNativeStack.undo(id)
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      undone = result
      applied = null
      preview = null
      setUndoAvailable(false)
      await reload(id, false)
    } catch (e) {
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      // 任一撤回拒绝都意味着此前 list 给出的可撤回判断已经失效，重新核验前保持禁用。
      setUndoAvailable(false)
      showError(e)
    } finally {
      if (gen === generation && op === opSeq) busy = false
    }
  }

  const confirmBody = $derived(
    preview
      ? t('native.stack.confirmBody', {
          name: preview.itemName || preview.templateId,
          before: preview.countBefore,
          after: preview.countAfter,
          max: preview.maxCount
        })
      : ''
  )
</script>

<section class="native-stack">
  <div class="stack-head">
    <div>
      <div class="stack-title">{t('native.stack.title')}</div>
      <div class="stack-note">{t('native.stack.note')}</div>
    </div>
    <button type="button" class="wbtn ghost" disabled={busy || !canUndo} onclick={askUndo}>
      {t('native.write.undo')}
    </button>
  </div>

  <div class="stack-test">{t('native.write.testBadge')}</div>

  {#if error}
    <div class="notice err" class:critical={errorCritical} role="alert">{error}</div>
  {/if}

  {#if loading}
    <div class="stack-state" aria-live="polite">{t('native.stack.loading')}</div>
  {:else if failed}
    <div class="stack-state">
      <span>{t('native.stack.loadFailed')}</span>
      <button type="button" class="wbtn secondary" onclick={() => void reload(profileId)}>{t('native.stash.retry')}</button>
    </div>
  {:else if inventory}
    {#if applied}
      <div class="notice ok" role="status">
        <b>{t('native.stack.applied', { name: applied.preview.itemName || applied.preview.templateId, before: applied.preview.countBefore, after: applied.preview.countAfter })}</b>
        <span>{t('native.write.backupAt')}</span>
        <code>{applied.backupPath}</code>
      </div>
    {/if}
    {#if undone}
      <div class="notice ok" role="status"><b>{t('native.stack.undone', { count: undone.restoredCount })}</b></div>
    {/if}
    {#if preview}
      <div class="preview-box" role="status">
        <div class="preview-main">
          <span class="preview-tag">{t('native.write.previewTag')}</span>
          <b>{t('native.stack.title')}</b>
        </div>
        <div class="count-move">
          <b>{preview.itemName || preview.templateId}</b>
          <span class="mono">{preview.countBefore} → {preview.countAfter} · {t('native.stack.current', { count: preview.countAfter, max: preview.maxCount })}</span>
        </div>
        <div class="preview-foot">
          <span>{t('native.write.notWritten')}</span>
          <button type="button" class="wbtn primary" disabled={busy} onclick={askApply}>{t('native.write.askApply')}</button>
        </div>
      </div>
    {/if}

    {#if inventory.candidates.length === 0}
      <div class="stack-state">{t('native.stack.empty')}</div>
    {:else}
      <ul class="stack-list">
        {#each inventory.candidates as c (`${c.role}:${c.itemId}`)}
          <li class="stack-row">
            <div class="stack-info">
              <span class="card-top">
                <span class="role-chip">{roleName(c.role)}</span>
                <b class="card-name">{c.itemName || c.templateId}</b>
              </span>
              <span class="card-meta">{t('native.stack.current', { count: c.count, max: c.maxCount })}</span>
              <span class="item-id">{c.itemId}</span>
            </div>
            <div class="stack-edit">
              <input
                class="count-input mono"
                type="text"
                inputmode="numeric"
                autocomplete="off"
                aria-label={t('native.stack.editLabel', { name: c.itemName || c.templateId })}
                value={inputs[keyOf(c)] ?? ''}
                disabled={busy}
                oninput={(e) => {
                  inputs[keyOf(c)] = e.currentTarget.value
                  editStarted()
                }}
              />
              <span class="limit mono">/ {c.maxCount}</span>
              <button type="button" class="wbtn secondary" disabled={busy} onclick={() => void previewCount(c)}>
                {t('native.stack.preview')}
              </button>
            </div>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<PhxDialog
  bind:open={confirmOpen}
  heading={t('native.stack.confirmTitle')}
  text={confirmBody}
  confirmText={t('native.stack.confirmApply')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doApply()}
/>

<PhxDialog
  bind:open={undoOpen}
  heading={t('native.stack.undoTitle')}
  text={t('native.stack.undoBody')}
  confirmText={t('native.stack.undoConfirm')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doUndo()}
/>

<style>
  .native-stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 18px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .stack-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
  }
  .stack-title {
    font-size: 14px;
    font-weight: 650;
    color: var(--phx-text);
  }
  .stack-note {
    margin-top: 5px;
    max-width: 860px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--phx-text-2);
  }
  .stack-test {
    align-self: flex-start;
    padding: 3px 9px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .stack-state {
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
    font-family: var(--phx-font-mono);
    font-size: 11.5px;
    color: var(--phx-text-2);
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
  .preview-foot,
  .count-move,
  .card-top,
  .stack-edit {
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
  .count-move b,
  .card-name {
    overflow-wrap: anywhere;
  }
  .preview-foot {
    justify-content: space-between;
    color: var(--phx-text-2);
  }
  .stack-list {
    display: flex;
    flex-direction: column;
    gap: 7px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .stack-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 10px 12px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
  }
  .stack-info {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    font-size: 12.5px;
    color: var(--phx-text);
  }
  .role-chip {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    color: var(--phx-blue);
    background: var(--phx-blue-dim);
  }
  .card-meta,
  .item-id,
  .limit {
    font-size: 11.5px;
    color: var(--phx-text-2);
    overflow-wrap: anywhere;
  }
  .stack-edit {
    flex-shrink: 0;
    justify-content: flex-end;
  }
  .count-input {
    width: 92px;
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
  .count-input:focus-visible {
    border-color: var(--phx-blue);
  }
  .count-input:disabled {
    opacity: 0.55;
  }
  .limit {
    min-width: 56px;
  }
  @media (max-width: 760px) {
    .stack-row {
      align-items: stretch;
      flex-direction: column;
    }
    .stack-edit {
      justify-content: flex-start;
    }
  }
</style>
