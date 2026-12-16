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

  let inventory = $state<PhxNativeScalarInventory | null>(null)
  let drafts = $state<Record<string, string>>({})
  let loading = $state(true)
  let failed = $state(false)
  let busy = $state(false)
  let error = $state('')
  let preview = $state<PhxNativeScalarPreview | null>(null)
  let applied = $state<PhxNativeScalarApplyResult | null>(null)
  let undone = $state<PhxNativeScalarUndoResult | null>(null)
  let canUndo = $state(true)
  let confirmOpen = $state(false)
  let undoOpen = $state(false)
  let loadSeq = 0

  function roleName(key: string): string {
    if (key === 'pmc') return t('native.role.pmc')
    if (key === 'scav') return t('native.role.scav')
    return key
  }

  function errText(e: unknown): string {
    const code = String((e as { message?: string } | null)?.message ?? e)
    if (code.includes('nothing_to_undo')) return t('native.write.err.nothingToUndo')
    if (code.includes('profile_changed') || code.includes('undo_conflict')) return t('native.write.err.changed')
    if (code.includes('backup_corrupt') || code.includes('backup_unavailable')) return t('native.write.err.backupUnreadable')
    if (code.includes('value_out_of_range') || code.includes('existing_value_out_of_range'))
      return t('native.write.err.outOfRange')
    if (code.includes('no_change')) return t('native.write.err.noChange')
    if (code.includes('unsupported_item') || code.includes('item_not_found') || code.includes('item_id_ambiguous'))
      return t('native.write.err.unsupported')
    if (code.includes('gate_blocked')) return t('native.write.err.blocked')
    if (code.includes('backup_failed')) return t('native.write.err.backupFailed')
    return t('native.write.err.generic')
  }

  function adopt(inv: PhxNativeScalarInventory): void {
    inventory = inv
    const next: Record<string, string> = {}
    for (const c of inv.candidates) next[c.itemId] = String(c.value)
    drafts = next
  }

  async function reload(id: string, showLoading = true): Promise<void> {
    const seq = ++loadSeq
    if (showLoading) loading = true
    failed = false
    try {
      const inv = await phxNative.scalarList(id)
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

  async function previewFor(c: PhxNativeScalarCandidate): Promise<void> {
    if (busy) return
    error = ''
    preview = null
    const text = (drafts[c.itemId] ?? '').trim()
    if (!/^\d+$/.test(text) || !Number.isSafeInteger(Number(text))) {
      error = t('native.write.err.integer')
      return
    }
    const next = Number(text)
    if (next < 0 || next > c.maxValue) {
      error = t('native.write.err.outOfRange')
      return
    }
    busy = true
    try {
      const p = await phxNative.scalarPreview(profileId, c.role, c.itemId, next)
      preview = p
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
      const res = await phxNative.scalarApply(profileId, p.role, p.itemId, p.newValue, p.beforeSha256)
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
    if (busy) return
    undoOpen = true
  }

  async function doUndo(): Promise<void> {
    if (busy) return
    busy = true
    error = ''
    try {
      const res = await phxNative.scalarUndo(profileId)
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
    {#if error}
      <div class="notice err" role="alert">{error}</div>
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
        {#each inventory.candidates as c (`${c.role}:${c.itemId}`)}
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
                  bind:value={drafts[c.itemId]}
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
