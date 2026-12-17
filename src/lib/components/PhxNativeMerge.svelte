<script lang="ts">
  import { onDestroy } from 'svelte'
  import { t } from '$lib/i18n/i18n.svelte'
  import {
    phxNativeMerge,
    phxNativeStack,
    type PhxNativeStackCandidate
  } from '$lib/ipc'
  import {
    canApply,
    canEditDraft,
    canPreview,
    canUndo,
    hasCurrentPreview
  } from '$lib/nativeMergeState'
  import {
    NativeMergeCardController,
    mergeErrorKey,
    type NativeMergeCardGateway,
    type NativeMergeCardSnapshot
  } from '$lib/nativeMergeCard'
  import PhxDialog from './PhxDialog.svelte'

  let { profileId }: { profileId: string } = $props()

  const gateway: NativeMergeCardGateway = {
    status: (id) => phxNativeMerge.status(id),
    preview: (id, role, targetId, sourceId) =>
      phxNativeMerge.preview(id, role, targetId, sourceId),
    apply: (
      id, role, targetId, sourceId,
      expectedBeforeSha256, expectedTemplateFingerprint, expectedPlanDigest, operationId
    ) => phxNativeMerge.apply(
      id, role, targetId, sourceId,
      expectedBeforeSha256, expectedTemplateFingerprint, expectedPlanDigest, operationId
    ),
    undo: (id, operationId) => phxNativeMerge.undo(id, operationId),
    listStacks: (id) => phxNativeStack.list(id)
  }

  const controller = new NativeMergeCardController(gateway)
  let snapshot = $state<NativeMergeCardSnapshot>(controller.snapshot())
  let confirmOpen = $state(false)
  let undoOpen = $state(false)

  onDestroy(() => controller.dispose())

  $effect(() => {
    const id = profileId
    confirmOpen = false
    undoOpen = false
    const unsubscribe = controller.subscribe((next) => {
      snapshot = next
    })
    void controller.open(id)
    return unsubscribe
  })

  const merge = $derived(snapshot.merge)
  const busy = $derived(merge.pending !== null)
  const canPick = $derived(canEditDraft(merge))
  const preview = $derived(hasCurrentPreview(merge) ? merge.preview!.value : null)
  const errorKey = $derived(mergeErrorKey(merge.error))
  const errorCritical = $derived(merge.error?.policy === 'critical' || merge.error?.disposition === 'W3')
  const undoReady = $derived(canUndo(merge))
  const initialLoading = $derived(
    snapshot.candidatesLoad === 'idle' ||
    snapshot.candidatesLoad === 'loading' ||
    (merge.pending?.operation === 'status' && merge.profileSha256 === null && !merge.error && !merge.writeLocked)
  )
  const showRecovery = $derived(
    !merge.writeLocked && (merge.recoveryRequired || merge.applyBlocked || merge.undoBlocked)
  )

  function roleName(key: string): string {
    if (key === 'pmc') return t('native.role.pmc')
    if (key === 'scav') return t('native.role.scav')
    return key
  }

  function candidateName(c: PhxNativeStackCandidate): string {
    return c.itemName || c.templateId
  }

  function isTarget(c: PhxNativeStackCandidate): boolean {
    return merge.draft.role === c.role && merge.draft.targetId === c.itemId
  }

  function isSource(c: PhxNativeStackCandidate): boolean {
    return merge.draft.role === c.role && merge.draft.sourceId === c.itemId
  }

  function askApply(): void {
    if (!preview || !canApply(merge)) return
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

<section class="native-merge">
  <div class="merge-head">
    <div class="merge-heading">
      <div class="merge-title">{t('native.merge.title')}</div>
      <div class="merge-note">{t('native.merge.note')}</div>
    </div>
    <div class="merge-head-actions">
      <button type="button" class="wbtn ghost" disabled={busy} onclick={() => void controller.refreshAll()}>
        {t('native.merge.refresh')}
      </button>
      <button type="button" class="wbtn ghost" disabled={busy || !undoReady} onclick={askUndo}>
        {merge.pendingUndoOperationId
          ? t('native.merge.continueUndo')
          : t('native.merge.undo')}
      </button>
    </div>
  </div>

  <div class="merge-test">{t('native.write.testBadge')}</div>

  {#if merge.writeLocked}
    <div class="notice err critical" role="alert">{t('native.merge.localLocked')}</div>
  {/if}
  {#if showRecovery}
    <div class="notice warn" role="status">
      {#if merge.recoveryRequired}
        {t('native.merge.recoveryNotice')}
      {:else if merge.applyBlocked}
        {t('native.merge.applyBlockedNotice')}
      {:else}
        {t('native.merge.undoBlockedNotice')}
      {/if}
    </div>
  {/if}
  {#if errorKey}
    <div class="notice err" class:critical={errorCritical} role="alert">{t(errorKey)}</div>
  {/if}

  {#if initialLoading}
    <div class="merge-state" aria-live="polite">{t('native.merge.loading')}</div>
  {:else if snapshot.candidatesLoad === 'failed'}
    <div class="merge-state">
      <span>{t('native.merge.loadFailed')}</span>
      <button type="button" class="wbtn secondary" disabled={busy} onclick={() => void controller.refreshAll()}>
        {t('native.merge.refresh')}
      </button>
    </div>
  {:else}
    {#if merge.applied}
      <div class="notice ok" role="status">
        <b>{t('native.merge.applied', {
          name: merge.applied.preview.itemName || merge.applied.preview.templateId,
          moved: merge.applied.preview.moved,
          targetAfter: merge.applied.preview.targetAfter,
          sourceAfter: merge.applied.preview.sourceAfter
        })}</b>
        {#if merge.applied.auditPending}
          <span>{t('native.merge.auditPending')}</span>
        {/if}
        <span>{t('native.write.backupAt')}</span>
        <code>{merge.applied.backupPath}</code>
      </div>
    {/if}
    {#if merge.undone}
      <div class="notice ok" role="status">
        <b>{t('native.merge.undone', {
          target: merge.undone.restoredTargetCount,
          source: merge.undone.restoredSourceCount
        })}</b>
        {#if merge.undone.auditPending}
          <span>{t('native.merge.auditPending')}</span>
        {/if}
      </div>
    {/if}
    {#if preview}
      <div class="preview-box" role="status">
        <div class="preview-main">
          <span class="preview-tag">{t('native.write.previewTag')}</span>
          <b>{t('native.merge.previewTitle')}</b>
        </div>
        <div class="preview-flow">
          {t('native.merge.previewFlow', {
            name: preview.itemName || preview.templateId,
            targetBefore: preview.targetBefore,
            targetAfter: preview.targetAfter,
            max: preview.maxCount,
            sourceBefore: preview.sourceBefore,
            sourceAfter: preview.sourceAfter,
            moved: preview.moved
          })}
        </div>
        <div class="preview-foot">
          <span>{t('native.write.notWritten')}</span>
          <button type="button" class="wbtn primary" disabled={busy || !canApply(merge)} onclick={askApply}>
            {t('native.write.askApply')}
          </button>
        </div>
      </div>
    {/if}

    {#if snapshot.candidates.length === 0}
      <div class="merge-state">{t('native.merge.empty')}</div>
    {:else}
      <div class="merge-hint">{t('native.merge.hint')}</div>
      <ul class="merge-list">
        {#each snapshot.candidates as c (`${c.role}:${c.itemId}`)}
          <li class="merge-row">
            <div class="merge-info">
              <span class="card-top">
                <span class="role-chip">{roleName(c.role)}</span>
                <b class="card-name">{candidateName(c)}</b>
                {#if isTarget(c)}
                  <span class="pick-tag">{t('native.merge.targetTag')}</span>
                {/if}
                {#if isSource(c)}
                  <span class="pick-tag">{t('native.merge.sourceTag')}</span>
                {/if}
              </span>
              <span class="card-meta">{t('native.stack.current', { count: c.count, max: c.maxCount })}</span>
              <span class="item-id">{c.itemId}</span>
            </div>
            <div class="merge-actions">
              <button
                type="button"
                class="wbtn secondary"
                class:chosen={isTarget(c)}
                aria-pressed={isTarget(c)}
                disabled={!canPick}
                onclick={() => controller.selectTarget(c)}
              >
                {t('native.merge.chooseTarget')}
              </button>
              <button
                type="button"
                class="wbtn secondary"
                class:chosen={isSource(c)}
                aria-pressed={isSource(c)}
                disabled={!canPick || isTarget(c)}
                onclick={() => controller.selectSource(c)}
              >
                {t('native.merge.chooseSource')}
              </button>
            </div>
          </li>
        {/each}
      </ul>
      <div class="merge-foot">
        <button
          type="button"
          class="wbtn primary"
          disabled={busy || !canPreview(merge)}
          onclick={() => void controller.preview()}
        >
          {t('native.merge.preview')}
        </button>
      </div>
    {/if}
  {/if}
</section>

<PhxDialog
  bind:open={confirmOpen}
  heading={t('native.merge.confirmTitle')}
  text={preview
    ? t('native.merge.confirmBody', {
        name: preview.itemName || preview.templateId,
        moved: preview.moved,
        targetBefore: preview.targetBefore,
        targetAfter: preview.targetAfter,
        sourceBefore: preview.sourceBefore,
        sourceAfter: preview.sourceAfter
      })
    : ''}
  confirmText={t('native.merge.confirmApply')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={applyConfirmed}
/>

<PhxDialog
  bind:open={undoOpen}
  heading={t('native.merge.undoTitle')}
  text={t('native.merge.undoBody')}
  confirmText={t('native.merge.undoConfirm')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={undoConfirmed}
/>

<style>
  .native-merge {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .merge-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }
  .merge-heading {
    min-width: 0;
  }
  .merge-head-actions,
  .merge-actions,
  .merge-foot,
  .preview-main,
  .preview-foot,
  .card-top {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
  .merge-head-actions {
    flex-shrink: 0;
    justify-content: flex-end;
  }
  .merge-title {
    font-size: 14px;
    font-weight: 650;
    color: var(--phx-text);
  }
  .merge-note,
  .merge-hint {
    margin-top: 4px;
    max-width: 860px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--phx-text-2);
  }
  .merge-hint {
    margin-top: 0;
  }
  .merge-test {
    align-self: flex-start;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .merge-state {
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
  .merge-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .merge-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 16px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
  }
  .merge-info {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    font-size: 12.5px;
    color: var(--phx-text);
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
  .merge-actions {
    flex-shrink: 0;
    justify-content: flex-end;
  }
  .merge-actions .chosen {
    color: var(--phx-blue);
    box-shadow: inset 0 0 0 1px var(--phx-blue);
  }
  .merge-foot {
    justify-content: flex-end;
  }
  @media (max-width: 760px) {
    .merge-head,
    .merge-row {
      align-items: stretch;
      flex-direction: column;
    }
    .merge-head-actions,
    .merge-actions {
      justify-content: flex-start;
    }
  }
</style>
