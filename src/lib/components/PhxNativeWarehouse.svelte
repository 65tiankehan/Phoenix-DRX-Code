<script lang="ts">
  /**
   * SPT 5.0 原生仓库只读投影。此组件不导入旧仓库编辑层，也没有写命令、输入框或假开关。
   * 模板尺寸 / 位置只用于只读绘制；后端已将不可确认的物品标为不可画并保留在明细。
   */
  import {
    phxNativeWarehouse,
    type PhxNativeWarehouseItem as Item,
    type PhxNativeWarehouseRole as Role,
    type PhxNativeWarehouseView as View
  } from '$lib/ipc'
  import { t, type MessageKey } from '$lib/i18n/i18n.svelte'

  let { profileId }: { profileId: string } = $props()

  let view = $state<View | null>(null)
  let loading = $state(true)
  let failed = $state(false)
  let selectedRole = $state('pmc')
  let selectedKey = $state<number | null>(null)
  let seq = 0

  let active = $derived(
    view?.roles.find((r) => r.role === selectedRole) ?? view?.roles[0] ?? null
  )
  let placed = $derived(active ? active.items.filter((it) => placeable(active!, it)).length : 0)
  let unplaced = $derived(
    active ? active.items.map((item, index) => ({ item, index })).filter(({ item }) => !placeable(active!, item)) : []
  )
  let selected = $derived(
    active && selectedKey !== null ? (active.items[selectedKey] ?? null) : null
  )

  function isPositiveInt(n: number | null): n is number {
    return n !== null && Number.isInteger(n) && n > 0
  }

  function isIndex(n: number | null): n is number {
    return n !== null && Number.isInteger(n) && n >= 0
  }

  function placeable(role: Role, item: Item): boolean {
    if (role.state !== 'ready' || !item.renderable) return false
    if (!isPositiveInt(role.cols) || !isPositiveInt(role.rows)) return false
    if (!isIndex(item.x) || !isIndex(item.y)) return false
    if (!isPositiveInt(item.templateWidth) || !isPositiveInt(item.templateHeight)) return false
    return item.x + item.templateWidth <= role.cols && item.y + item.templateHeight <= role.rows
  }

  function boxStyle(role: Role, item: Item): string {
    const cols = role.cols ?? 1
    const rows = role.rows ?? 1
    const left = ((item.x ?? 0) / cols) * 100
    const top = ((item.y ?? 0) / rows) * 100
    const width = ((item.templateWidth ?? 1) / cols) * 100
    const height = ((item.templateHeight ?? 1) / rows) * 100
    return `left:${left}%;top:${top}%;width:${width}%;height:${height}%`
  }

  function roleLabel(role: string): string {
    if (role === 'pmc') return t('native.warehouse.role.pmc')
    if (role === 'scav') return t('native.warehouse.role.scav')
    return t('native.warehouse.role.other')
  }

  const issueKeys: Record<string, string> = {
    inventory_missing: 'native.warehouse.issue.inventory_missing',
    stash_reference_invalid: 'native.warehouse.issue.stash_reference_invalid',
    inventory_items_invalid: 'native.warehouse.issue.inventory_items_invalid',
    stash_root_missing: 'native.warehouse.issue.stash_root_missing',
    duplicate_item_id: 'native.warehouse.issue.duplicate_item_id',
    container_template_missing: 'native.warehouse.issue.container_template_missing',
    container_grid_missing: 'native.warehouse.issue.container_grid_missing',
    container_grid_ambiguous: 'native.warehouse.issue.container_grid_ambiguous',
    container_grid_invalid: 'native.warehouse.issue.container_grid_invalid',
    item_id_invalid: 'native.warehouse.issue.item_id_invalid',
    missing_template: 'native.warehouse.issue.missing_template',
    location_invalid: 'native.warehouse.issue.location_invalid',
    name_unresolved: 'native.warehouse.issue.name_unresolved',
    stack_count_invalid: 'native.warehouse.issue.stack_count_invalid',
    max_count_missing: 'native.warehouse.issue.max_count_missing',
    geometry_out_of_bounds: 'native.warehouse.issue.geometry_out_of_bounds',
    rotation_not_rendered: 'native.warehouse.issue.rotation_not_rendered',
    geometry_overlap: 'native.warehouse.issue.geometry_overlap'
  }

  function issueText(code: string): string {
    return t((issueKeys[code] ?? 'native.warehouse.issue.unknown') as MessageKey)
  }

  function itemName(item: Item): string {
    return item.nameResolved && item.name ? item.name : t('native.warehouse.unnamed')
  }

  function unknown(value: string | number | null | undefined): string {
    return value === null || value === undefined || value === '' ? t('native.warehouse.value.unknown') : String(value)
  }

  function footprint(item: Item, max = false): string {
    const w = max ? item.maxCount : item.templateWidth
    const h = max ? null : item.templateHeight
    if (max) return w === null ? t('native.warehouse.value.maxUnknown') : String(w)
    return w === null || h === null
      ? t('native.warehouse.value.unknown')
      : t('native.warehouse.footprintValue', { width: w, height: h })
  }

  function selectRole(role: string): void {
    selectedRole = role
    selectedKey = null
  }

  async function load(id: string): Promise<void> {
    const mine = ++seq
    loading = true
    failed = false
    view = null
    selectedKey = null
    try {
      const next = await phxNativeWarehouse.view(id)
      if (mine !== seq) return
      view = next
      if (!next.roles.some((r) => r.role === selectedRole)) {
        selectedRole = next.roles.find((r) => r.state === 'ready')?.role ?? next.roles[0]?.role ?? ''
      }
    } catch {
      if (mine !== seq) return
      view = null
      failed = true
    } finally {
      if (mine === seq) loading = false
    }
  }

  $effect(() => {
    const id = profileId
    selectedRole = 'pmc'
    if (id) void load(id)
    else {
      seq += 1
      view = null
      loading = false
      failed = false
    }
    return () => {
      seq += 1
    }
  })
