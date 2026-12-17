<script lang="ts">
  import { onDestroy } from 'svelte'
  import { t } from '$lib/i18n/i18n.svelte'
  import {
    phxNativeSplit,
    phxNativeStack,
    type PhxNativeStackCandidate
  } from '$lib/ipc'
  import {
    canApplySplit,
    canEditSplitDraft,
    canPreviewSplit,
    canUndoSplit,
    hasCurrentSplitPreview
  } from '$lib/nativeSplitState'
  import {
    NativeSplitCardController,
    splitErrorKey,
    type NativeSplitCardGateway,
    type NativeSplitCardSnapshot
  } from '$lib/nativeSplitCard'
  import PhxDialog from './PhxDialog.svelte'

  let { profileId }: { profileId: string } = $props()

  const gateway: NativeSplitCardGateway = {
    status: (id) => phxNativeSplit.status(id),
    preview: (id, role, sourceId, newCount) =>
      phxNativeSplit.preview(id, role, sourceId, newCount),
    apply: (
      id, role, sourceId, newId, newCount,
      expectedBeforeSha256, expectedTemplateFingerprint, expectedPlanDigest, operationId
    ) => phxNativeSplit.apply(
      id, role, sourceId, newId, newCount,
      expectedBeforeSha256, expectedTemplateFingerprint, expectedPlanDigest, operationId
    ),
    undo: (id, operationId, expectedAfterSha256) =>
      phxNativeSplit.undo(id, operationId, expectedAfterSha256),
    listStacks: (id) => phxNativeStack.list(id)
  }

  const controller = new NativeSplitCardController(gateway)
  let snapshot = $state<NativeSplitCardSnapshot>(controller.snapshot())
  let rawCount = $state('')
  let confirmOpen = $state(false)
  let undoOpen = $state(false)

  onDestroy(() => controller.dispose())

  $effect(() => {
    const id = profileId
    confirmOpen = false
    undoOpen = false
    rawCount = ''
    const unsubscribe = controller.subscribe((next) => {
      snapshot = next
    })
    void controller.open(id)
    return unsubscribe
  })

  const split = $derived(snapshot.split)
  const busy = $derived(split.pending !== null)
  const canPick = $derived(canEditSplitDraft(split))
  const preview = $derived(hasCurrentSplitPreview(split) ? split.preview!.value : null)
  const errorKey = $derived(splitErrorKey(split.error))
  const errorCritical = $derived(split.error?.policy === 'critical' || split.error?.disposition === 'W3')
  const undoReady = $derived(canUndoSplit(split))
  const initialLoading = $derived(
    snapshot.candidatesLoad === 'idle' ||
    snapshot.candidatesLoad === 'loading' ||
    (split.pending?.operation === 'status' && split.profileSha256 === null && !split.error && !split.writeLocked)
  )
  const showRecovery = $derived(
    !split.writeLocked && (split.recoveryRequired || split.applyBlocked || split.undoBlocked)
  )
  // 只有当前数量与上限都严格大于一时才值得展示；实际资格、新叠 ID 和空格仍由真实预览决定。
  const candidates = $derived(
    snapshot.candidates.filter((c) => c.count > 1 && c.maxCount > 1)
  )
  const selected = $derived(
    candidates.find((c) => split.draft.role === c.role && split.draft.sourceId === c.itemId)
  )

  function roleName(key: string): string {
    if (key === 'pmc') return t('native.role.pmc')
    if (key === 'scav') return t('native.role.scav')
    return key
  }

  function candidateName(c: PhxNativeStackCandidate): string {
    return c.itemName || c.templateId
  }

  function isSource(c: PhxNativeStackCandidate): boolean {
    return split.draft.role === c.role && split.draft.sourceId === c.itemId
  }

  function choose(c: PhxNativeStackCandidate): void {
    if (!canPick) return
    rawCount = ''
    controller.selectSource(c)
  }

  function clearChoice(): void {
    if (!canPick) return
    rawCount = ''
    controller.clearSelection()
  }

  function countInput(event: Event): void {
    const text = (event.currentTarget as HTMLInputElement).value
    rawCount = text
    const trimmed = text.trim()
    controller.setNewCount(/^[0-9]+$/.test(trimmed) ? Number(trimmed) : 0)
  }

  function askApply(): void {
    if (!preview || !canApplySplit(split)) return
    confirmOpen = true
  }

  function applyConfirmed(): void {
    confirmOpen = false
    void controller.confirmApply(true)
  }

  function askUndo(): void {
    if (!undoReady) return
    undoOpen = true
  }

  function undoConfirmed(): void {
    undoOpen = false
    void controller.confirmUndo(true)
  }
</script>

