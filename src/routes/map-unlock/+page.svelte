<script lang="ts">
  // 地图解锁：按存档或服务器放行地图门禁。前端只做选择和方案预览，所有可解锁项与写入结果均以后端为准。
  import { onMount, tick } from 'svelte'
  import { i18n, t, type MessageKey } from '$lib/i18n/i18n.svelte'
  import {
    phxMapUnlock,
    type PhxMapUnlockState
  } from '$lib/ipc'
  import { toast } from '$lib/toast.svelte'
  import MapUnlockSprite from '$lib/components/MapUnlockSprite.svelte'

  type Filter = 'all' | 'open' | 'locked'
  type ModalMode = 'apply' | 'restore'
  type ZoneMeta = { label: MessageKey; code: string; art: string }

  const ZONE_META: Record<string, ZoneMeta> = {
    'ground-zero': { label: 'map.zone.groundZero', code: '01 · GROUND ZERO', art: '#mu-art-ground' },
    interchange: { label: 'map.zone.interchange', code: '02 · INTERCHANGE', art: '#mu-art-interchange' },
    customs: { label: 'map.zone.customs', code: '03 · CUSTOMS', art: '#mu-art-customs' },
    factory: { label: 'map.zone.factory', code: '04 · FACTORY', art: '#mu-art-factory' },
    woods: { label: 'map.zone.woods', code: '05 · WOODS', art: '#mu-art-woods' },
    shoreline: { label: 'map.zone.shoreline', code: '06 · SHORELINE', art: '#mu-art-shoreline' },
    lighthouse: { label: 'map.zone.lighthouse', code: '07 · LIGHTHOUSE', art: '#mu-art-lighthouse' },
    reserve: { label: 'map.zone.reserve', code: '08 · RESERVE', art: '#mu-art-reserve' },
    lab: { label: 'map.zone.lab', code: '09 · THE LAB', art: '#mu-art-lab' },
    streets: { label: 'map.zone.streets', code: '10 · STREETS', art: '#mu-art-streets' },
    icebreaker: { label: 'map.zone.icebreaker', code: '11 · ICEBREAKER', art: '#mu-art-icebreaker' }
  }

  const RING = 2 * Math.PI * 30

  let model = $state<PhxMapUnlockState | null>(null)
  let loading = $state(true)
  let loadError = $state('')
  let actionError = $state('')
  let justRestored = $state(false)
  let filter = $state<Filter>('all')
  let selected = $state<string[]>([])
  let modalMode = $state<ModalMode | null>(null)
  let working = $state(false)
  let modalEl = $state<HTMLDivElement | null>(null)
  let confirmEl = $state<HTMLButtonElement | null>(null)
  let lastFocus: HTMLElement | null = null
  let alive = true

  const zones = $derived(model?.zones ?? [])
  const openZones = $derived(zones.filter((z) => z.open))
  const unlockable = $derived(zones.filter((z) => z.canUnlock && !z.open))
  const pendingZones = $derived(unlockable.filter((z) => selected.includes(z.id)))
  const profilePending = $derived(pendingZones.filter((z) => z.scope === 'profile'))
  const serverPending = $derived(pendingZones.filter((z) => z.scope === 'server'))
  const remainingZones = $derived(unlockable.filter((z) => !selected.includes(z.id)))
  const filteredZones = $derived(zones.filter((z) => {
    if (filter === 'open') return z.open
    if (filter === 'locked') return !z.open
    return true
  }))
  const total = $derived(zones.length)
  const pendingCount = $derived(pendingZones.length)
  const openCount = $derived(openZones.length)
  const restCount = $derived(Math.max(0, total - openCount - pendingCount))
  const percent = $derived(total > 0 ? Math.round((pendingCount / total) * 100) : 0)
  const ringOffset = $derived(RING * (1 - (total > 0 ? pendingCount / total : 0)))
  const canRestore = $derived((model?.restorable.total ?? 0) > 0)
  const hasApplied = $derived(canRestore)
  const isBusy = $derived(working || loading)
  const headerState = $derived(
    pendingCount > 0 ? t('map.state.pending', { n: pendingCount })
      : hasApplied ? t('map.state.applied', { n: model?.restorable.total ?? 0 })
        : justRestored ? t('map.state.restored')
          : t('map.state.idle')
  )
  const planCaption = $derived(
    pendingCount > 0 ? t('map.plan.count')
      : hasApplied ? t('map.caption.applied', { n: model?.restorable.total ?? 0 })
        : t('map.caption.idle')
  )
  const applyLabel = $derived(
    pendingCount > 0 ? t('map.apply') : hasApplied ? t('map.applyApplied') : t('map.applyEmpty')
  )

  function zoneLabel(id: string): string {
    const meta = ZONE_META[id]
    return meta ? t(meta.label) : id
  }
  function zoneCode(id: string): string {
    return ZONE_META[id]?.code ?? id.toUpperCase()
  }
  function zoneArt(id: string): string {
    return ZONE_META[id]?.art ?? '#mu-art-ground'
  }
  function zoneReason(id: string, scope: 'profile' | 'server'): string {
    return scope === 'profile' ? t('map.reason.icebreaker') : t('map.reason.quest')
  }
  function errText(e: unknown): string {
    return typeof e === 'string' ? e : e instanceof Error ? e.message : String(e)
  }
  function formatList(names: string[]): string {
    try {
      return new Intl.ListFormat(i18n.locale, { style: 'long', type: 'conjunction' }).format(names)
    } catch {
      return names.join(', ')
    }
  }
  function portal(node: HTMLElement): { destroy: () => void } {
    document.body.appendChild(node)
    return { destroy: () => { node.remove() } }
  }
  function statusOf(z: PhxMapUnlockState['zones'][number]): 'open' | 'staged' | 'locked' {
    if (z.open) return 'open'
    return z.canUnlock && selected.includes(z.id) ? 'staged' : 'locked'
  }

  async function load(showSpinner = false): Promise<void> {
    if (showSpinner) loading = true
    try {
      const next = await phxMapUnlock.load()
      if (!alive) return
      model = next
      selected = selected.filter((id) => next.zones.some((z) => z.id === id && z.canUnlock && !z.open))
      loadError = ''
    } catch (e) {
      if (!alive) return
      loadError = errText(e)
    } finally {
      if (alive) loading = false
    }
  }
  onMount(() => {
    alive = true
    void load(true)
    return () => { alive = false }
  })

  function setFilter(next: Filter): void {
    if (working) return
    filter = next
  }
  function toggleZone(id: string): void {
    if (isBusy) return
    const zone = zones.find((z) => z.id === id)
    if (!zone?.canUnlock || zone.open) return
    actionError = ''
    justRestored = false
    selected = selected.includes(id) ? selected.filter((item) => item !== id) : [...selected, id]
  }
  function selectAll(): void {
    if (isBusy || remainingZones.length === 0) return
    actionError = ''
    justRestored = false
    selected = [...new Set([...selected, ...unlockable.map((z) => z.id)])]
  }
  function openModal(mode: ModalMode): void {
    if (isBusy || modalMode) return
    if (mode === 'apply' && pendingCount === 0) return
    if (mode === 'restore' && !hasApplied) return
    actionError = ''
    lastFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null
    modalMode = mode
    void tick().then(() => { if (alive) confirmEl?.focus() })
  }
  function restoreFocus(): void {
    const previous = lastFocus
    lastFocus = null
    void tick().then(() => {
      if (!alive || !previous?.isConnected || previous.matches(':disabled')) return
      previous.focus()
    })
  }
  function closeModal(): void {
    if (working || !modalMode) return
    modalMode = null
    restoreFocus()
  }
  function onWindowKeydown(event: KeyboardEvent): void {
    if (!modalMode) return
    if (event.key === 'Escape') {
      event.preventDefault()
      closeModal()
      return
    }
    if (event.key !== 'Tab' || !modalEl) return
    const items = Array.from(modalEl.querySelectorAll<HTMLElement>(
      'button:not(:disabled), [href], [tabindex]:not([tabindex="-1"])'
    ))
    if (items.length === 0) {
      event.preventDefault()
      return
    }
    const first = items[0]
    const last = items[items.length - 1]
    const active = document.activeElement
    if (event.shiftKey && (active === first || !modalEl.contains(active))) {
      event.preventDefault()
      last.focus()
    } else if (!event.shiftKey && active === last) {
      event.preventDefault()
      first.focus()
    }
  }
  async function confirmModal(): Promise<void> {
    if (!modalMode || working) return
    const mode = modalMode
    if (mode === 'apply' && pendingCount === 0) {
      closeModal()
      return
    }
    working = true
    actionError = ''
    try {
      if (mode === 'apply') {
        const outcome = await phxMapUnlock.apply(pendingZones.map((z) => z.id))
        justRestored = false
        modalMode = null
        toast.success(t('map.toast.applied', { n: outcome.unlocked }))
      } else {
        await phxMapUnlock.restore()
        justRestored = true
        modalMode = null
        toast.success(t('map.toast.restored'))
      }
      await load()
      restoreFocus()
    } catch (e) {
      actionError = `${t('map.actionFailed')} ${errText(e)}`
      modalMode = null
      toast.error(t('map.actionFailed'))
      await load()
      restoreFocus()
    } finally {
      working = false
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div class="mu-page">
  <MapUnlockSprite />
  <div class="mu-ambient" aria-hidden="true"></div>
  <div class="mu-stage">
    <header class="mu-intro">
      <div>
        <div class="mu-kicker">{t('map.kicker')}</div>
        <h1 id="muTitle" class="mu-title">{t('nav.mapUnlock')}</h1>
        <p class="mu-lead">{t('map.lead')}</p>
      </div>
      <div class="mu-intro-side">
        <div class="mu-draft-summary" class:done={pendingCount === 0 && hasApplied} class:neutral={pendingCount === 0 && !hasApplied} role="status" aria-live="polite">
          <i aria-hidden="true"></i>{headerState}
        </div>
        <button type="button" class="mu-ghost" disabled={!canRestore || isBusy} onclick={() => openModal('restore')}>
          <svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-undo"></use></svg>{t('map.restore')}
        </button>
      </div>
    </header>

    {#if loading && !model}
      <div class="mu-state-card" role="status">
        <span class="mu-spinner" aria-hidden="true"></span>{t('map.loading')}
      </div>
    {:else if loadError && !model}
      <div class="mu-state-card error" role="alert">
        <svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-info"></use></svg>
        <div><strong>{t('map.loadError')}</strong><span>{loadError}</span></div>
        <button type="button" class="mu-ghost" onclick={() => load(true)}>{t('map.retry')}</button>
      </div>
    {:else if model}
      <div class="mu-workspace">
        <section class="mu-board" aria-labelledby="muBoardTitle">
          <div class="mu-board-head">
            <div class="mu-board-title">
              <span class="mu-title-icon"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-map"></use></svg></span>
              <h2 id="muBoardTitle">{t('map.boardTitle')}</h2><small>{t('map.boardSub')}</small>
            </div>
            <div class="mu-filters" role="group" aria-label={t('map.boardTitle')}>
              <button type="button" class="mu-filter" class:on={filter === 'all'} aria-pressed={filter === 'all'} onclick={() => setFilter('all')}>{t('map.filter.all')}<b>{total}</b></button>
              <button type="button" class="mu-filter" class:on={filter === 'open'} aria-pressed={filter === 'open'} onclick={() => setFilter('open')}>{t('map.filter.open')}<b>{openCount}</b></button>
              <button type="button" class="mu-filter" class:on={filter === 'locked'} aria-pressed={filter === 'locked'} onclick={() => setFilter('locked')}>{t('map.filter.locked')}<b>{total - openCount}</b></button>
            </div>
          </div>

          {#if zones.length === 0}
            <div class="mu-board-empty" role="status">{t('map.empty')}</div>
          {:else}
            <div class="mu-map-grid">
              {#each filteredZones as zone (zone.id)}
                {@const status = statusOf(zone)}
                <button
                  type="button"
                  class="mu-map-tile"
                  class:open={status === 'open'}
                  class:selected={status === 'staged'}
                  disabled={zone.open || !zone.canUnlock || isBusy}
                  aria-pressed={zone.open ? undefined : status === 'staged'}
                  onclick={() => toggleZone(zone.id)}
                >
                  <svg class="mu-tile-art" aria-hidden="true"><use href={zoneArt(zone.id)}></use></svg>
                  <span class="mu-tile-top">
                    <span class="mu-tile-code">{zoneCode(zone.id)}</span>
                    {#if status === 'open'}
                      <span class="mu-tile-badge open"><i aria-hidden="true"></i>{t('map.badge.open')}</span>
                    {:else if status === 'staged'}
                      <span class="mu-tile-badge selected-badge"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-check"></use></svg>{t('map.badge.staged')}</span>
                    {:else}
                      <span class="mu-tile-badge"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-lock"></use></svg>{t('map.badge.locked')}</span>
                    {/if}
                  </span>
                  <span class="mu-tile-name">{zoneLabel(zone.id)}</span>
                  <span class="mu-tile-foot">
                    {#if status === 'open'}
                      <span class="mu-tile-open-note"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-check"></use></svg>{t('map.openNote')}</span>
                    {:else}
                      <span class="mu-scope-pill" class:profile={zone.scope === 'profile'}>{zone.scope === 'profile' ? t('map.scope.profile') : t('map.scope.server')}</span>
                      <span class="mu-tile-reason">{zoneReason(zone.id, zone.scope)}</span>
                    {/if}
                  </span>
                </button>
              {/each}
              <button type="button" class="mu-all-tile" class:complete={remainingZones.length === 0} disabled={remainingZones.length === 0 || isBusy} onclick={selectAll}>
                <span class="mu-all-ico"><svg class="mu-ico" aria-hidden="true"><use href={remainingZones.length === 0 && unlockable.length > 0 ? '#mu-ico-check' : '#mu-ico-expand'}></use></svg></span>
                <span class="mu-all-copy">
                  <b>{unlockable.length === 0 ? t('map.allOpenTitle') : remainingZones.length === 0 ? t('map.selectAllDone') : t('map.selectAll')}</b>
                  <small>{unlockable.length === 0 ? t('map.allOpenNote') : remainingZones.length === 0 ? t('map.allDoneNote', { n: unlockable.length }) : t('map.remaining', { n: remainingZones.length })}</small>
                </span>
                {#if remainingZones.length > 0}
                  <svg class="mu-ico mu-all-arrow" aria-hidden="true"><use href="#mu-ico-arrow-right"></use></svg>
                {/if}
              </button>
            </div>
          {/if}

          <div class="mu-board-foot">
            <div class="mu-legend">
              <span class="open"><i aria-hidden="true"></i>{t('map.legend.open')}</span>
              <span class="staged"><i aria-hidden="true"></i>{t('map.legend.staged')}</span>
              <span><i aria-hidden="true"></i>{t('map.legend.rest')}</span>
            </div>
            <span class="mu-data-note">{t('map.dataNote')}</span>
          </div>
        </section>

        <aside class="mu-plan" aria-labelledby="muPlanTitle">
          <div class="mu-plan-head">
            <span class="mu-plan-mark"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-key"></use></svg></span>
            <div><h2 id="muPlanTitle">{t('map.plan.title')}</h2><p>{t('map.plan.sub')}</p></div>
            <span class="mu-chip" class:neutral={pendingCount === 0 && !hasApplied} class:done={pendingCount === 0 && hasApplied}><i aria-hidden="true"></i>{pendingCount > 0 ? t('map.plan.draft') : hasApplied ? t('map.plan.applied') : t('map.plan.idle')}</span>
          </div>

          <div class="mu-plan-hero">
            <div class="mu-count-copy">
              <strong>{pendingCount}</strong>
              <div><span>{planCaption}</span><small>{t('map.plan.hint')}</small></div>
            </div>
            <div class="mu-ring" role="img" aria-label={`${pendingCount} / ${total} · ${percent}%`}>
              <svg viewBox="0 0 78 78" aria-hidden="true"><circle class="mu-ring-track" cx="39" cy="39" r="30"></circle><circle class="mu-ring-value" cx="39" cy="39" r="30" stroke-dasharray={RING} stroke-dashoffset={ringOffset}></circle></svg>
              <span class="mu-ring-center"><b>{percent}%</b><small>{t('map.plan.selected')}</small></span>
            </div>
          </div>

          <div class="mu-seg-track" aria-hidden="true">
            {#if openCount > 0}<i class="open" style={`flex:${openCount} 1 0`}></i>{/if}
            {#if pendingCount > 0}<i class="staged" style={`flex:${pendingCount} 1 0`}></i>{/if}
            {#if restCount > 0}<i class="rest" style={`flex:${restCount} 1 0`}></i>{/if}
          </div>
          <div class="mu-plan-legend">
            <span class="open"><i aria-hidden="true"></i>{t('map.legend.open')}<b>{openCount}</b></span>
            <span class="staged"><i aria-hidden="true"></i>{t('map.legend.staged')}<b>{pendingCount}</b></span>
            <span class="rest"><i aria-hidden="true"></i>{t('map.legend.rest')}<b>{restCount}</b></span>
          </div>
          <div class="mu-rule" aria-hidden="true"></div>

          <div class="mu-section-cap"><h3>{t('map.plan.scopeTitle')}</h3><span>{t('map.plan.scopeHint')}</span></div>
          <div class="mu-scope-box save">
            <span class="mu-scope-mark"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-user"></use></svg></span>
            <div class="mu-scope-content">
              <div class="mu-scope-title"><b>{t('map.scope.profile')}</b><span>{t('map.plan.countN', { n: profilePending.length })}</span></div>
              <p>{t('map.plan.profileDesc')}</p>
              <div class="mu-chips" class:empty={profilePending.length === 0} data-empty={t('map.plan.none')}>
                {#each profilePending as zone (zone.id)}<span class="mu-tag">{zoneLabel(zone.id)}</span>{/each}
              </div>
            </div>
          </div>
          <div class="mu-scope-box server">
            <span class="mu-scope-mark"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-server"></use></svg></span>
            <div class="mu-scope-content">
              <div class="mu-scope-title"><b>{t('map.scope.server')}</b><em>{t('map.scope.global')}</em><span>{t('map.plan.countN', { n: serverPending.length })}</span></div>
              <p>{t('map.plan.serverDesc')}</p>
              <div class="mu-chips" class:empty={serverPending.length === 0} data-empty={t('map.plan.none')}>
                {#each serverPending as zone (zone.id)}<span class="mu-tag">{zoneLabel(zone.id)}</span>{/each}
              </div>
            </div>
          </div>

          <div class="mu-boundary"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-info"></use></svg><p>{t('map.plan.boundary')}</p></div>
          <div class="mu-assurances">
            <div class="mu-assurance"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-shield"></use></svg><div><b>{t('map.plan.backupTitle')}</b><small>{t('map.plan.backupDesc')}</small></div></div>
            <div class="mu-assurance"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-restart"></use></svg><div><b>{t('map.plan.restartTitle')}</b><small>{t('map.plan.restartDesc')}</small></div></div>
          </div>
          {#if actionError}
            <div class="mu-action-error" role="alert"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-info"></use></svg><span>{actionError}</span></div>
          {/if}
          <div class="mu-plan-actions">
            <button type="button" class="mu-apply" disabled={pendingCount === 0 || isBusy} onclick={() => openModal('apply')}>
              <svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-key"></use></svg><span>{applyLabel}</span>
              {#if pendingCount > 0}<span class="mu-apply-count">{t('map.plan.countN', { n: pendingCount })}</span>{/if}
            </button>
          </div>
        </aside>
      </div>
    {/if}
  </div>
</div>

{#if modalMode}
  {@const applying = modalMode === 'apply'}
  <div class="mu-modal-layer" use:portal>
    <button type="button" class="mu-modal-backdrop" tabindex="-1" aria-label={t('map.dlg.close')} disabled={working} onclick={closeModal}></button>
    <div class="mu-modal" role="dialog" aria-modal="true" aria-labelledby="muModalTitle" aria-describedby="muModalLead" tabindex="-1" bind:this={modalEl}>
      <div class="mu-modal-head">
        <span class="mu-modal-mark"><svg class="mu-ico" aria-hidden="true"><use href={applying ? '#mu-ico-key' : '#mu-ico-undo'}></use></svg></span>
        <div class="mu-modal-copy">
          <h2 id="muModalTitle">{applying ? t('map.dlg.applyTitle', { n: pendingCount }) : t('map.dlg.restoreTitle')}</h2>
          <p id="muModalLead">{applying ? t('map.dlg.applyLead') : t('map.dlg.restoreLead')}</p>
        </div>
        <button type="button" class="mu-modal-close" aria-label={t('map.dlg.close')} disabled={working} onclick={closeModal}><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-x"></use></svg></button>
      </div>
      {#if applying}
        <div class="mu-modal-summary">
          {#if profilePending.length > 0}
            <div class="mu-modal-scope">
              <svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-user"></use></svg>
              <div><b>{t('map.scope.profile')}</b><p>{t('map.dlg.saveBefore')}<strong>{formatList(profilePending.map((z) => zoneLabel(z.id)))}</strong>{t('map.dlg.saveAfter')}</p></div>
            </div>
          {/if}
          {#if serverPending.length > 0}
            <div class="mu-modal-scope global">
              <svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-server"></use></svg>
              <div><b>{t('map.dlg.serverTitle')}</b><p>{t('map.dlg.serverBefore')}<strong>{formatList(serverPending.map((z) => zoneLabel(z.id)))}</strong>{t('map.dlg.serverAfter')}</p></div>
            </div>
          {/if}
        </div>
      {:else}
        <div class="mu-modal-restore">
          <div class="mu-modal-scope restore-row">
            <svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-undo"></use></svg>
            <div><b>{t('map.dlg.restoreRowTitle')}</b><p>{t('map.dlg.restoreRowDesc')}</p></div>
          </div>
        </div>
      {/if}
      <div class="mu-modal-backup"><svg class="mu-ico" aria-hidden="true"><use href="#mu-ico-shield"></use></svg>{t(applying ? 'map.dlg.backup' : 'map.dlg.restoreBackup')}</div>
      <div class="mu-modal-foot">
        <button type="button" class="mu-modal-btn" disabled={working} onclick={closeModal}>{t('map.dlg.cancel')}</button>
        <button type="button" class="mu-modal-btn primary" bind:this={confirmEl} disabled={working} onclick={confirmModal}>
          {#if working}<span class="mu-spinner" aria-hidden="true"></span>{/if}{applying ? t('map.dlg.confirmApply') : t('map.dlg.confirmRestore')}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .mu-page {
    position: relative;
    isolation: isolate;
    flex: 1;
    min-height: 0;
    height: 100%;
    overflow-x: hidden;
    overflow-y: auto;
    padding: 44px 34px 0;
    color: var(--phx-text);
    font: 14px/1.45 var(--phx-font-sans);
    background:
      radial-gradient(1050px 600px at 91% -8%, color-mix(in srgb, var(--phx-accent) 13%, transparent), transparent 68%),
      radial-gradient(760px 520px at -3% 108%, color-mix(in srgb, var(--phx-warn) 5%, transparent), transparent 72%),
      linear-gradient(180deg, var(--phx-win-bg), var(--phx-surface) 155%);
    -webkit-font-smoothing: antialiased;
  }
  .mu-page::before {
    content: 'ACCESS';
    position: absolute;
    z-index: -1;
    right: 0;
    top: 55px;
    font: italic 900 228px/1 var(--phx-font-sans);
    letter-spacing: -.085em;
    color: var(--phx-text);
    opacity: .018;
    pointer-events: none;
  }
  .mu-page::after {
    content: '';
    position: absolute;
    z-index: -1;
    inset: 0;
    pointer-events: none;
    opacity: .26;
    background-image:
      linear-gradient(color-mix(in srgb, var(--phx-text) 4%, transparent) 1px, transparent 1px),
      linear-gradient(90deg, color-mix(in srgb, var(--phx-text) 4%, transparent) 1px, transparent 1px);
    background-size: 64px 64px;
    -webkit-mask-image: linear-gradient(180deg, transparent, black 18%, black 68%, transparent);
    mask-image: linear-gradient(180deg, transparent, black 18%, black 68%, transparent);
  }
  .mu-ambient {
    position: absolute;
    z-index: -2;
    inset: 0;
    pointer-events: none;
    background: radial-gradient(640px 320px at 75% 0%, color-mix(in srgb, var(--phx-accent) 8%, transparent), transparent 72%);
  }
  .mu-stage {
    position: relative;
    display: flex;
    flex-direction: column;
    width: 100%;
    max-width: 1800px;
    margin: 0 auto;
    padding-bottom: 104px;
  }
  :where(.mu-page button, .mu-modal-layer button) {
    font: inherit;
    color: inherit;
    border: 0;
    padding: 0;
    background: none;
    cursor: pointer;
  }
  :where(.mu-page button:focus-visible, .mu-modal-layer button:focus-visible) {
    outline: 2px solid var(--phx-accent);
    outline-offset: 2px;
  }
  .mu-ico {
    display: block;
    width: 20px;
    height: 20px;
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  /* 页头 */
  .mu-intro {
    height: 88px;
    flex: none;
    margin-top: 24px;
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 30px;
  }
  .mu-kicker {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
    color: var(--phx-accent);
    font: 800 10px/1 var(--phx-font-sans);
    letter-spacing: .19em;
  }
  .mu-kicker::before {
    content: '';
    width: 17px;
    height: 1px;
    background: var(--phx-accent);
    box-shadow: 0 0 10px var(--phx-accent);
  }
  .mu-title {
    margin: 0;
    font-size: 42px;
    line-height: 1;
    letter-spacing: -1.1px;
    font-weight: 850;
    color: var(--phx-text);
    background: linear-gradient(90deg, var(--phx-text) 0 42%, color-mix(in srgb, var(--phx-accent) 78%, var(--phx-text)) 66%, var(--phx-accent) 100%);
    -webkit-background-clip: text;
    background-clip: text;
    -webkit-text-fill-color: transparent;
  }
  .mu-lead {
    margin: 9px 0 0;
    color: var(--phx-text-2);
    font-size: 12.5px;
    line-height: 1.45;
    letter-spacing: .12px;
  }
  .mu-intro-side {
    display: flex;
    align-items: center;
    gap: 9px;
    padding-bottom: 4px;
  }
  .mu-draft-summary {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 14px;
    border-radius: 10px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 27%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 7%, var(--phx-surface));
    font-size: 11.5px;
    font-weight: 650;
    color: color-mix(in srgb, var(--phx-accent) 42%, var(--phx-text));
    white-space: nowrap;
    transition: border-color .15s, color .15s, background .15s;
  }
  .mu-draft-summary i {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--phx-accent);
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--phx-accent) 13%, transparent);
  }
  .mu-draft-summary.neutral {
    border-color: var(--phx-sep);
    background: var(--phx-surface);
    color: var(--phx-text-2);
  }
  .mu-draft-summary.neutral i {
    background: var(--phx-text-3);
    box-shadow: none;
  }
  .mu-draft-summary.done {
    border-color: color-mix(in srgb, var(--phx-green) 26%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-green) 7%, var(--phx-surface));
    color: var(--phx-green);
  }
  .mu-draft-summary.done i {
    background: var(--phx-green);
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--phx-green) 12%, transparent);
  }
  .mu-ghost {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    height: 38px;
    padding: 0 13px;
    border-radius: 10px;
    border: 1px solid var(--phx-sep-strong);
    background: color-mix(in srgb, var(--phx-surface-2) 88%, transparent);
    color: var(--phx-text);
    font-size: 11.5px;
    font-weight: 700;
    white-space: nowrap;
    transition: transform .15s ease-out, border-color .15s, background .15s, opacity .15s;
  }
  .mu-ghost .mu-ico {
    width: 15px;
    height: 15px;
    stroke-width: 1.9;
  }
  .mu-ghost:hover:not(:disabled) {
    background: var(--phx-surface-3);
    border-color: color-mix(in srgb, var(--phx-text-3) 68%, var(--phx-sep));
    transform: translateY(-1px);
  }
  .mu-ghost:active:not(:disabled) { transform: translateY(0); }
  .mu-ghost:disabled { opacity: .38; cursor: not-allowed; }

  /* 加载与错误状态 */
  .mu-state-card {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 10px;
    min-height: 240px;
    margin-top: 16px;
    padding: 24px;
    border-radius: 18px;
    border: 1px solid var(--phx-sep);
    background: linear-gradient(180deg, color-mix(in srgb, var(--phx-surface-2) 90%, transparent), color-mix(in srgb, var(--phx-surface) 94%, transparent));
    color: var(--phx-text-2);
    font-size: 13px;
  }
  .mu-state-card.error {
    justify-content: flex-start;
    align-items: center;
    min-height: 96px;
    color: var(--phx-danger);
  }
  .mu-state-card.error > div {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    flex: 1;
  }
  .mu-state-card.error strong { color: var(--phx-text); font-size: 13px; }
  .mu-state-card.error span { color: var(--phx-text-2); font-size: 11.5px; word-break: break-word; }
  .mu-state-card.error .mu-ghost { color: var(--phx-text); }
  .mu-spinner {
    width: 13px;
    height: 13px;
    flex: none;
    display: inline-block;
    border-radius: 50%;
    border: 2px solid color-mix(in srgb, currentColor 25%, transparent);
    border-top-color: currentColor;
    animation: mu-spin .7s linear infinite;
  }

  /* 主便当区 */
  .mu-workspace {
    display: grid;
    grid-template-columns: minmax(0, 1fr) clamp(370px, 25vw, 446px);
    gap: 16px;
    height: 708px;
    flex: none;
    margin-top: 16px;
  }
  .mu-board {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    padding: 20px 22px 15px;
    border-radius: 18px;
    border: 1px solid var(--phx-sep);
    background: linear-gradient(180deg, color-mix(in srgb, var(--phx-surface-2) 84%, transparent), color-mix(in srgb, var(--phx-surface) 94%, transparent));
    box-shadow: 0 20px 54px color-mix(in srgb, var(--phx-win-bg) 30%, transparent), inset 0 0 0 .5px color-mix(in srgb, var(--phx-text) 3.5%, transparent);
  }
  .mu-board-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    min-height: 34px;
  }
  .mu-board-title {
    display: flex;
    align-items: center;
    gap: 10px;
    white-space: nowrap;
  }
  .mu-title-icon {
    display: grid;
    place-items: center;
    width: 31px;
    height: 31px;
    border-radius: 9px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 30%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 11%, transparent);
    color: var(--phx-accent);
  }
  .mu-title-icon .mu-ico { width: 17px; height: 17px; }
  .mu-board-title h2 {
    margin: 0;
    font-size: 16px;
    line-height: 1;
    font-weight: 800;
    letter-spacing: -.1px;
  }
  .mu-board-title small {
    font: 700 9px/1 var(--phx-font-mono);
    letter-spacing: .14em;
    color: var(--phx-text-3);
    margin-left: 3px;
  }
  .mu-filters { display: flex; align-items: center; gap: 5px; }
  .mu-filter {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 11px;
    border-radius: 8px;
    border: 1px solid transparent;
    color: var(--phx-text-2);
    font-size: 11.5px;
    font-weight: 650;
    white-space: nowrap;
    transition: color .15s, background .15s, border-color .15s;
  }
  .mu-filter b {
    font: 650 10px/1 var(--phx-font-mono);
    color: var(--phx-text-3);
  }
  .mu-filter:hover { color: var(--phx-text); background: var(--phx-surface-3); }
  .mu-filter.on {
    color: var(--phx-accent);
    background: color-mix(in srgb, var(--phx-accent) 10%, transparent);
    border-color: color-mix(in srgb, var(--phx-accent) 28%, transparent);
  }
  .mu-filter.on b { color: var(--phx-accent); }
  .mu-board-empty {
    flex: 1;
    display: grid;
    place-items: center;
    color: var(--phx-text-2);
    font-size: 13px;
  }
  .mu-map-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    grid-template-rows: repeat(4, minmax(0, 1fr));
    gap: 10px;
    flex: 1;
    min-height: 0;
    margin-top: 14px;
  }
  .mu-map-tile {
    position: relative;
    isolation: isolate;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    min-width: 0;
    padding: 13px 15px 12px;
    text-align: left;
    border-radius: 13px;
    border: 1px solid var(--phx-sep);
    background: var(--phx-surface-2);
    overflow: hidden;
    transition: transform .15s ease-out, border-color .15s, background .15s, box-shadow .15s;
  }
  .mu-map-tile:not(.open):not(:disabled):hover {
    transform: translateY(-1px);
    border-color: var(--phx-sep-strong);
    background: var(--phx-surface-3);
    box-shadow: 0 12px 26px color-mix(in srgb, var(--phx-win-bg) 22%, transparent);
  }
  .mu-map-tile:not(.open):not(:disabled):active { transform: translateY(0); }
  .mu-map-tile:disabled { cursor: default; }
  .mu-map-tile.open {
    background: linear-gradient(145deg, color-mix(in srgb, var(--phx-green) 3.6%, var(--phx-surface-2)), var(--phx-surface-2));
  }
  .mu-map-tile.selected {
    border-color: color-mix(in srgb, var(--phx-accent) 56%, var(--phx-sep-strong));
    background:
      radial-gradient(290px 160px at 102% -8%, color-mix(in srgb, var(--phx-accent) 18%, transparent), transparent 72%),
      linear-gradient(140deg, color-mix(in srgb, var(--phx-surface-2) 93%, var(--phx-accent) 3%), var(--phx-surface-2));
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--phx-accent) 9%, transparent), 0 10px 28px color-mix(in srgb, var(--phx-accent) 7%, transparent);
  }
  .mu-map-tile.selected:not(:disabled):hover {
    border-color: color-mix(in srgb, var(--phx-accent) 74%, var(--phx-sep-strong));
    background:
      radial-gradient(290px 160px at 102% -8%, color-mix(in srgb, var(--phx-accent) 21%, transparent), transparent 72%),
      linear-gradient(140deg, var(--phx-surface-3), var(--phx-surface-2));
  }
  .mu-tile-art {
    position: absolute;
    z-index: -1;
    right: -10px;
    bottom: -18px;
    width: 132px;
    height: 132px;
    color: var(--phx-text);
    opacity: .05;
    pointer-events: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 2.3;
    stroke-linecap: round;
    stroke-linejoin: round;
    transition: opacity .15s, color .15s, transform .15s ease-out;
  }
  .mu-map-tile.open .mu-tile-art { color: var(--phx-green); opacity: .07; }
  .mu-map-tile.selected .mu-tile-art {
    color: var(--phx-accent);
    opacity: .23;
    transform: rotate(-4deg) scale(1.04);
  }
  .mu-tile-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .mu-tile-code {
    font: 700 9px/1 var(--phx-font-mono);
    letter-spacing: .14em;
    color: var(--phx-text-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .mu-tile-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 23px;
    padding: 0 8px;
    border-radius: 999px;
    border: 1px solid var(--phx-sep);
    background: color-mix(in srgb, var(--phx-surface) 72%, transparent);
    color: var(--phx-text-2);
    font-size: 10px;
    font-weight: 700;
    line-height: 1;
    white-space: nowrap;
    flex: none;
  }
  .mu-tile-badge .mu-ico { width: 10px; height: 10px; stroke-width: 2.1; }
  .mu-tile-badge.open {
    color: var(--phx-green);
    border-color: color-mix(in srgb, var(--phx-green) 20%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-green) 7%, transparent);
  }
  .mu-tile-badge.open i {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--phx-green);
    box-shadow: 0 0 7px color-mix(in srgb, var(--phx-green) 55%, transparent);
  }
  .mu-tile-badge.selected-badge {
    color: var(--phx-on-accent);
    border-color: var(--phx-accent);
    background: linear-gradient(180deg, color-mix(in srgb, var(--phx-accent) 78%, var(--phx-text)), var(--phx-accent));
    box-shadow: 0 4px 12px color-mix(in srgb, var(--phx-accent) 18%, transparent);
  }
  .mu-tile-name {
    font-size: 23px;
    line-height: 1.15;
    font-weight: 800;
    letter-spacing: -.3px;
    color: var(--phx-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .mu-tile-foot {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    min-height: 20px;
  }
  .mu-scope-pill {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 7px;
    border-radius: 5px;
    border: 1px solid var(--phx-sep);
    background: color-mix(in srgb, var(--phx-surface) 65%, transparent);
    color: var(--phx-text-2);
    font-size: 9.5px;
    font-weight: 700;
    white-space: nowrap;
  }
  .mu-scope-pill.profile {
    color: var(--phx-warn);
    border-color: color-mix(in srgb, var(--phx-warn) 24%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-warn) 6%, transparent);
  }
  .mu-map-tile.selected .mu-scope-pill:not(.profile) { color: var(--phx-text); border-color: var(--phx-sep-strong); }
  .mu-map-tile.selected .mu-scope-pill.profile { border-color: color-mix(in srgb, var(--phx-warn) 34%, var(--phx-sep)); }
  .mu-tile-reason {
    font-size: 10px;
    color: var(--phx-text-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .mu-tile-open-note {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: color-mix(in srgb, var(--phx-green) 64%, var(--phx-text-2));
    font-size: 10px;
    font-weight: 650;
  }
  .mu-tile-open-note .mu-ico { width: 11px; height: 11px; stroke-width: 2.1; }
  .mu-all-tile {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    padding: 0 16px;
    text-align: left;
    border-radius: 13px;
    border: 1px dashed color-mix(in srgb, var(--phx-accent) 38%, var(--phx-sep-strong));
    background: linear-gradient(135deg, color-mix(in srgb, var(--phx-accent) 5%, transparent), transparent);
    color: var(--phx-text);
    transition: transform .15s ease-out, border-color .15s, background .15s;
  }
  .mu-all-tile:hover:not(:disabled) {
    transform: translateY(-1px);
    border-color: color-mix(in srgb, var(--phx-accent) 68%, var(--phx-sep-strong));
    background: color-mix(in srgb, var(--phx-accent) 8%, transparent);
  }
  .mu-all-tile:active:not(:disabled) { transform: translateY(0); }
  .mu-all-ico {
    display: grid;
    place-items: center;
    width: 37px;
    height: 37px;
    flex: none;
    border-radius: 10px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 30%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 10%, transparent);
    color: var(--phx-accent);
  }
  .mu-all-ico .mu-ico { width: 18px; height: 18px; }
  .mu-all-copy { display: flex; flex-direction: column; gap: 5px; min-width: 0; }
  .mu-all-copy b { font-size: 13px; line-height: 1.15; font-weight: 780; white-space: nowrap; }
  .mu-all-copy small { font-size: 10.5px; line-height: 1.2; color: var(--phx-text-2); white-space: nowrap; }
  .mu-all-arrow { width: 16px; height: 16px; margin-left: auto; flex: none; color: var(--phx-accent); transition: transform .15s ease-out; }
  .mu-all-tile:hover .mu-all-arrow { transform: translateX(2px); }
  .mu-all-tile.complete {
    border-style: solid;
    border-color: var(--phx-sep);
    background: color-mix(in srgb, var(--phx-surface-2) 72%, transparent);
    cursor: default;
  }
  .mu-all-tile.complete .mu-all-ico { color: var(--phx-text-2); border-color: var(--phx-sep); background: var(--phx-surface); }
  .mu-board-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    min-height: 20px;
    margin-top: 11px;
    color: var(--phx-text-3);
    font-size: 10px;
    line-height: 1;
  }
  .mu-legend { display: flex; align-items: center; gap: 15px; }
  .mu-legend span { display: inline-flex; align-items: center; gap: 6px; white-space: nowrap; }
  .mu-legend i { width: 6px; height: 6px; border-radius: 50%; background: var(--phx-text-3); }
  .mu-legend .open i { background: var(--phx-green); }
  .mu-legend .staged i { background: var(--phx-accent); }
  .mu-data-note { white-space: nowrap; letter-spacing: .02em; }

  /* 解锁方案 */
  .mu-plan {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    padding: 20px 21px 19px;
    border-radius: 18px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 24%, var(--phx-sep));
    overflow: hidden;
    background:
      radial-gradient(350px 230px at 102% -4%, color-mix(in srgb, var(--phx-accent) 11%, transparent), transparent 72%),
      linear-gradient(180deg, var(--phx-surface-2), var(--phx-surface));
    box-shadow: 0 20px 54px color-mix(in srgb, var(--phx-win-bg) 30%, transparent), inset 0 0 0 .5px color-mix(in srgb, var(--phx-text) 3.5%, transparent);
  }
  .mu-plan::before {
    content: '';
    position: absolute;
    left: 28px;
    right: 28px;
    top: 0;
    height: 1px;
    background: linear-gradient(90deg, transparent, color-mix(in srgb, var(--phx-accent) 72%, transparent), transparent);
    pointer-events: none;
  }
  .mu-plan-head { display: flex; align-items: center; gap: 11px; }
  .mu-plan-mark {
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    flex: none;
    border-radius: 11px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 34%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 12%, transparent);
    color: var(--phx-accent);
    box-shadow: inset 0 0 14px color-mix(in srgb, var(--phx-accent) 6%, transparent);
  }
  .mu-plan-mark .mu-ico { width: 19px; height: 19px; stroke-width: 1.9; }
  .mu-plan-head h2 { margin: 0 0 4px; font-size: 16px; line-height: 1; font-weight: 800; letter-spacing: -.1px; }
  .mu-plan-head p { margin: 0; font-size: 10.5px; line-height: 1.1; color: var(--phx-text-3); }
  .mu-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 23px;
    margin-left: auto;
    padding: 0 8px;
    border-radius: 999px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 26%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 7%, transparent);
    font-size: 9.5px;
    font-weight: 700;
    color: var(--phx-accent);
    white-space: nowrap;
  }
  .mu-chip i { width: 5px; height: 5px; border-radius: 50%; background: currentColor; }
  .mu-chip.neutral { color: var(--phx-text-2); border-color: var(--phx-sep); background: var(--phx-surface-2); }
  .mu-chip.done {
    color: var(--phx-green);
    border-color: color-mix(in srgb, var(--phx-green) 25%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-green) 7%, transparent);
  }
  .mu-plan-hero {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    margin-top: 15px;
  }
  .mu-count-copy { display: flex; align-items: center; gap: 11px; min-width: 0; }
  .mu-count-copy strong {
    font: 700 58px/.82 Georgia, 'Times New Roman', serif;
    letter-spacing: -.055em;
    color: var(--phx-accent);
    text-shadow: 0 8px 30px color-mix(in srgb, var(--phx-accent) 20%, transparent);
    min-width: 37px;
    text-align: right;
  }
  .mu-count-copy div { display: flex; flex-direction: column; gap: 6px; padding-top: 4px; min-width: 0; }
  .mu-count-copy span { font-size: 15px; font-weight: 780; letter-spacing: .02em; color: var(--phx-text); white-space: nowrap; }
  .mu-count-copy small { font-size: 10.5px; color: var(--phx-text-2); white-space: nowrap; }
  .mu-ring { position: relative; width: 78px; height: 78px; flex: none; }
  .mu-ring svg { display: block; width: 100%; height: 100%; transform: rotate(-90deg); }
  .mu-ring-track { fill: none; stroke: var(--phx-sep-strong); stroke-width: 5; }
  .mu-ring-value {
    fill: none;
    stroke: var(--phx-accent);
    stroke-width: 5;
    stroke-linecap: round;
    transition: stroke-dashoffset .3s ease-out;
  }
  .mu-ring-center {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
  }
  .mu-ring-center b { font: 700 15px/1 var(--phx-font-mono); letter-spacing: -.03em; color: var(--phx-text); }
  .mu-ring-center small { font-size: 8px; line-height: 1; color: var(--phx-text-3); letter-spacing: .04em; }
  .mu-seg-track { display: flex; gap: 3px; height: 5px; margin-top: 15px; overflow: hidden; border-radius: 999px; }
  .mu-seg-track i { display: block; height: 100%; min-width: 0; border-radius: 999px; transition: flex-grow .3s ease-out, opacity .3s ease-out; }
  .mu-seg-track .open { background: color-mix(in srgb, var(--phx-green) 84%, var(--phx-surface)); opacity: .9; }
  .mu-seg-track .staged { background: linear-gradient(90deg, var(--phx-accent), color-mix(in srgb, var(--phx-accent) 76%, var(--phx-text))); }
  .mu-seg-track .rest { background: var(--phx-sep-strong); opacity: .64; }
  .mu-plan-legend {
    display: flex;
    align-items: center;
    gap: 15px;
    margin-top: 9px;
    color: var(--phx-text-3);
    font-size: 10px;
    line-height: 1;
  }
  .mu-plan-legend span { display: inline-flex; align-items: center; gap: 5px; white-space: nowrap; }
  .mu-plan-legend i { width: 5px; height: 5px; border-radius: 50%; background: currentColor; }
  .mu-plan-legend b { font-weight: 700; color: var(--phx-text-2); font-family: var(--phx-font-mono); font-size: 9.5px; }
  .mu-plan-legend .open { color: var(--phx-green); }
  .mu-plan-legend .staged { color: var(--phx-accent); }
  .mu-plan-legend .rest { color: var(--phx-text-3); }
  .mu-rule { height: 1px; margin: 15px 0 13px; background: linear-gradient(90deg, var(--phx-sep-strong), var(--phx-sep) 45%, transparent); }
  .mu-section-cap { display: flex; align-items: center; justify-content: space-between; margin-bottom: 8px; }
  .mu-section-cap h3 { margin: 0; font-size: 11px; line-height: 1; font-weight: 780; letter-spacing: .05em; color: var(--phx-text-2); }
  .mu-section-cap span { font-size: 9.5px; color: var(--phx-text-3); }
  .mu-scope-box {
    display: flex;
    gap: 10px;
    padding: 10px 11px;
    border-radius: 12px;
    border: 1px solid var(--phx-sep);
    background: color-mix(in srgb, var(--phx-surface-2) 88%, transparent);
  }
  .mu-scope-box + .mu-scope-box { margin-top: 8px; }
  .mu-scope-box.save { border-color: color-mix(in srgb, var(--phx-accent) 21%, var(--phx-sep)); }
  .mu-scope-box.server { border-color: color-mix(in srgb, var(--phx-warn) 16%, var(--phx-sep)); }
  .mu-scope-mark {
    display: grid;
    place-items: center;
    width: 29px;
    height: 29px;
    flex: none;
    border-radius: 8px;
    background: var(--phx-surface);
    border: 1px solid var(--phx-sep);
    color: var(--phx-text-2);
  }
  .mu-scope-box.save .mu-scope-mark {
    color: var(--phx-accent);
    border-color: color-mix(in srgb, var(--phx-accent) 25%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 7%, var(--phx-surface));
  }
  .mu-scope-box.server .mu-scope-mark {
    color: var(--phx-warn);
    border-color: color-mix(in srgb, var(--phx-warn) 22%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-warn) 6%, var(--phx-surface));
  }
  .mu-scope-mark .mu-ico { width: 15px; height: 15px; }
  .mu-scope-content { flex: 1; min-width: 0; }
  .mu-scope-title { display: flex; align-items: center; gap: 6px; min-height: 19px; }
  .mu-scope-title b { font-size: 12px; line-height: 1; font-weight: 750; color: var(--phx-text); white-space: nowrap; }
  .mu-scope-title em {
    font-style: normal;
    display: inline-flex;
    align-items: center;
    height: 17px;
    padding: 0 5px;
    border-radius: 4px;
    background: color-mix(in srgb, var(--phx-warn) 11%, transparent);
    color: var(--phx-warn);
    font-size: 8.5px;
    font-weight: 700;
    line-height: 1;
    white-space: nowrap;
  }
  .mu-scope-title span { margin-left: auto; color: var(--phx-text-3); font-size: 9.5px; white-space: nowrap; }
  .mu-scope-content p { margin: 4px 0 0; font-size: 10px; line-height: 1.25; color: var(--phx-text-3); }
  .mu-chips { display: flex; flex-wrap: wrap; gap: 5px; margin-top: 7px; min-height: 20px; }
  .mu-chips.empty::before { content: attr(data-empty); font-size: 10px; line-height: 20px; color: var(--phx-text-3); }
  .mu-tag {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 7px;
    border-radius: 5px;
    border: 1px solid var(--phx-sep-strong);
    background: var(--phx-surface);
    color: var(--phx-text);
    font-size: 10px;
    font-weight: 650;
    line-height: 1;
    white-space: nowrap;
  }
  .mu-scope-box.save .mu-tag {
    border-color: color-mix(in srgb, var(--phx-accent) 27%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 8%, var(--phx-surface));
    color: var(--phx-accent);
  }
  .mu-scope-box.server .mu-tag { border-color: color-mix(in srgb, var(--phx-warn) 18%, var(--phx-sep-strong)); color: var(--phx-text); }
  .mu-boundary {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin-top: 11px;
    padding: 8px 10px;
    border-radius: 9px;
    background: color-mix(in srgb, var(--phx-warn) 5%, transparent);
    border: 1px solid color-mix(in srgb, var(--phx-warn) 13%, var(--phx-sep));
  }
  .mu-boundary .mu-ico { width: 13px; height: 13px; margin-top: 1px; color: var(--phx-warn); stroke-width: 1.9; }
  .mu-boundary p { margin: 0; font-size: 10px; line-height: 1.5; color: color-mix(in srgb, var(--phx-text-2) 88%, var(--phx-warn)); }
  .mu-assurances { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; margin-top: 10px; }
  .mu-assurance { display: flex; align-items: center; gap: 7px; min-width: 0; }
  .mu-assurance .mu-ico { width: 15px; height: 15px; color: var(--phx-accent); stroke-width: 1.9; }
  .mu-assurance div { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .mu-assurance b { font-size: 10px; line-height: 1.2; font-weight: 700; color: var(--phx-text); white-space: nowrap; }
  .mu-assurance small { font-size: 8.5px; line-height: 1.2; color: var(--phx-text-3); white-space: nowrap; }
  .mu-action-error {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    margin-top: 10px;
    padding: 8px 10px;
    border-radius: 9px;
    border: 1px solid color-mix(in srgb, var(--phx-danger) 30%, var(--phx-sep));
    background: var(--phx-danger-bg);
    color: var(--phx-danger);
    font-size: 10.5px;
    line-height: 1.45;
    max-height: 74px;
    overflow: auto;
  }
  .mu-action-error .mu-ico { width: 14px; height: 14px; margin-top: 1px; }
  .mu-action-error span { min-width: 0; word-break: break-word; }
  .mu-plan-actions { margin-top: auto; padding-top: 14px; }
  .mu-apply {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    position: relative;
    width: 100%;
    height: 48px;
    padding: 0 92px 0 16px;
    border-radius: 11px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 72%, var(--phx-warn));
    background: linear-gradient(180deg, color-mix(in srgb, var(--phx-accent) 78%, var(--phx-text)), var(--phx-accent));
    color: var(--phx-on-accent);
    font-size: 14px;
    font-weight: 850;
    letter-spacing: .02em;
    box-shadow: 0 9px 24px color-mix(in srgb, var(--phx-accent) 23%, transparent), inset 0 1px color-mix(in srgb, var(--phx-text) 25%, transparent);
    transition: transform .15s ease-out, filter .15s, box-shadow .15s;
  }
  .mu-apply > .mu-ico { width: 17px; height: 17px; stroke-width: 2; }
  .mu-apply:hover:not(:disabled) {
    transform: translateY(-1px);
    filter: brightness(1.055);
    box-shadow: 0 12px 30px color-mix(in srgb, var(--phx-accent) 29%, transparent), inset 0 1px color-mix(in srgb, var(--phx-text) 25%, transparent);
  }
  .mu-apply:active:not(:disabled) { transform: translateY(0); filter: brightness(.98); }
  .mu-apply:disabled {
    cursor: not-allowed;
    color: var(--phx-text-3);
    border-color: var(--phx-sep);
    background: var(--phx-surface-2);
    box-shadow: none;
    filter: none;
  }
  .mu-apply-count {
    position: absolute;
    right: 11px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 44px;
    height: 24px;
    padding: 0 8px;
    border-radius: 6px;
    background: color-mix(in srgb, var(--phx-on-accent) 14%, transparent);
    color: var(--phx-on-accent);
    font: 800 10px/1 var(--phx-font-mono);
    letter-spacing: .01em;
  }
  .mu-apply:disabled .mu-apply-count { background: color-mix(in srgb, var(--phx-text) 5%, transparent); color: var(--phx-text-3); }

  /* 确认层：挂到 body，使用视口定位与实心底，不依赖页面内滚动容器 */
  .mu-modal-layer {
    position: fixed;
    z-index: 9000;
    inset: 0;
    display: grid;
    place-items: center;
    padding: 24px;
    color: var(--phx-text);
    font: 14px/1.45 var(--phx-font-sans);
    animation: mu-fade-in .15s ease-out;
    -webkit-font-smoothing: antialiased;
  }
  .mu-modal-layer .mu-modal-backdrop {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    border-radius: 0;
    background: color-mix(in srgb, var(--phx-win-bg) 78%, transparent);
    -webkit-backdrop-filter: blur(9px);
    backdrop-filter: blur(9px);
    cursor: default;
  }
  .mu-modal {
    position: relative;
    z-index: 1;
    width: 520px;
    max-width: 100%;
    padding: 23px 23px 20px;
    border-radius: 17px;
    border: 1px solid var(--phx-sep-strong);
    background:
      radial-gradient(340px 180px at 100% 0%, color-mix(in srgb, var(--phx-accent) 10%, transparent), transparent 75%),
      linear-gradient(180deg, var(--phx-surface-2), var(--phx-surface));
    box-shadow: 0 30px 90px color-mix(in srgb, var(--phx-win-bg) 62%, transparent), inset 0 1px color-mix(in srgb, var(--phx-text) 4%, transparent);
    animation: mu-modal-up .18s ease-out;
  }
  .mu-modal::before {
    content: '';
    position: absolute;
    left: 26px;
    right: 26px;
    top: 0;
    height: 1px;
    background: linear-gradient(90deg, transparent, color-mix(in srgb, var(--phx-accent) 78%, transparent), transparent);
  }
  .mu-modal-head { display: flex; align-items: flex-start; gap: 12px; }
  .mu-modal-mark {
    display: grid;
    place-items: center;
    width: 39px;
    height: 39px;
    flex: none;
    border-radius: 11px;
    border: 1px solid color-mix(in srgb, var(--phx-accent) 34%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-accent) 11%, transparent);
    color: var(--phx-accent);
  }
  .mu-modal-mark .mu-ico { width: 19px; height: 19px; }
  .mu-modal-copy { min-width: 0; flex: 1; }
  .mu-modal-head h2 { margin: 1px 0 5px; font-size: 20px; line-height: 1.2; font-weight: 820; letter-spacing: -.25px; }
  .mu-modal-head p { margin: 0; color: var(--phx-text-2); font-size: 11.5px; line-height: 1.5; }
  .mu-modal-close {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    flex: none;
    margin: -3px -4px 0 auto;
    border-radius: 8px;
    color: var(--phx-text-3);
    transition: color .15s, background .15s;
  }
  .mu-modal-close:hover:not(:disabled) { color: var(--phx-text); background: var(--phx-surface-3); }
  .mu-modal-close .mu-ico { width: 16px; height: 16px; }
  .mu-modal-summary { display: grid; gap: 8px; margin-top: 17px; }
  .mu-modal-restore { margin-top: 17px; }
  .mu-modal-scope {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 11px 12px;
    border-radius: 11px;
    border: 1px solid var(--phx-sep);
    background: color-mix(in srgb, var(--phx-surface-2) 86%, transparent);
  }
  .mu-modal-scope.global {
    border-color: color-mix(in srgb, var(--phx-warn) 22%, var(--phx-sep));
    background: color-mix(in srgb, var(--phx-warn) 4%, var(--phx-surface-2));
  }
  .mu-modal-scope > .mu-ico { width: 17px; height: 17px; margin-top: 1px; color: var(--phx-accent); }
  .mu-modal-scope.global > .mu-ico { color: var(--phx-warn); }
  .mu-modal-scope.restore-row > .mu-ico { color: var(--phx-accent); }
  .mu-modal-scope > div { min-width: 0; }
  .mu-modal-scope b { display: block; font-size: 11.5px; line-height: 1.25; font-weight: 750; color: var(--phx-text); }
  .mu-modal-scope p { margin: 3px 0 0; font-size: 10.5px; line-height: 1.5; color: var(--phx-text-2); }
  .mu-modal-scope p strong { font-weight: 700; color: var(--phx-text); }
  .mu-modal-backup {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 11px;
    padding: 0 2px;
    color: var(--phx-text-2);
    font-size: 10.5px;
    line-height: 1.5;
  }
  .mu-modal-backup .mu-ico { width: 15px; height: 15px; color: var(--phx-green); }
  .mu-modal-foot { display: flex; justify-content: flex-end; gap: 8px; margin-top: 18px; }
  .mu-modal-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    height: 38px;
    padding: 0 16px;
    border-radius: 9px;
    border: 1px solid var(--phx-sep-strong);
    background: var(--phx-surface-3);
    color: var(--phx-text);
    font-size: 11.5px;
    font-weight: 700;
    transition: transform .15s ease-out, filter .15s, background .15s;
  }
  .mu-modal-btn:hover:not(:disabled) { background: var(--phx-surface-3); transform: translateY(-1px); filter: brightness(1.06); }
  .mu-modal-btn.primary {
    min-width: 142px;
    border-color: var(--phx-accent);
    background: linear-gradient(180deg, color-mix(in srgb, var(--phx-accent) 78%, var(--phx-text)), var(--phx-accent));
    color: var(--phx-on-accent);
    font-weight: 820;
    box-shadow: 0 6px 18px color-mix(in srgb, var(--phx-accent) 20%, transparent);
  }
  .mu-modal-btn.primary:hover:not(:disabled) { filter: brightness(1.055); }
  .mu-modal-btn:disabled, .mu-modal-close:disabled { opacity: .55; cursor: not-allowed; transform: none; }
  @keyframes mu-spin { to { transform: rotate(360deg); } }
  @keyframes mu-fade-in { from { opacity: 0; } to { opacity: 1; } }
  @keyframes mu-modal-up {
    from { opacity: 0; transform: translateY(8px) scale(.985); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }
  @media (max-width: 1250px) {
    .mu-page { padding-left: 20px; padding-right: 20px; }
    .mu-workspace { grid-template-columns: minmax(0, 1fr) 360px; }
    .mu-plan-hero { gap: 8px; }
    .mu-count-copy { gap: 8px; }
    .mu-count-copy span { font-size: 14px; line-height: 1.25; white-space: normal; }
    .mu-count-copy small { line-height: 1.3; white-space: normal; }
    .mu-map-tile { padding: 12px 13px 11px; }
    .mu-tile-top { gap: 5px; }
    .mu-tile-code { font-size: 8px; letter-spacing: .08em; }
    .mu-tile-badge { height: 22px; gap: 3px; padding: 0 6px; font-size: 9.5px; }
    .mu-tile-name { font-size: 21px; }
    .mu-tile-reason { font-size: 9.5px; }
  }
  /* 默认窗口高度较宽屏稿图矮：收紧纵向留白，把方案按钮和整张地图板留在首屏。 */
  @media (max-height: 920px) {
    .mu-page { padding-top: 26px; }
    .mu-stage { padding-bottom: 70px; }
    .mu-intro { height: 72px; margin-top: 8px; }
    .mu-kicker { margin-bottom: 6px; }
    .mu-title { font-size: 36px; letter-spacing: -.8px; }
    .mu-lead { margin-top: 7px; font-size: 12px; }
    .mu-workspace { height: clamp(568px, calc(100vh - 199px), 676px); margin-top: 10px; }
    .mu-plan { padding: 16px 20px 14px; }
    .mu-plan-hero { margin-top: 9px; }
    .mu-seg-track { margin-top: 11px; }
    .mu-plan-legend { margin-top: 7px; }
    .mu-rule { margin: 11px 0 10px; }
    .mu-section-cap { margin-bottom: 6px; }
    .mu-scope-box { padding: 8px 11px; }
    .mu-scope-box + .mu-scope-box { margin-top: 7px; }
    .mu-boundary { margin-top: 8px; padding: 7px 10px; }
    .mu-assurances { margin-top: 8px; }
    .mu-plan-actions { padding-top: 10px; }
    .mu-apply { height: 46px; }
  }
  @media (max-width: 1040px) {
    .mu-workspace { grid-template-columns: minmax(0, 1fr); height: auto; }
    .mu-board { height: 596px; }
  }
  @media (prefers-reduced-motion: reduce) {
    .mu-page *, .mu-page *::before, .mu-page *::after,
    .mu-modal-layer *, .mu-modal-layer *::before, .mu-modal-layer *::after {
      animation-duration: .001ms !important;
      transition-duration: .001ms !important;
    }
    .mu-map-tile:hover, .mu-ghost:hover, .mu-apply:hover, .mu-all-tile:hover, .mu-modal-btn:hover { transform: none; }
  }
</style>
