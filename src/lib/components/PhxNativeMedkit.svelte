<script lang="ts">
  import { t } from '$lib/i18n/i18n.svelte'
  import {
    phxNative,
    type PhxNativeScalarApplyResult,
    type PhxNativeScalarCandidate,
    type PhxNativeScalarInventory,
    type PhxNativeScalarPreview,
    type PhxNativeScalarUndoResult
  } from '$lib/ipc'
  import PhxDialog from './PhxDialog.svelte'

  let { profileId }: { profileId: string } = $props()

  type ErrorView = { text: string; critical: boolean }

  let inventory = $state<PhxNativeScalarInventory | null>(null)
  let drafts = $state<Record<string, string>>({})
  let loading = $state(true)
  let failed = $state(false)
  let busy = $state(false)
  let error = $state('')
  let errorCritical = $state(false)
  let preview = $state<PhxNativeScalarPreview | null>(null)
  let applied = $state<PhxNativeScalarApplyResult | null>(null)
  let undone = $state<PhxNativeScalarUndoResult | null>(null)
  let confirmOpen = $state(false)
  let undoOpen = $state(false)
  // 这三个计数器只用于异步应答归属，不是响应式状态；generation 每次切档递增。
  let generation = 0
  let opSeq = 0
  let loadSeq = 0

  const canUndo = $derived(inventory?.undoAvailable === true && !errorCritical)

  function keyOf(c: { role: string; itemId: string }): string {
    return `${c.role}:${c.itemId}`
  }

  function roleName(key: string): string {
    if (key === 'pmc') return t('native.role.pmc')
    if (key === 'scav') return t('native.role.scav')
    return key
  }

  function errView(e: unknown): ErrorView {
    const code = String((e as { message?: string } | null)?.message ?? e)
    // 任何回滚未完成/被跳过、恢复失败或恢复后复验失败，都不能伪装成“原档未动”。
    if (
      code.includes('rollback_failed') ||
      code.includes('rollback_skipped') ||
      code.includes('restore_failed') ||
      code.includes('verify_after_restore_failed')
    )
      return { text: t('native.stack.err.unsafeState'), critical: true }
    if (code.includes('nothing_to_undo')) return { text: t('native.write.err.nothingToUndo'), critical: false }
    if (code.includes('profile_changed') || code.includes('undo_conflict'))
      return { text: t('native.write.err.changed'), critical: false }
    if (code.includes('backup_corrupt') || code.includes('backup_unavailable') || code.includes('backup_verify_failed'))
      return { text: t('native.write.err.backupUnreadable'), critical: false }
    if (code.includes('value_out_of_range') || code.includes('existing_value_out_of_range'))
      return { text: t('native.write.err.outOfRange'), critical: false }
    if (code.includes('no_change')) return { text: t('native.write.err.noChange'), critical: false }
    if (code.includes('unsupported_item') || code.includes('item_not_found') || code.includes('item_id_ambiguous'))
      return { text: t('native.write.err.unsupported'), critical: false }
    if (code.includes('gate_blocked')) return { text: t('native.write.err.blocked'), critical: false }
    if (code.includes('backup_failed')) return { text: t('native.write.err.backupFailed'), critical: false }
    return { text: t('native.write.err.generic'), critical: false }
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

  function adopt(inv: PhxNativeScalarInventory): void {
    inventory = inv
    const next: Record<string, string> = {}
    for (const c of inv.candidates) next[keyOf(c)] = String(c.value)
    drafts = next
  }

  async function reload(id: string, showLoading = true): Promise<void> {
    const seq = ++loadSeq
    const gen = generation
    if (showLoading) loading = true
    failed = false
    try {
      const inv = await phxNative.scalarList(id)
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
    drafts = {}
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

  async function previewFor(c: PhxNativeScalarCandidate): Promise<void> {
    if (busy) return
    const text = (drafts[keyOf(c)] ?? '').trim()
    if (!/^\d+$/.test(text) || !Number.isSafeInteger(Number(text))) {
      clearError()
      error = t('native.write.err.integer')
      return
    }
    const next = Number(text)
    if (next < 0 || next > c.maxValue) {
      clearError()
      error = t('native.write.err.outOfRange')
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
      const p = await phxNative.scalarPreview(id, c.role, c.itemId, next)
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      preview = p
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
    if (!p || busy) return
    const id = profileId
    const gen = generation
    const op = ++opSeq
    let accepted = false
    confirmOpen = false
    busy = true
    clearError()
    try {
      const res = await phxNative.scalarApply(id, p.role, p.itemId, p.newValue, p.beforeSha256)
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      accepted = true
      applied = res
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
    if (busy || !canUndo || errorCritical) return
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
      const res = await phxNative.scalarUndo(id)
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      undone = res
      applied = null
      preview = null
      setUndoAvailable(false)
      await reload(id, false)
    } catch (e) {
      if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return
      // 任一撤回拒绝都意味着此前 list 给出的可撤回判断已经失效，重新核验前保持禁用。
      setUndoAvailable(false)
      preview = null
      showError(e)
    } finally {
      if (gen === generation && op === opSeq) busy = false
    }
  }

  const confirmHeading = $derived(preview ? t('native.write.confirmTitle') : '')
  const confirmBody = $derived(
    preview
      ? t('native.write.confirmBody', {
          name: preview.itemName || preview.templateId,
          old: preview.oldValue,
          next: preview.newValue
        })
      : ''
  )
</script>

<section class="native-medkit">
  <div class="med-head">
    <div>
      <div class="med-title">{t('native.write.title')}</div>
      <div class="med-note">{t('native.write.note')}</div>
    </div>
    <button type="button" class="wbtn ghost" disabled={busy || !canUndo} onclick={askUndo}>
      {t('native.write.undo')}
    </button>
  </div>

  <div class="med-test">{t('native.write.testBadge')}</div>

  {#if error}
    <div class="notice err" class:critical={errorCritical} role="alert">{error}</div>
  {/if}

  {#if loading}
    <div class="med-state" aria-live="polite">{t('native.write.loading')}</div>
  {:else if failed}
    <div class="med-state">
      <span>{t('native.write.loadFailed')}</span>
      <button type="button" class="wbtn secondary" onclick={() => void reload(profileId)}>{t('native.write.retry')}</button>
    </div>
  {:else if inventory}
    {#if applied}
      <div class="notice ok" role="status">
        <b>
          {t('native.write.applied', {
            name: applied.preview.itemName || applied.preview.templateId,
            old: applied.preview.oldValue,
            next: applied.preview.newValue
          })}
        </b>
        <span>{t('native.write.backupAt')}</span>
        <code>{applied.backupPath}</code>
      </div>
    {/if}
    {#if undone}
      <div class="notice ok" role="status">
        <b>{t('native.write.undone', { value: undone.restoredValue })}</b>
      </div>
    {/if}
    {#if preview}
      <div class="preview-box" role="status">
        <div class="preview-main">
          <span class="preview-tag">{t('native.write.previewTag')}</span>
          <b>{preview.itemName || preview.templateId}</b>
          <span class="preview-change">
            {t('native.write.change', { old: preview.oldValue, next: preview.newValue, max: preview.maxValue })}
          </span>
        </div>
        <div class="preview-foot">
          <span>{t('native.write.notWritten')}</span>
          <button type="button" class="wbtn primary" disabled={busy} onclick={askApply}>
            {t('native.write.askApply')}
          </button>
        </div>
      </div>
    {/if}

    {#if inventory.candidates.length === 0}
      <div class="med-state">{t('native.write.empty')}</div>
    {:else}
      <ul class="med-list">
        {#each inventory.candidates as c (keyOf(c))}
          <li class="med-row">
            <div class="med-info">
              <div class="med-name-line">
                <span class="role-chip">{roleName(c.role)}</span>
                <span class="med-name">{c.itemName || c.templateId}</span>
              </div>
              <span class="item-id">{c.itemId}</span>
            </div>
            <div class="med-edit">
              <label class="num-wrap">
                <span>{t('native.write.current', { value: c.value, max: c.maxValue })}</span>
                <input
                  class="num"
                  type="text"
                  inputmode="numeric"
                  autocomplete="off"
                  aria-label={t('native.write.newValueFor', { name: c.itemName || c.templateId })}
                  bind:value={drafts[keyOf(c)]}
                  oninput={editStarted}
                  disabled={busy}
                />
                <span class="max">/ {c.maxValue}</span>
              </label>
              <button type="button" class="wbtn secondary" disabled={busy} onclick={() => void previewFor(c)}>
                {t('native.write.preview')}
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
  heading={confirmHeading}
  text={confirmBody}
  confirmText={t('native.write.confirmApply')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doApply()}
/>

<PhxDialog
  bind:open={undoOpen}
  heading={t('native.write.undoTitle')}
  text={t('native.write.undoBody')}
  confirmText={t('native.write.undoConfirm')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doUndo()}
/>

<style>
  .native-medkit {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 18px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .med-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
  }
  .med-title {
    font-size: 14px;
    font-weight: 650;
    color: var(--phx-text);
  }
  .med-note {
    margin-top: 5px;
    max-width: 840px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--phx-text-2);
  }
  .med-test {
    align-self: flex-start;
    padding: 3px 9px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .med-state {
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
    gap: 10px;
    padding: 12px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-accent-dim);
  }
  .preview-main {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    font-size: 13px;
    color: var(--phx-text);
  }
  .preview-tag {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    color: var(--phx-accent);
    background: var(--phx-fill-quaternary);
  }
  .preview-change {
    font-family: var(--phx-font-mono);
    color: var(--phx-text-2);
  }
  .preview-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .med-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .med-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 10px 12px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
  }
  .med-info {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .med-name-line {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .role-chip {
    flex: none;
    padding: 1px 6px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 650;
    color: var(--phx-text-2);
    background: var(--phx-fill-quaternary);
  }
  .med-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    font-weight: 600;
    color: var(--phx-text);
  }
  .item-id {
    padding-left: 2px;
    font-family: var(--phx-font-mono);
    font-size: 10.5px;
    color: var(--phx-text-3);
  }
  .med-edit {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }
  .num-wrap {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .num {
    width: 64px;
    height: 30px;
    padding: 0 8px;
    border: none;
    border-radius: var(--phx-r-btn);
    outline: none;
    background: var(--phx-fill-quaternary);
    color: var(--phx-text);
    font-family: var(--phx-font-mono);
    font-size: 13px;
    font-weight: 600;
    text-align: right;
  }
  .num:focus-visible {
    box-shadow: 0 0 0 1.5px var(--phx-accent-mid);
  }
  .num:disabled {
    opacity: 0.45;
  }
  .max {
    font-family: var(--phx-font-mono);
    color: var(--phx-text-3);
  }
  .wbtn {
    height: 30px;
    padding: 0 13px;
    border: none;
    border-radius: var(--phx-r-btn);
    font-family: inherit;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
  }
  .wbtn.primary {
    background: var(--phx-accent);
    color: var(--phx-on-accent);
  }
  .wbtn.secondary {
    background: var(--phx-fill-quaternary);
    color: var(--phx-text);
  }
  .wbtn.ghost {
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .wbtn:not(:disabled):hover {
    filter: brightness(1.12);
  }
  .wbtn:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