<section class="native-split">
  <div class="split-head">
    <div class="split-heading">
      <div class="split-title">{t('native.split.title')}</div>
      <div class="split-note">{t('native.split.note')}</div>
    </div>
    <div class="split-head-actions">
      <button type="button" class="wbtn ghost" disabled={busy} onclick={() => void controller.refreshAll()}>
        {t('native.split.refresh')}
      </button>
      <button type="button" class="wbtn ghost" disabled={busy || !undoReady} onclick={askUndo}>
        {split.pendingUndoOperationId
          ? t('native.split.continueUndo')
          : t('native.split.undo')}
      </button>
    </div>
  </div>

  <div class="split-test">{t('native.write.testBadge')}</div>

  {#if split.writeLocked}
    <div class="notice err critical" role="alert">{t('native.split.localLocked')}</div>
  {/if}
  {#if showRecovery}
    <div class="notice warn" role="status">
      {#if split.recoveryRequired}
        {t('native.split.recoveryNotice')}
      {:else if split.applyBlocked}
        {t('native.split.applyBlockedNotice')}
      {:else}
        {t('native.split.undoBlockedNotice')}
      {/if}
    </div>
  {/if}
  {#if errorKey}
    <div class="notice err" class:critical={errorCritical} role="alert">{t(errorKey)}</div>
  {/if}

  {#if initialLoading}
    <div class="split-state" aria-live="polite">{t('native.split.loading')}</div>
  {:else if snapshot.candidatesLoad === 'failed'}
    <div class="split-state">
      <span>{t('native.split.loadFailed')}</span>
      <button type="button" class="wbtn secondary" disabled={busy} onclick={() => void controller.refreshAll()}>
        {t('native.split.refresh')}
      </button>
    </div>
  {:else}
    {#if split.applied}
      <div class="notice ok" role="status">
        <b>{t('native.split.applied', {
          count: split.applied.newCount,
          newId: split.applied.newId
        })}</b>
        {#if split.applied.auditPending}
          <span>{t('native.split.auditPending')}</span>
        {/if}
        <span>{t('native.write.backupAt')}</span>
        <code>{split.applied.backupPath}</code>
      </div>
    {/if}
    {#if split.undone}
      <div class="notice ok" role="status">
        <b>{t('native.split.undone')}</b>
        {#if split.undone.auditPending}
          <span>{t('native.split.auditPending')}</span>
        {/if}
      </div>
    {/if}

    {#if preview}
      <div class="preview-box" role="status">
        <div class="preview-main">
          <span class="preview-tag">{t('native.write.previewTag')}</span>
          <b>{t('native.split.previewTitle')}</b>
        </div>
        <div class="preview-flow">
          {t('native.split.previewFlow', {
            name: preview.itemName || preview.templateId,
            sourceBefore: preview.sourceBefore,
            sourceAfter: preview.sourceAfter,
            newCount: preview.newCount,
            max: preview.maxCount,
            row: preview.destinationY + 1,
            column: preview.destinationX + 1
          })}
        </div>
        <div class="preview-foot">
          <span>{t('native.write.notWritten')}</span>
          <button type="button" class="wbtn primary" disabled={busy || !canApplySplit(split)} onclick={askApply}>
            {t('native.write.askApply')}
          </button>
        </div>
      </div>
    {/if}

    {#if candidates.length === 0}
      <div class="split-state">{t('native.split.empty')}</div>
    {:else}
      <div class="split-hint">{t('native.split.hint')}</div>
      <ul class="split-list">
        {#each candidates as c (`${c.role}:${c.itemId}`)}
          <li class="split-row">
            <div class="split-info">
              <span class="card-top">
                <span class="role-chip">{roleName(c.role)}</span>
                <b class="card-name">{candidateName(c)}</b>
                {#if isSource(c)}
                  <span class="pick-tag">{t('native.split.sourceTag')}</span>
                {/if}
              </span>
              <span class="card-meta">{t('native.stack.current', { count: c.count, max: c.maxCount })}</span>
              <span class="item-id">{c.itemId}</span>
            </div>
            <div class="split-actions">
              <button
                type="button"
                class="wbtn secondary"
                class:chosen={isSource(c)}
                aria-pressed={isSource(c)}
                disabled={!canPick}
                onclick={() => choose(c)}
              >
                {isSource(c) ? t('native.split.chosen') : t('native.split.choose')}
              </button>
            </div>
          </li>
        {/each}
      </ul>

      <div class="split-editor">
        {#if selected}
          <div class="split-selected">
            <span>{t('native.split.selected', { name: candidateName(selected) })}</span>
            <button type="button" class="wbtn ghost" disabled={!canPick} onclick={clearChoice}>
              {t('native.split.clear')}
            </button>
          </div>
          <div class="split-count">
            <span class="count-label">{t('native.split.countLabel')}</span>
            <input
              class="count-input mono"
              type="text"
              inputmode="numeric"
              autocomplete="off"
              aria-label={t('native.split.countLabel')}
              value={rawCount}
              disabled={!canPick}
              oninput={countInput}
            />
            <span class="limit">{t('native.split.rangeHint', { max: selected.count - 1 })}</span>
          </div>
        {:else}
          <div class="split-hint">{t('native.split.selectHint')}</div>
        {/if}
        <div class="split-foot">
          <button
            type="button"
            class="wbtn primary"
            disabled={busy || !canPreviewSplit(split)}
            onclick={() => void controller.preview()}
          >
            {t('native.split.preview')}
          </button>
        </div>
      </div>
    {/if}
  {/if}
</section>

<PhxDialog
  bind:open={confirmOpen}
  heading={t('native.split.confirmTitle')}
  text={preview
    ? t('native.split.confirmBody', {
        name: preview.itemName || preview.templateId,
        newCount: preview.newCount,
        sourceBefore: preview.sourceBefore,
        sourceAfter: preview.sourceAfter,
        row: preview.destinationY + 1,
        column: preview.destinationX + 1
      })
    : ''}
  confirmText={t('native.split.confirmApply')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={applyConfirmed}
/>

<PhxDialog
  bind:open={undoOpen}
  heading={t('native.split.undoTitle')}
  text={t('native.split.undoBody')}
  confirmText={t('native.split.undoConfirm')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={undoConfirmed}
/>

<style>
  .native-split {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .split-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }
  .split-heading {
    min-width: 0;
  }
  .split-head-actions,
  .split-actions,
  .split-foot,
  .split-selected,
  .split-count,
  .preview-main,
  .preview-foot,
  .card-top {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
  .split-head-actions {
    flex-shrink: 0;
    justify-content: flex-end;
  }
  .split-title {
    font-size: 14px;
    font-weight: 650;
    color: var(--phx-text);
  }
  .split-note,
  .split-hint {
    margin-top: 4px;
    max-width: 860px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--phx-text-2);
  }
  .split-hint {
    margin-top: 0;
  }
  .split-test {
    align-self: flex-start;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .split-state {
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
    padding: 12px;
    border-radius: var(--phx-r-btn);
    font-size: 12.5px;
    line-height: 1.5;
  }
  .notice.ok {
    color: var(--phx-green);
    background: var(--phx-green-dim);
  }
  .notice.warn {
    color: var(--phx-warn);
    background: var(--phx-warn-bg);
    box-shadow: inset 0 0 0 1px var(--phx-warn-bd);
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
    gap: 8px;
    padding: 12px 16px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-blue-dim);
    box-shadow: inset 0 0 0 1px var(--phx-blue);
    font-size: 12.5px;
    color: var(--phx-text);
  }
  .preview-tag {
    padding: 2px 6px;
    border-radius: 999px;
    font-size: 11px;
    color: var(--phx-blue);
    background: var(--phx-fill-tertiary);
  }
  .preview-flow {
    line-height: 1.6;
    overflow-wrap: anywhere;
  }
  .preview-foot {
    justify-content: space-between;
    color: var(--phx-text-2);
  }
  .split-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .split-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 16px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
  }
  .split-info,
  .split-editor {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
    font-size: 12.5px;
    color: var(--phx-text);
  }
  .split-actions {
    flex-shrink: 0;
    justify-content: flex-end;
  }
  .split-actions .chosen {
    color: var(--phx-blue);
    box-shadow: inset 0 0 0 1px var(--phx-blue);
  }
  .split-editor {
    padding: 12px 16px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
  }
  .split-selected {
    justify-content: space-between;
  }
  .split-count {
    gap: 10px;
  }
  .count-label,
  .limit {
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .count-input {
    width: 120px;
    padding: 6px 10px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-surface-1);
    box-shadow: inset 0 0 0 1px var(--phx-sep-strong);
    color: var(--phx-text);
    font-size: 13px;
  }
  .count-input:focus-visible {
    outline: none;
    box-shadow: inset 0 0 0 1px var(--phx-blue);
  }
  .count-input:disabled {
    opacity: 0.55;
  }
  .split-foot {
    justify-content: flex-end;
  }
  .role-chip,
  .pick-tag {
    padding: 2px 6px;
    border-radius: 999px;
    font-size: 11px;
  }
  .role-chip {
    color: var(--phx-blue);
    background: var(--phx-blue-dim);
  }
  .pick-tag {
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .card-name {
    overflow-wrap: anywhere;
  }
  .card-meta,
  .item-id {
    font-size: 11.5px;
    color: var(--phx-text-2);
    overflow-wrap: anywhere;
  }
  @media (max-width: 760px) {
    .split-head,
    .split-row {
      align-items: stretch;
      flex-direction: column;
    }
    .split-head-actions,
    .split-actions {
      justify-content: flex-start;
    }
  }
</style>