</script>

<div class="native-warehouse">
  <header class="wh-head">
    <div>
      <div class="wh-title-row">
        <h1>{t('native.warehouse.title')}</h1>
        <span class="wh-badge">{t('native.warehouse.readonly')}</span>
      </div>
      <p>{t('native.warehouse.subtitle')}</p>
    </div>
  </header>

  {#if loading}
    <div class="wh-state" aria-live="polite">{t('native.warehouse.loading')}</div>
  {:else if failed}
    <div class="wh-state wh-error" role="alert">
      <b>{t('native.warehouse.loadErrorTitle')}</b>
      <span>{t('native.warehouse.loadErrorBody')}</span>
      <button type="button" class="wh-action" onclick={() => void load(profileId)}>{t('native.warehouse.retry')}</button>
    </div>
  {:else if !view || view.roles.length === 0}
    <div class="wh-state">
      <b>{t('native.warehouse.emptyTitle')}</b>
      <span>{t('native.warehouse.emptyBody')}</span>
    </div>
  {:else}
    <div class="wh-roles" role="tablist" aria-label={t('native.warehouse.roleNav')}>
      {#each view.roles as role (role.role)}
        <button
          type="button"
          role="tab"
          aria-selected={selectedRole === role.role}
          class:active={selectedRole === role.role}
          onclick={() => selectRole(role.role)}
        >{roleLabel(role.role)}</button>
      {/each}
    </div>

    {#if active}
      {#if active.state === 'no_stash'}
        <div class="wh-state">
          <b>{t('native.warehouse.noStashTitle')}</b>
          <span>{t('native.warehouse.noStashBody')}</span>
        </div>
      {:else if active.state !== 'ready' || !isPositiveInt(active.cols) || !isPositiveInt(active.rows)}
        <div class="wh-state wh-warning">
          <b>{t('native.warehouse.malformedTitle')}</b>
          <span>{t('native.warehouse.malformedBody')}</span>
          {#if active.issues.length > 0}
            <div class="wh-issue-row"><span>{t('native.warehouse.issueTitle')}</span>{#each active.issues as issue, i (i)}<em>{issueText(issue.code)}</em>{/each}</div>
          {/if}
        </div>
      {:else}
        <div class="wh-stats">
          <span>{t('native.warehouse.summary', { placed, total: active.items.length })}</span>
          <span>{t('native.warehouse.capacity', { cols: active.cols, rows: active.rows, cells: active.cols * active.rows })}</span>
        </div>
        <div class="wh-layout">
          <div class="wh-board">
            <div class="wh-grid-scroll">
              <div
                class="wh-grid"
                role="grid"
                aria-label={t('native.warehouse.gridAria')}
                style={`--wh-cols:${active.cols};--wh-rows:${active.rows}`}
              >
                {#each active.items as item, index (`${active.role}:${index}:${item.itemId}`)}
                  {#if placeable(active, item)}
                    <button
                      type="button"
                      role="gridcell"
                      class="wh-item"
                      class:active={selectedKey === index}
                      style={boxStyle(active, item)}
                      aria-label={t('native.warehouse.itemAria', { name: itemName(item), x: item.x ?? 0, y: item.y ?? 0 })}
                      onclick={() => (selectedKey = index)}
                    ><span>{itemName(item)}</span></button>
                  {/if}
                {/each}
              </div>
            </div>
          </div>
          <aside class="wh-side">
            {#if unplaced.length > 0}
              <section class="wh-panel">
                <h2>{t('native.warehouse.unplacedTitle', { count: unplaced.length })}</h2>
                <p class="wh-note">{t('native.warehouse.unplacedNote')}</p>
                <ul class="wh-unplaced">
                  {#each unplaced as entry (entry.index)}
                    <li>
                      <button
                        type="button"
                        class:picked={selectedKey === entry.index}
                        aria-label={t('native.warehouse.unplacedItemAria', { name: itemName(entry.item) })}
                        onclick={() => (selectedKey = entry.index)}
                      >
                        <span>{itemName(entry.item)}</span>
                        <small>{#each entry.item.issueCodes as code, i (i)}<em>{issueText(code)}</em>{/each}</small>
                      </button>
                    </li>
                  {/each}
                </ul>
              </section>
            {/if}
            <section class="wh-panel wh-detail" aria-live="polite">
              <h2>{t('native.warehouse.detailsTitle')}</h2>
              {#if selected}
                <dl>
                  <dt>{t('native.warehouse.field.name')}</dt><dd>{itemName(selected)}</dd>
                  <dt>{t('native.warehouse.field.template')}</dt><dd class="mono">{unknown(selected.templateId)}</dd>
                  <dt>{t('native.warehouse.field.instance')}</dt><dd class="mono">{unknown(selected.itemId)}</dd>
                  <dt>{t('native.warehouse.field.role')}</dt><dd>{roleLabel(active.role)}</dd>
                  <dt>{t('native.warehouse.field.slot')}</dt><dd>{unknown(selected.slotId)}</dd>
                  <dt>{t('native.warehouse.field.position')}</dt><dd>{selected.x === null || selected.y === null ? t('native.warehouse.value.unknown') : `(${selected.x}, ${selected.y})`}</dd>
                  <dt>{t('native.warehouse.field.footprint')}</dt><dd>{footprint(selected)}</dd>
                  <dt>{t('native.warehouse.field.rotation')}</dt><dd>{selected.rotation === null ? t('native.warehouse.value.unknown') : t('native.warehouse.rotationValue', { rotation: selected.rotation })}</dd>
                  <dt>{t('native.warehouse.field.count')}</dt><dd>{selected.stackCount === null ? t('native.warehouse.value.unknown') : t('native.warehouse.countValue', { count: selected.stackCount, max: footprint(selected, true) })}</dd>
                  {#if selected.countMissing}<dt>{t('native.warehouse.field.count')}</dt><dd class="wh-inferred">{t('native.warehouse.value.countMissing')}</dd>{/if}
                  <dt>{t('native.warehouse.field.maxCount')}</dt><dd>{footprint(selected, true)}</dd>
                  <dt>{t('native.warehouse.field.state')}</dt><dd>{selected.renderable ? t('native.warehouse.value.placeable') : t('native.warehouse.value.unplaced')}</dd>
                </dl>
                {#if selected.issueCodes.length > 0}
                  <div class="wh-issue-row"><span>{t('native.warehouse.issueTitle')}</span>{#each selected.issueCodes as code, i (i)}<em>{issueText(code)}</em>{/each}</div>
                {/if}
              {:else}
                <p class="wh-note">{t('native.warehouse.emptyDetails')}</p>
              {/if}
            </section>
          </aside>
        </div>
      {/if}
    {/if}
  {/if}
</div>

<style>
  .native-warehouse {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-height: 100%;
    padding: 28px 32px 128px;
    color: var(--phx-text);
  }
  .wh-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
  }
  .wh-title-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px;
  }
  h1 {
    margin: 0;
    font-size: clamp(28px, 3vw, 38px);
    font-weight: 700;
    letter-spacing: -0.02em;
  }
  .wh-head p {
    margin: 8px 0 0;
    max-width: 860px;
    font-size: 13px;
    line-height: 1.65;
    color: var(--phx-text-2);
  }
  .wh-badge {
    padding: 4px 11px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 650;
    color: var(--phx-green);
    background: var(--phx-green-dim);
  }
  .wh-state {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 9px;
    padding: 20px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
    font-size: 13px;
    line-height: 1.65;
    color: var(--phx-text-2);
  }
  .wh-state b { color: var(--phx-text); font-size: 15px; }
  .wh-error { color: var(--phx-danger); background: var(--phx-danger-bg); }
  .wh-error b { color: var(--phx-danger); }
  .wh-warning { background: var(--phx-warn-bg); box-shadow: inset 0 0 0 1px var(--phx-warn-bd); }
  .wh-warning b { color: var(--phx-warn); }
  .wh-action {
    padding: 8px 15px;
    border: 0;
    border-radius: var(--phx-r-btn);
    color: var(--phx-on-accent);
    background: var(--phx-accent);
    font: inherit;
    font-weight: 600;
    cursor: pointer;
  }
  .wh-roles {
    display: flex;
    align-self: flex-start;
    flex-wrap: wrap;
    gap: 4px;
    padding: 4px;
    border-radius: var(--phx-r-btn);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .wh-roles button {
    padding: 7px 15px;
    border: 0;
    border-radius: var(--phx-r-btn);
    color: var(--phx-text-2);
    background: transparent;
    font: inherit;
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
  }
  .wh-roles button.active {
    color: var(--phx-text);
    background: var(--phx-fill-quaternary);
    box-shadow: inset 0 0 0 1px var(--phx-sep-strong);
  }
  .wh-roles button:focus-visible,
  .wh-item:focus-visible,
  .wh-unplaced button:focus-visible,
  .wh-action:focus-visible {
    outline: 2px solid var(--phx-accent);
    outline-offset: 2px;
  }
  .wh-stats {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 20px;
    font-size: 12.5px;
    color: var(--phx-text-2);
  }
  .wh-stats span {
    padding: 6px 12px;
    border-radius: 999px;
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep);
  }
  .wh-layout {
    display: grid;
    grid-template-columns: minmax(280px, 390px) minmax(280px, 1fr);
    align-items: start;
    gap: 18px;
  }
  .wh-board {
    padding: 12px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .wh-grid-scroll {
    max-height: min(72vh, 760px);
    overflow: auto;
    border-radius: var(--phx-r-btn);
    scrollbar-color: var(--phx-fill-secondary) transparent;
  }
  .wh-grid {
    position: relative;
    width: 100%;
    aspect-ratio: var(--wh-cols) / var(--wh-rows);
    background-color: var(--phx-win-bg);
    background-image:
      linear-gradient(to right, var(--phx-sep-strong) 1px, transparent 1px),
      linear-gradient(to bottom, var(--phx-sep-strong) 1px, transparent 1px);
    background-size: calc(100% / var(--wh-cols)) calc(100% / var(--wh-rows));
  }
  .wh-item {
    position: absolute;
    display: flex;
    align-items: flex-start;
    justify-content: flex-start;
    box-sizing: border-box;
    margin: 0;
    padding: 5px 4px;
    overflow: hidden;
    border: 0;
    border-radius: 5px;
    color: var(--phx-text);
    background: var(--phx-fill-secondary);
    box-shadow: inset 0 0 0 1px var(--phx-sep-strong);
    font: inherit;
    font-size: 10px;
    line-height: 1.3;
    text-align: left;
    cursor: pointer;
  }
  .wh-item:hover { background: var(--phx-fill-quaternary); }
  .wh-item.active {
    background: var(--phx-accent-dim);
    box-shadow: inset 0 0 0 1.5px var(--phx-accent);
  }
  .wh-item span {
    display: -webkit-box;
    overflow: hidden;
    overflow-wrap: anywhere;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
  }
  .wh-side {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }
  .wh-panel {
    padding: 16px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  h2 {
    margin: 0 0 10px;
    font-size: 13.5px;
    font-weight: 650;
    color: var(--phx-text);
  }
  .wh-note {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.65;
    color: var(--phx-text-2);
  }
  .wh-unplaced {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 280px;
    margin: 10px 0 0;
    padding: 0;
    overflow: auto;
    list-style: none;
  }
  .wh-unplaced button {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 5px;
    width: 100%;
    padding: 9px 10px;
    border: 0;
    border-radius: var(--phx-r-btn);
    color: var(--phx-text);
    background: var(--phx-fill-tertiary);
    font: inherit;
    font-size: 12.5px;
    text-align: left;
    cursor: pointer;
  }
  .wh-unplaced button:hover,
  .wh-unplaced button.picked {
    background: var(--phx-warn-bg);
    box-shadow: inset 0 0 0 1px var(--phx-warn-bd);
  }
  .wh-unplaced small { display: flex; flex-wrap: wrap; gap: 4px; }
  .wh-unplaced em,
  .wh-issue-row em {
    padding: 2px 7px;
    border-radius: 999px;
    color: var(--phx-warn);
    background: var(--phx-warn-bg);
    font-size: 11px;
    font-style: normal;
    font-weight: 500;
  }
  dl {
    display: grid;
    grid-template-columns: minmax(96px, auto) minmax(0, 1fr);
    gap: 7px 16px;
    margin: 0;
    font-size: 12.5px;
    line-height: 1.55;
  }
  dt { color: var(--phx-text-2); }
  dd { margin: 0; min-width: 0; color: var(--phx-text); overflow-wrap: anywhere; }
  dd.mono { font-family: var(--phx-font-mono); font-size: 11.5px; }
  dd.wh-inferred { color: var(--phx-warn); }
  .wh-issue-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
    margin-top: 12px;
    font-size: 11.5px;
    color: var(--phx-text-2);
  }
  @media (max-width: 900px) {
    .wh-layout { grid-template-columns: 1fr; }
    .wh-grid-scroll { max-height: 62vh; }
  }
</style>
