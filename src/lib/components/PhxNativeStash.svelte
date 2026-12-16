<script lang="ts">
  import { t } from '$lib/i18n/i18n.svelte'
  import {
    phxNativeStash,
    type PhxNativeStashApplyResult,
    type PhxNativeStashCandidate,
    type PhxNativeStashInventory,
    type PhxNativeStashSwapPreview,
    type PhxNativeStashUndoResult
  } from '$lib/ipc'
  import PhxDialog from './PhxDialog.svelte'

  let { profileId }: { profileId: string } = $props()

  let inventory = $state<PhxNativeStashInventory | null>(null)
  let pickedA = $state<PhxNativeStashCandidate | null>(null)
  let pickedB = $state<PhxNativeStashCandidate | null>(null)
  let loading = $state(true)
  let failed = $state(false)
  let busy = $state(false)
  let error = $state('')
  let preview = $state<PhxNativeStashSwapPreview | null>(null)
  let applied = $state<PhxNativeStashApplyResult | null>(null)
  let undone = $state<PhxNativeStashUndoResult | null>(null)
  let canUndo = $state(true)
  let confirmOpen = $state(false)
  let undoOpen = $state(false)
  let loadSeq = 0

  function roleName(key: string): string {
    if (key === 'pmc') return t('native.role.pmc')
    if (key === 'scav') return t('native.role.scav')
    return key
  }

  function nameOf(c: { itemName?: string; templateId?: string; templateIdA?: string; itemNameA?: string }): string {
    return c.itemName || c.templateId || c.itemNameA || c.templateIdA || ''
  }

  function errText(e: unknown): string {
    const code = String((e as { message?: string } | null)?.message ?? e)
    if (code.includes('nothing_to_undo')) return t('native.stash.err.nothingToUndo')
    if (code.includes('profile_changed') || code.includes('undo_conflict')) return t('native.stash.err.changed')
    if (code.includes('backup_corrupt') || code.includes('backup_unavailable') || code.includes('backup_verify_failed'))
      return t('native.stash.err.backupUnreadable')
    if (code.includes('no_change')) return t('native.stash.err.noChange')
    if (code.includes('footprint_mismatch')) return t('native.stash.err.mismatch')
    if (
      code.includes('inventory_shape_unknown') ||
      code.includes('stash_shape_unknown') ||
      code.includes('template_unusable') ||
      code.includes('item_id_invalid') ||
      code.includes('item_not_found') ||
      code.includes('item_id_ambiguous') ||
      code.includes('unsupported_item') ||
      code.includes('not_top_level') ||
      code.includes('has_children') ||
      code.includes('unsupported_rotation') ||
      code.includes('layout_invalid') ||
      code.includes('bad_role')
    )
      return t('native.stash.err.unsupported')
    if (code.includes('gate_blocked')) return t('native.stash.err.blocked')
    if (code.includes('backup_failed')) return t('native.stash.err.backupFailed')
    return t('native.stash.err.generic')
  }

  function resetPick(): void {
    pickedA = null
    pickedB = null
    preview = null
    error = ''
  }

  function adopt(inv: PhxNativeStashInventory): void {
    inventory = inv
    pickedA = null
    pickedB = null
    preview = null
  }

  async function reload(id: string, showLoading = true): Promise<void> {
    const seq = ++loadSeq
    if (showLoading) loading = true
    failed = false
    try {
      const inv = await phxNativeStash.list(id)
      if (seq !== loadSeq) return
      adopt(inv)
      loading = false
    } catch {
      if (seq !== loadSeq) return
      failed = true
      loading = false
    }
  }

  $effect(() => {
    const id = profileId
    if (!id) return
    inventory = null
    pickedA = null
    pickedB = null
    applied = null
    undone = null
    preview = null
    error = ''
    canUndo = true
    void reload(id)
    return () => {
      loadSeq += 1
    }
  })

  const compatible = $derived.by(() => {
    if (!inventory) return []
    if (!pickedA) return inventory.candidates
    const a = pickedA
    return inventory.candidates.filter(
      (c) => c.role === a.role && c.width === a.width && c.height === a.height && c.itemId !== a.itemId
    )
  })

  function choose(c: PhxNativeStashCandidate): void {
    if (busy) return
    error = ''
    preview = null
    applied = null
    undone = null
    if (!pickedA) {
      pickedA = c
      pickedB = null
      return
    }
    if (c.role !== pickedA.role || c.width !== pickedA.width || c.height !== pickedA.height || c.itemId === pickedA.itemId)
      return
    pickedB = pickedB?.itemId === c.itemId ? null : c
  }

  async function previewSwap(): Promise<void> {
    if (busy || !pickedA || !pickedB) return
    busy = true
    error = ''
    try {
      preview = await phxNativeStash.preview(profileId, pickedA.role, pickedA.itemId, pickedB.itemId)
      applied = null
      undone = null
    } catch (e) {
      error = errText(e)
    } finally {
      busy = false
    }
  }

  function askApply(): void {
    if (!preview || busy) return
    confirmOpen = true
  }

  async function doApply(): Promise<void> {
    const p = preview
    if (!p || busy) return
    busy = true
    error = ''
    try {
      const res = await phxNativeStash.apply(profileId, p.role, p.itemA, p.itemB, p.beforeSha256)
      applied = res
      undone = null
      preview = null
      canUndo = true
      await reload(profileId, false)
    } catch (e) {
      preview = null
      error = errText(e)
    } finally {
      busy = false
    }
  }

  function askUndo(): void {
    if (busy || !canUndo) return
    undoOpen = true
  }

  async function doUndo(): Promise<void> {
    if (busy) return
    busy = true
    error = ''
    try {
      const res = await phxNativeStash.undo(profileId)
      undone = res
      applied = null
      preview = null
      canUndo = false
      await reload(profileId, false)
    } catch (e) {
      if (String((e as { message?: string } | null)?.message ?? e).includes('nothing_to_undo')) canUndo = false
      error = errText(e)
    } finally {
      busy = false
    }
  }

  const confirmBody = $derived(
    preview
      ? t('native.stash.confirmBody', {
          a: preview.itemNameA || preview.templateIdA,
          b: preview.itemNameB || preview.templateIdB,
          w: preview.width,
          h: preview.height
        })
      : ''
  )
</script>

<section class="native-stash">
  <div class="swap-head">
    <div>
      <div class="swap-title">{t('native.stash.title')}</div>
      <div class="swap-note">{t('native.stash.note')}</div>
    </div>
    <button type="button" class="wbtn ghost" disabled={busy || !canUndo} onclick={askUndo}>
      {t('native.write.undo')}
    </button>
  </div>

  <div class="swap-test">{t('native.write.testBadge')}</div>

  {#if loading}
    <div class="swap-state" aria-live="polite">{t('native.stash.loading')}</div>
  {:else if failed}
    <div class="swap-state">
      <span>{t('native.stash.loadFailed')}</span>
      <button type="button" class="wbtn secondary" onclick={() => void reload(profileId)}>{t('native.stash.retry')}</button>
    </div>
  {:else if inventory}
    {#if applied}
      <div class="notice ok" role="status">
        <b>{t('native.stash.applied', { a: applied.preview.itemNameA, b: applied.preview.itemNameB })}</b>
        <span>{t('native.write.backupAt')}</span>
        <code>{applied.backupPath}</code>
      </div>
    {/if}
    {#if undone}
      <div class="notice ok" role="status"><b>{t('native.stash.undone')}</b></div>
    {/if}
    {#if error}
      <div class="notice err" role="alert">{error}</div>
    {/if}

    {#if pickedA}
      <div class="picked-bar">
        <span class="picked-tag">{t('native.stash.pickedA')}</span>
        <b>{nameOf(pickedA)}</b>
        <span class="mono">({pickedA.x}, {pickedA.y}) · {pickedA.width} × {pickedA.height}</span>
        <button type="button" class="wbtn ghost" disabled={busy} onclick={resetPick}>{t('native.stash.resetA')}</button>
      </div>
    {/if}

    {#if preview}
      <div class="preview-box" role="status">
        <div class="preview-main">
          <span class="preview-tag">{t('native.write.previewTag')}</span>
          <b>{t('native.stash.swapTitle')}</b>
        </div>
        <ul class="moves">
          <li>
            <span class="move-mark">A</span>
            <b>{preview.itemNameA || preview.templateIdA}</b>
            <span class="mono">({preview.aFromX}, {preview.aFromY}) → ({preview.aToX}, {preview.aToY})</span>
          </li>
          <li>
            <span class="move-mark">B</span>
            <b>{preview.itemNameB || preview.templateIdB}</b>
            <span class="mono">({preview.bFromX}, {preview.bFromY}) → ({preview.bToX}, {preview.bToY})</span>
          </li>
        </ul>
        <div class="preview-foot">
          <span>{t('native.write.notWritten')}</span>
          <button type="button" class="wbtn primary" disabled={busy} onclick={askApply}>{t('native.write.askApply')}</button>
        </div>
      </div>
    {/if}

    {#if pickedA}
      <div class="pick-foot">
        <span>{t('native.stash.filterNote')}</span>
        <button type="button" class="wbtn secondary" disabled={busy || !pickedA || !pickedB} onclick={() => void previewSwap()}>
          {t('native.stash.preview')}
        </button>
      </div>
    {/if}

    {#if compatible.length === 0}
      <div class="swap-state">{pickedA ? t('native.stash.noPartner') : t('native.stash.empty')}</div>
    {:else}
      <ul class="swap-list">
        {#each compatible as c (`${c.role}:${c.itemId}`)}
          <li>
            <button
              type="button"
              class="pick-card"
              class:selected={pickedB?.itemId === c.itemId}
              aria-pressed={pickedB?.itemId === c.itemId}
              disabled={busy}
              onclick={() => choose(c)}
            >
              <span class="card-top">
                <span class="role-chip">{roleName(c.role)}</span>
                <span class="card-name">{c.itemName || c.templateId}</span>
              </span>
              <span class="card-meta">
                <span class="mono">({c.x}, {c.y}) · {c.width} × {c.height}</span>
                <span class="card-action">
                  {pickedB?.itemId === c.itemId
                    ? t('native.stash.chosenB')
                    : pickedA
                      ? t('native.stash.chooseB')
                      : t('native.stash.chooseA')}
                </span>
              </span>
              <span class="item-id">{c.itemId}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<PhxDialog
  bind:open={confirmOpen}
  heading={t('native.stash.confirmTitle')}
  text={confirmBody}
  confirmText={t('native.stash.confirmApply')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doApply()}
/>

<PhxDialog
  bind:open={undoOpen}
  heading={t('native.stash.undoTitle')}
  text={t('native.stash.undoBody')}
  confirmText={t('native.stash.undoConfirm')}
  cancelText={t('native.write.cancel')}
  danger
  onconfirm={() => void doUndo()}
/>

<style>
  .native-stash {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 18px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .swap-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
  }
  .swap-title {
    font-size: 14px;
    font-weight: 650;
    color: var(--phx-text);
  }
  .swap-note {
    margin-top: 5px;
    max-width: 860px;
    font-size: 12px;
    line-height: 1.55;
    color: var(--phx-text-2);
  }
  .swap-test {
    align-self: flex-start;
    padding: 3px 9px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .swap-state {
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
  .notice code {
    overflow-wrap: anywhere;
    font-family: var(--phx-font-mono);
    font-size: 11.5px;
    color: var(--phx-text-2);
  }
  .picked-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding: 9px 12px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-fill-tertiary);
    font-size: 12.5px;
    color: var(--phx-text);
  }
  .picked-bar b {
    overflow-wrap: anywhere;
  }
  .picked-tag,
  .preview-tag {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    color: var(--phx-accent);
    background: var(--phx-fill-quaternary);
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
    gap: 8px;
    font-size: 13px;
    color: var(--phx-text);
  }
  .moves {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .moves li {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    font-size: 12.5px;
    color: var(--phx-text);
  }
  .move-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    border-radius: 999px;
    font-family: var(--phx-font-mono);
    font-size: 11px;
    font-weight: 700;
    color: var(--phx-accent);
    background: var(--phx-fill-quaternary);
  }
  .mono {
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
  .pick-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .swap-list {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(290px, 1fr));
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .pick-card {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 5px;
    width: 100%;
    padding: 9px 11px;
    border: 0;
    border-radius: var(--phx-r-btn);
    font: inherit;
    text-align: left;
    cursor: pointer;
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
  }
  .pick-card:hover:not(:disabled) {
    background: var(--phx-fill-secondary);
  }
  .pick-card:focus-visible {
    outline: 1.5px solid var(--phx-accent);
    outline-offset: 1px;
  }
  .pick-card:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .pick-card.selected {
    background: var(--phx-accent-dim);
    box-shadow: inset 0 0 0 1px var(--phx-accent);
  }
  .card-top,
  .card-meta {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .card-meta {
    justify-content: space-between;
    font-size: 11.5px;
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
  .card-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    font-weight: 600;
  }
  .card-action {
    flex: none;
    font-size: 11px;
    font-weight: 600;
    color: var(--phx-accent);
  }
  .item-id {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--phx-font-mono);
    font-size: 10.5px;
    color: var(--phx-text-3);
  }
</style>
