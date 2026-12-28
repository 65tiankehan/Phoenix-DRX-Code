<script lang="ts">
  // 扩展中心：只管理当前存档里的扩展权益与塔币；画面沿用原版外框与 dock，不写入仓库行数。
  // 数据面：phxExpansions.load/art 只读；setPieces/setOwned/setBalance 写前由 Rust 统一备份。
  import { onMount, tick } from 'svelte'
  import { SvelteMap } from 'svelte/reactivity'
  import { i18n, t, type MessageKey } from '$lib/i18n/i18n.svelte'
  import { toast } from '$lib/toast.svelte'
  import {
    phxExpansions,
    type PhxExpansionCategory,
    type PhxExpansionOffer,
    type PhxExpansionOverview,
    type PhxExpansionPiece
  } from '$lib/ipc'

  type FilterCategory = 'all' | PhxExpansionCategory
  type OwnershipFilter = 'all' | 'owned' | 'missing'
  type OfferState = 'owned' | 'partial' | 'missing'
  type ModalKind = 'balance' | 'revoke' | null
  interface CategoryOption {
    id: FilterCategory
    key: MessageKey
    icon: string
  }

  const GLYPH: Record<FilterCategory, string> = {
    all: 'M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z',
    outfit: 'M9 4l3 1.6L15 4l4.2 3.2-2.2 3-1.7-1.1V20H8.7v-10.9L7 10.2 4.8 7.2 9 4z',
    hideout: 'M3 11.5L12 4l9 7.5M5.5 10V20h13V10M9.5 20v-5h5v5',
    stash: 'M3.5 7.5h17v12h-17zM3.5 7.5l2-3.8h13l2 3.8M9.5 12h5',
    voice: 'M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4'
  }
  const CATS: readonly CategoryOption[] = [
    { id: 'all', key: 'exp.cat.all', icon: GLYPH.all },
    { id: 'outfit', key: 'exp.cat.outfit', icon: GLYPH.outfit },
    { id: 'hideout', key: 'exp.cat.hideout', icon: GLYPH.hideout },
    { id: 'stash', key: 'exp.cat.stash', icon: GLYPH.stash },
    { id: 'voice', key: 'exp.cat.voice', icon: GLYPH.voice }
  ]
  const CAT_KEY: Record<FilterCategory, MessageKey> = {
    all: 'exp.cat.all',
    outfit: 'exp.cat.outfit',
    hideout: 'exp.cat.hideout',
    stash: 'exp.cat.stash',
    voice: 'exp.cat.voice'
  }
  const KIND_KEY: Record<PhxExpansionCategory, MessageKey> = {
    outfit: 'exp.kind.outfit',
    hideout: 'exp.kind.hideout',
    stash: 'exp.cat.stash',
    voice: 'exp.kind.voice'
  }
  const OWNERSHIP: readonly { id: OwnershipFilter; key: MessageKey }[] = [
    { id: 'all', key: 'exp.filter.all' },
    { id: 'owned', key: 'exp.filter.owned' },
    { id: 'missing', key: 'exp.filter.missing' }
  ]
  const QUICK_ADD = [1000, 5000, 10000] as const
  // 游戏商城按页签排列；「全部」里先展示造型与语音，再展示服饰与只读仓库，避免同图扩容档占满首屏。
  const BROWSE_ORDER: Record<PhxExpansionCategory, number> = {
    hideout: 0,
    voice: 1,
    outfit: 2,
    stash: 3
  }

  let overview = $state<PhxExpansionOverview | null>(null)
  let loading = $state(true)
  let loadError = $state(false)
  let category = $state<FilterCategory>('all')
  let ownership = $state<OwnershipFilter>('all')
  let query = $state('')
  let selectedId = $state<string | null>(null)
  let draft = $state<string[]>([])
  let descExpanded = $state(false)
  let artUrls = $state<Record<string, string>>({})
  let modalKind = $state<ModalKind>(null)
  let saving = $state(false)
  let savingBalance = $state(false)
  let draftBalance = $state(0)
  let balanceText = $state('')
  let balanceInvalid = $state(false)
  let balanceInput = $state<HTMLInputElement | undefined>(undefined)

  const artCache = new SvelteMap<string, string>()
  let requestId = 0
  let lastTriggerId: string | null = null
  let modalReturnId = ''

  const offers = $derived(overview?.offers ?? [])
  const orderedOffers = $derived([...offers].sort((a, b) => BROWSE_ORDER[a.category] - BROWSE_ORDER[b.category]))
  const selected = $derived(offers.find((offer) => offer.id === selectedId) ?? null)
  // 真实商店的介绍可达数百字；默认只留三行，让权益操作留在首屏，完整原文可按需展开。
  const descLong = $derived((selected?.description.length ?? 0) > 88)
  const draftSet = $derived(new Set(draft))
  const changedCount = $derived.by(() => {
    if (!selected || !selected.editable) return 0
    return selected.pieces.filter((piece) => piece.owned !== draftSet.has(piece.id)).length
  })
  const allOn = $derived.by(() => {
    if (!selected) return false
    if (selected.pieces.length === 0) return selected.owned
    return selected.pieces.every((piece) => draftSet.has(piece.id))
  })
  const maxBalance = $derived(overview?.balanceMax ?? 2147483647)
  const stashRows = $derived(overview?.stashRows ?? selected?.rowsCount ?? 0)
  const stashMax = $derived(overview?.stashMaxRows ?? selected?.rowsCount ?? 0)
  const capPercent = $derived(stashMax > 0 ? Math.max(0, Math.min(100, (stashRows / stashMax) * 100)) : 0)
  const visibleOffers = $derived.by(() => {
    const keyword = query.trim().toLowerCase()
    return orderedOffers.filter((offer) => {
      if (category !== 'all' && offer.category !== category) return false
      const state = statusOf(offer)
      if (ownership === 'owned' && state.key !== 'owned') return false
      if (ownership === 'missing' && state.key === 'owned') return false
      if (!keyword) return true
      const haystack = [
        offer.name,
        offer.description,
        t(CAT_KEY[offer.category]),
        ...offer.pieces.map((piece) => piece.name)
      ]
        .join(' ')
        .toLowerCase()
      return haystack.includes(keyword)
    })
  })

  const fmt = (value: number): string => new Intl.NumberFormat('en-US').format(value)
  const catName = (value: FilterCategory): string => t(CAT_KEY[value])
  const toneOf = (value: PhxExpansionCategory): string =>
    value === 'hideout' ? 'tone-violet' : value === 'voice' || value === 'stash' ? 'tone-gold' : ''
  const artStyle = (offer: PhxExpansionOffer): string => {
    const url = artUrls[offer.id]
    return url ? `background-image:url("${url}")` : ''
  }

  /** 抽屉内的草稿只预览切换效果；未保存前绝不把草稿当成已写入存档。 */
  function statusOf(offer: PhxExpansionOffer): { key: OfferState; label: string } {
    if (offer.category === 'stash') {
      if (!offer.owned) return { key: 'missing', label: t('exp.missing') }
      const rows = offer.ownedUnits || offer.rowsCount || 0
      return { key: 'owned', label: t('exp.stash.expanded', { n: fmt(rows) }) }
    }
    const preview = selectedId === offer.id && offer.editable && offer.pieces.length > 0
    const total = preview ? offer.pieces.length : offer.totalUnits
    const got = preview ? offer.pieces.filter((piece) => draftSet.has(piece.id)).length : offer.ownedUnits
    if (offer.owned || (total > 0 && got >= total)) return { key: 'owned', label: t('exp.owned') }
    if (got <= 0) return { key: 'missing', label: t('exp.missing') }
    return { key: 'partial', label: t('exp.partial', { got, total }) }
  }

  async function loadArt(offer: PhxExpansionOffer): Promise<void> {
    const key = offer.art
    if (!key || artUrls[offer.id]) return
    const cached = artCache.get(key)
    if (cached) {
      artUrls = { ...artUrls, [offer.id]: cached }
      return
    }
    try {
      const url = await phxExpansions.art(key)
      if (!url) return
      artCache.set(key, url)
      artUrls = { ...artUrls, [offer.id]: url }
    } catch {
      // 缺少展示图时保留卡片底色、分类与权益信息，不阻断真正的读取和写入。
    }
  }

  async function fetchOverview(keepOpen: boolean): Promise<void> {
    const rid = ++requestId
    if (!keepOpen) {
      loading = true
      loadError = false
      overview = null
      selectedId = null
      draft = []
      descExpanded = false
      modalKind = null
      artUrls = {}
    }
    try {
      const next = await phxExpansions.load(i18n.locale)
      if (rid !== requestId) return
      overview = next
      loading = false
      loadError = false
      for (const offer of next.offers) void loadArt(offer)
      if (keepOpen) {
        const fresh = next.offers.find((offer) => offer.id === selectedId)
        draft = fresh ? fresh.pieces.filter((piece) => piece.owned).map((piece) => piece.id) : []
      }
    } catch {
      if (rid !== requestId) return
      loading = false
      loadError = true
      overview = null
      selectedId = null
      draft = []
      descExpanded = false
      modalKind = null
    }
  }

  async function focusId(id: string): Promise<void> {
    await tick()
    document.getElementById(id)?.focus()
  }

  async function focusFooterAction(): Promise<void> {
    await tick()
    document.querySelector<HTMLButtonElement>('.expansion-page .drawer-foot .btn:not(:disabled)')?.focus()
  }

  function openOffer(offer: PhxExpansionOffer): void {
    if (saving) return
    selectedId = offer.id
    lastTriggerId = offer.id
    draft = offer.pieces.filter((piece) => piece.owned).map((piece) => piece.id)
    descExpanded = false
  }

  function closeDrawer(): void {
    if (saving) return
    const returnId = lastTriggerId
    selectedId = null
    draft = []
    descExpanded = false
    if (returnId) void focusId(`exp-card-${returnId}`)
  }

  function toggleDescription(): void {
    descExpanded = !descExpanded
  }

  function togglePiece(piece: PhxExpansionPiece): void {
    if (!selected || saving || !piece.editable) return
    draft = draft.includes(piece.id) ? draft.filter((id) => id !== piece.id) : [...draft, piece.id]
  }

  function resetDraft(): void {
    if (!selected || saving) return
    draft = selected.pieces.filter((piece) => piece.owned).map((piece) => piece.id)
    void focusFooterAction()
  }

  function fillDraft(): void {
    if (!selected || saving || allOn) return
    if (selected.pieces.length === 0) {
      void commitOwnership(selected.id, true)
      return
    }
    draft = selected.pieces.map((piece) => piece.id)
    void focusFooterAction()
  }

  function requestRevoke(): void {
    if (!selected || saving || !selected.removable || !allOn) return
    modalReturnId = 'exp-revoke'
    modalKind = 'revoke'
    void focusId('exp-revoke-cancel')
  }

  function dismissModal(): void {
    if (saving || savingBalance) return
    modalKind = null
    if (modalReturnId) void focusId(modalReturnId)
  }

  function reportSaveFailure(error: unknown): void {
    // Rust 写盘失败会带回可行动的原因（例如存档正被游戏或服务端占用）；
    // 有原因就如实显示，只有完全没有原因时才退回笼统的失败文案。
    const reason =
      typeof error === 'string'
        ? error.trim()
        : error instanceof Error
          ? error.message.trim()
          : ''
    toast.error(reason || t('exp.toast.failed'))
  }

  async function commitPieces(offerId: string, ids: string[]): Promise<void> {
    if (saving) return
    saving = true
    try {
      await phxExpansions.setPieces(offerId, ids)
      await fetchOverview(true)
      toast.success(t('exp.toast.saved'))
      await focusFooterAction()
    } catch (error) {
      reportSaveFailure(error)
    } finally {
      saving = false
    }
  }

  async function commitOwnership(offerId: string, own: boolean): Promise<void> {
    if (saving) return
    saving = true
    try {
      await phxExpansions.setOwned(offerId, own)
      await fetchOverview(true)
      toast.success(t('exp.toast.saved'))
      await focusFooterAction()
    } catch (error) {
      reportSaveFailure(error)
    } finally {
      saving = false
    }
  }

  function saveDraft(): void {
    if (!selected || saving || changedCount === 0) return
    void commitPieces(selected.id, [...draft])
  }

  async function confirmRevoke(): Promise<void> {
    const offer = selected
    if (!offer || saving) return
    modalKind = null
    if (offer.pieces.length === 0) {
      await commitOwnership(offer.id, false)
      return
    }
    // 自然解锁项不可收回；只从草稿中移除当前商品能够收回的那些权益。
    const keep = offer.pieces.filter((piece) => !piece.editable && piece.owned).map((piece) => piece.id)
    await commitPieces(offer.id, keep)
  }

  function openBalance(): void {
    if (!overview || overview.balance === null) return
    modalReturnId = 'exp-wallet-edit'
    draftBalance = overview.balance
    balanceText = fmt(overview.balance)
    balanceInvalid = false
    modalKind = 'balance'
    void tick().then(() => {
      balanceInput?.focus()
      balanceInput?.select()
    })
  }

  function onBalanceInput(event: Event): void {
    const el = event.currentTarget as HTMLInputElement
    let digits = el.value.replace(/\D/g, '').replace(/^0+(?=\d)/, '')
    if (digits.length > 10) digits = digits.slice(0, 10)
    let value = digits ? Number(digits) : 0
    if (value > maxBalance) value = maxBalance
    draftBalance = value
    balanceInvalid = false
    balanceText = digits ? fmt(value) : ''
    el.value = balanceText
  }

  function addBalance(amount: number): void {
    if (savingBalance) return
    draftBalance = Math.min(maxBalance, draftBalance + amount)
    balanceText = fmt(draftBalance)
    balanceInvalid = false
  }

  async function saveBalance(): Promise<void> {
    if (!overview || overview.balance === null || savingBalance) return
    if (!Number.isInteger(draftBalance) || draftBalance < 0 || draftBalance > maxBalance) {
      balanceInvalid = true
      void focusId('exp-balance-input')
      return
    }
    if (draftBalance === overview.balance) {
      dismissModal()
      return
    }
    savingBalance = true
    try {
      await phxExpansions.setBalance(draftBalance)
      modalKind = null
      await fetchOverview(true)
      toast.success(t('exp.toast.saved'))
      await focusId('exp-wallet-edit')
    } catch (error) {
      reportSaveFailure(error)
      void focusId('exp-balance-input')
    } finally {
      savingBalance = false
    }
  }

  function onBalanceKey(event: KeyboardEvent): void {
    if (event.key !== 'Enter') return
    event.preventDefault()
    void saveBalance()
  }

  function onWindowKey(event: KeyboardEvent): void {
    if (event.key !== 'Escape') return
    if (modalKind !== null) {
      event.preventDefault()
      dismissModal()
    } else if (selected !== null) {
      event.preventDefault()
      closeDrawer()
    }
  }

  $effect(() => {
    const locale = i18n.locale
    void locale
    void fetchOverview(false)
  })

  onMount(() => () => {
    requestId += 1
  })
</script>

<svelte:window onkeydown={onWindowKey} />

{#snippet coin(size = 13)}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
    <circle cx="12" cy="12" r="9.3" stroke="currentColor" stroke-width="1.7" />
    <path
      d="M12 6.4l2.1 4.1 4.6.7-3.3 3.2.8 4.5-4.2-2.2-4.2 2.2.8-4.5-3.3-3.2 4.6-.7L12 6.4z"
      fill="currentColor"
      stroke="none"
    />
  </svg>
{/snippet}

{#snippet info(size = 14)}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <circle cx="12" cy="12" r="9" />
    <path d="M12 11v5M12 7.7h.01" />
  </svg>
{/snippet}

{#snippet warn(size = 16)}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path d="M12 4.2l8.6 15H3.4l8.6-15z" />
    <path d="M12 9.4v4.3M12 16.6h.01" />
  </svg>
{/snippet}

{#snippet shield(size = 14)}
  <svg class="shield" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path d="M12 3l7 3v5c0 4.4-2.9 8.1-7 10-4.1-1.9-7-5.6-7-10V6l7-3z" />
    <path d="M9 12l2.1 2.1L15.2 10" />
  </svg>
{/snippet}

<div class="expansion-page" class:has-drawer={selected !== null} class:has-modal={modalKind !== null} aria-busy={loading}>
  <header class="page-header">
    <div class="title-copy">
      <div class="eyebrow">
        <svg width="11" height="11" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M12 2.8l2.7 6 6.5.8-4.8 4.5 1.2 6.4-5.6-3.1-5.6 3.1 1.2-6.4L3 9.6l6.5-.8 2.5-6z" />
        </svg>
        {t('exp.brand')}
      </div>
      <h1>{t('exp.title')}</h1>
      <p class="subtitle">{t('exp.subtitle')}</p>
    </div>
    {#if overview?.supported && overview.balance !== null}
      <div class="wallet">
        <span class="wallet-coin">{@render coin(19)}</span>
        <div class="wallet-copy">
          <small>{t('exp.balance')}</small>
          <strong>{fmt(overview.balance)}</strong>
        </div>
        <button class="wallet-edit" id="exp-wallet-edit" type="button" aria-label={t('exp.editBalance')} onclick={openBalance}>
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M4 20h4l10.5-10.5a2.1 2.1 0 0 0-3-3L5 17v3zM14 8l2 2" />
          </svg>
        </button>
      </div>
    {/if}
  </header>

  {#if loading}
    <div class="state-wrap">
      <div class="state-card" role="status">
        <div class="empty-ico">{@render coin(23)}</div>
        <b>{t('exp.loading')}</b>
      </div>
    </div>
  {:else if loadError || !overview}
    <div class="state-wrap">
      <div class="state-card" role="alert">
        <div class="empty-ico">{@render warn(23)}</div>
        <b>{t('exp.error')}</b>
        <button class="btn primary" type="button" onclick={() => void fetchOverview(false)}>{t('exp.retry')}</button>
      </div>
    </div>
  {:else if !overview.supported}
    <div class="state-wrap">
      <div class="state-card state-wide">
        <div class="empty-ico">{@render warn(23)}</div>
        <h2>{t('exp.unsupported.title')}</h2>
        <p>{t('exp.unsupported.desc', { version: overview.version || '—' })}</p>
      </div>
    </div>
  {:else}
    <div class="content">
      <aside class="rail" aria-label={t('exp.browse')}>
        <div class="rail-label">{t('exp.browse')}</div>
        <div class="cats">
          {#each CATS as item (item.id)}
            <button class="cat" type="button" aria-pressed={category === item.id} onclick={() => (category = item.id)}>
              <span class="ico">
                <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d={item.icon} />
                </svg>
              </span>
              {catName(item.id)}
            </button>
          {/each}
        </div>
        <div class="rail-foot">
          {@render shield(17)}
          <div>
            <b>{t('exp.safety.title')}</b>
            <span>{t('exp.safety.desc')}</span>
          </div>
        </div>
      </aside>

      <section class="catalogue">
        <div class="toolbar">
          <div class="result-title">
            <h2>{catName(category)}</h2>
            <span>{t('exp.count', { n: visibleOffers.length })}</span>
          </div>
          <div class="tool-right">
            <label class="search">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" aria-hidden="true">
                <circle cx="10.8" cy="10.8" r="6.6" />
                <path d="M16 16l4.2 4.2" />
              </svg>
              <input type="text" placeholder={t('exp.search')} aria-label={t('exp.search')} autocomplete="off" spellcheck="false" bind:value={query} />
            </label>
            <div class="seg" role="group" aria-label={t('exp.browse')}>
              {#each OWNERSHIP as item (item.id)}
                <button type="button" aria-pressed={ownership === item.id} onclick={() => (ownership = item.id)}>{t(item.key)}</button>
              {/each}
            </div>
          </div>
        </div>

        <div class="grid">
          {#if visibleOffers.length === 0}
            <div class="empty">
              <div class="empty-ico">
                <svg width="23" height="23" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true">
                  <circle cx="10.8" cy="10.8" r="6.6" />
                  <path d="M16 16l4.2 4.2" />
                </svg>
              </div>
              <b>{t('exp.empty.title')}</b>
              <span>{t('exp.empty.desc')}</span>
            </div>
          {:else}
            {#each visibleOffers as offer (offer.id)}
              {@const state = statusOf(offer)}
              <button
                class="card"
                id={`exp-card-${offer.id}`}
                type="button"
                aria-label={`${offer.name} · ${t('exp.details')}`}
                onclick={() => openOffer(offer)}
              >
                <span class="thumb" style={artStyle(offer)}>
                  <span class="badge {state.key}">{state.label}</span>
                  <span class="card-cat">{catName(offer.category)}</span>
                </span>
                <span class="card-body">
                  <span class="card-name">{offer.name}</span>
                  <span class="card-sub">{offer.description}</span>
                  <span class="card-foot">
                    <span class="price">{@render coin(13)}<span>{fmt(offer.price)}</span></span>
                    <span class="card-more">
                      {t('exp.details')}
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                        <path d="M5 12h14M13 6l6 6-6 6" />
                      </svg>
                    </span>
                  </span>
                </span>
              </button>
            {/each}
          {/if}
        </div>
      </section>
    </div>
  {/if}

  <button
    class="scrim"
    type="button"
    disabled={selected === null}
    tabindex={selected === null ? -1 : 0}
    aria-label={t('announce.closeBtn')}
    onclick={closeDrawer}
  ></button>

  <aside class="drawer" aria-hidden={selected === null} aria-label={selected?.name ?? t('exp.title')}>
    {#if selected}
      {@const state = statusOf(selected)}
      <div class="drawer-hero" style={artStyle(selected)}>
        <button class="drawer-close" id="exp-drawer-close" type="button" disabled={saving} aria-label={t('announce.closeBtn')} onclick={closeDrawer}>
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
            <path d="M6 6l12 12M18 6L6 18" />
          </svg>
        </button>
        <span class="hero-tag">
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d={GLYPH[selected.category]} />
          </svg>
          {catName(selected.category)}
        </span>
      </div>

      <div class="drawer-body">
        <div class="drawer-title-row">
          <h2 class="drawer-title">{selected.name}</h2>
          <span class="own-pill {state.key}">{state.label}</span>
        </div>
        {#if selected.description}
          <div class="drawer-desc" class:expanded={descExpanded}>
            <p class="drawer-sub">{selected.description}</p>
          </div>
          {#if descLong}
            <button class="desc-toggle" type="button" aria-expanded={descExpanded} onclick={toggleDescription}>
              {t(descExpanded ? 'exp.drawer.less' : 'exp.drawer.more')}
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M6 9l6 6 6-6" />
              </svg>
            </button>
          {/if}
        {/if}
        <div class="rule"></div>

        {#if selected.category === 'stash'}
          <div class="section-head">
            <h3>{t('exp.stash.current')}</h3>
            <span>{t('exp.stash.readonly')}</span>
          </div>
          <div class="readout">
            <div class="readout-top">
              <div>
                <div class="readout-label">{t('exp.stash.current')}</div>
                <div class="readout-value">
                  <strong>{fmt(stashRows)}</strong>
                  <span>{t('exp.stash.rows', { n: '' }).trim()}</span>
                </div>
              </div>
              <span class="readout-cap">{t('exp.stash.cap', { n: fmt(stashMax) })}</span>
            </div>
            <div class="cap-track"><div class="cap-fill" style:width={`${capPercent}%`}></div></div>
          </div>
          <div class="uncertain">
            {@render warn(16)}
            <div>
              <b>{t('exp.stash.pendingTitle')}</b>
              <p>{t('exp.stash.pendingDesc')}</p>
            </div>
          </div>
          <div class="drawer-note">{@render info(14)}<span>{t('exp.stash.note')}</span></div>
        {:else}
          <div class="section-head">
            <h3>{t('exp.included')}</h3>
            <span>{t('exp.catalogValue', { n: selected.totalUnits || selected.pieces.length, price: fmt(selected.price) })}</span>
          </div>
          {#if selected.pieces.length > 0}
            <div class="pieces">
              {#each selected.pieces as piece (piece.id)}
                {@const on = draftSet.has(piece.id)}
                <div class="piece {toneOf(selected.category)}" class:on>
                  <span class="piece-ico">
                    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                      <path d={GLYPH[selected.category]} />
                    </svg>
                  </span>
                  <span class="piece-copy">
                    <b>{piece.name}</b>
                    <small>
                      {catName(selected.category)} · {on ? t('exp.owned') : t('exp.missing')}{#if !piece.editable} · {t('exp.action.natural')}{/if}
                    </small>
                  </span>
                  <button
                    class="switch"
                    type="button"
                    role="switch"
                    aria-checked={on}
                    aria-label={piece.name}
                    disabled={saving || !piece.editable}
                    onclick={() => togglePiece(piece)}
                  ></button>
                </div>
              {/each}
            </div>
          {/if}
          <div class="meta-grid">
            <div class="meta-box">
              <small>{t('exp.perk.kind')}</small>
              <b>{t(KIND_KEY[selected.category])}</b>
            </div>
            <div class="meta-box">
              <small>{t('exp.perk.valid')}</small>
              <b>{t('exp.validValue')}</b>
            </div>
          </div>
          <div class="drawer-note">{@render info(14)}<span>{t('exp.drawer.note')}</span></div>
        {/if}
      </div>

      <div class="drawer-foot">
        {#if selected.category === 'stash'}
          <span class="foot-info"><span class="dot"></span>{t('exp.stash.foot')}</span>
          <button class="btn soft" type="button" disabled>{t('exp.stash.pending')}</button>
        {:else}
          <span class="foot-info" class:changed={changedCount > 0}>
            <span class="dot"></span>
            {#if saving}
              {t('exp.state.saving')}
            {:else if changedCount > 0}
              {t('exp.state.changed')} · {changedCount}
            {:else}
              {t('exp.state.unchanged')}
            {/if}
          </span>
          <div class="foot-actions">
            {#if saving}
              <button class="btn primary" type="button" disabled>{t('exp.state.saving')}</button>
            {:else if changedCount > 0}
              <button class="btn soft" type="button" onclick={resetDraft}>{t('exp.action.undo')}</button>
              <button class="btn primary" id="exp-save-draft" type="button" onclick={saveDraft}>{t('exp.action.save')}</button>
            {:else if allOn && selected.removable}
              <button class="btn danger" id="exp-revoke" type="button" onclick={requestRevoke}>{t('exp.action.restore')}</button>
            {:else if !allOn}
              <button class="btn primary" type="button" disabled={!selected.editable} onclick={fillDraft}>
                {draftSet.size > 0 ? t('exp.action.finish') : t('exp.action.complete')}
              </button>
            {:else}
              <button class="btn soft" type="button" disabled>{t('exp.action.natural')}</button>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  </aside>

  {#if modalKind !== null}
    <div class="modal-layer" role="presentation">
      {#if modalKind === 'balance'}
        <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="exp-balance-title">
          <div class="dialog-head">
            <div>
              <h2 id="exp-balance-title">{t('exp.balance.title')}</h2>
              <p>{t('exp.balance.desc')}</p>
            </div>
            <button class="dialog-x" type="button" aria-label={t('announce.closeBtn')} disabled={savingBalance} onclick={dismissModal}>
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
                <path d="M6 6l12 12M18 6L6 18" />
              </svg>
            </button>
          </div>
          <div class="amount-panel">
            <span class="amount-coin">{@render coin(22)}</span>
            <div class="amount-field">
              <label for="exp-balance-input">{t('exp.balance.available')}</label>
              <input
                id="exp-balance-input"
                bind:this={balanceInput}
                value={balanceText}
                oninput={onBalanceInput}
                onkeydown={onBalanceKey}
                type="text"
                inputmode="numeric"
                autocomplete="off"
                aria-label={t('exp.balance.available')}
                aria-invalid={balanceInvalid}
                aria-describedby="exp-balance-range"
              />
            </div>
          </div>
          <div class="quick">
            <span class="quick-label">{t('exp.balance.quickAdd')}</span>
            {#each QUICK_ADD as add (add)}
              <button type="button" disabled={savingBalance} onclick={() => addBalance(add)}>+ {fmt(add)}</button>
            {/each}
          </div>
          <p class="dialog-range" id="exp-balance-range">{t('exp.balance.range', { max: fmt(maxBalance) })}</p>
          {#if balanceInvalid}
            <p class="balance-error" role="alert">{t('exp.balance.invalid', { max: fmt(maxBalance) })}</p>
          {/if}
          <div class="dialog-tip">{@render shield(14)}<span>{t('exp.balance.hint')}</span></div>
          <div class="dialog-actions">
            <button class="btn soft" type="button" disabled={savingBalance} onclick={dismissModal}>{t('exp.balance.cancel')}</button>
            <button class="btn primary" id="exp-balance-save" type="button" disabled={savingBalance} onclick={() => void saveBalance()}>
              {savingBalance ? t('exp.balance.saving') : t('exp.balance.save')}
            </button>
          </div>
        </div>
      {:else if modalKind === 'revoke'}
        <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="exp-revoke-title">
          <div class="dialog-head">
            <div>
              <h2 id="exp-revoke-title">{t('exp.confirm.title')}</h2>
            </div>
            <button class="dialog-x" type="button" aria-label={t('announce.closeBtn')} disabled={saving} onclick={dismissModal}>
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
                <path d="M6 6l12 12M18 6L6 18" />
              </svg>
            </button>
          </div>
          <p class="confirm-text">{t('exp.confirm.text')}</p>
          <div class="dialog-actions">
            <button class="btn soft" id="exp-revoke-cancel" type="button" disabled={saving} onclick={dismissModal}>{t('exp.confirm.cancel')}</button>
            <button class="btn danger" id="exp-revoke-confirm" type="button" disabled={saving} onclick={() => void confirmRevoke()}>{t('exp.confirm.confirm')}</button>
          </div>
        </div>
      {/if}
    </div>
  {/if}
</div>


<style>
  .expansion-page {
    --ep-surface-3: color-mix(in srgb, var(--phx-text) 5%, var(--phx-surface-2));
    --ep-surface-4: color-mix(in srgb, var(--phx-text) 8%, var(--phx-surface-2));
    --ep-border-3: color-mix(in srgb, var(--phx-text) 22%, transparent);
    --ep-accent-hi: color-mix(in srgb, var(--phx-accent) 55%, var(--phx-text));
    --ep-orange-border: color-mix(in srgb, var(--phx-orange) 38%, transparent);
    --ep-green-border: color-mix(in srgb, var(--phx-green) 38%, transparent);
    --ep-red-border: color-mix(in srgb, var(--phx-red) 42%, transparent);
    --ep-scrim: color-mix(in srgb, var(--phx-win-bg) 72%, transparent);
    --ep-veil: color-mix(in srgb, var(--phx-win-bg) 86%, transparent);
    position: relative;
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
    overflow: hidden;
    color: var(--phx-text);
    font-family: var(--phx-font-sans);
    font-size: 14px;
    line-height: 1.4;
    -webkit-font-smoothing: antialiased;
  }

  .expansion-page *,
  .expansion-page *::before,
  .expansion-page *::after {
    box-sizing: border-box;
  }

  /* 清零样式只作兜底，不压过自绘控件的 class；否则 .btn 的字号与内边距会被继承样式覆盖。 */
  .expansion-page :where(button, input) {
    font: inherit;
    color: inherit;
  }

  .expansion-page :where(button) {
    border: 0;
    padding: 0;
    background: none;
    cursor: pointer;
  }

  .expansion-page :where(button:disabled) {
    cursor: not-allowed;
  }

  .expansion-page button:focus-visible,
  .expansion-page input:focus-visible {
    outline: none;
    box-shadow: 0 0 0 3px var(--phx-accent-mid);
    position: relative;
    z-index: 1;
  }

  .expansion-page svg {
    display: block;
    flex: none;
  }

  .expansion-page ::selection {
    background: var(--phx-accent-dim);
    color: var(--ep-accent-hi);
  }

.page-header{flex:none;padding:55px 26px 16px;display:flex;align-items:flex-end;justify-content:space-between;gap:24px}

.eyebrow{display:flex;align-items:center;gap:7px;color:var(--phx-orange);font-size:10.5px;font-weight:700;letter-spacing:.19em;text-transform:uppercase;line-height:1.2}

.eyebrow svg{filter:drop-shadow(0 0 6px var(--phx-orange))}

h1{margin:5px 0 0;font-size:30px;line-height:1.18;letter-spacing:-.6px;font-weight:720}

.title-copy{min-width:0}

.subtitle{margin:6px 0 0;color:var(--phx-text-2);font-size:12.5px;line-height:1.55;letter-spacing:.1px}

.wallet{display:flex;align-items:center;gap:11px;padding:8px 9px 8px 12px;border-radius:14px;border:1px solid var(--phx-warn-bd);background:linear-gradient(140deg,var(--phx-warn-bg),var(--phx-surface-2) 58%);flex:none;margin-bottom:1px}

.wallet-coin{width:36px;height:36px;border-radius:10px;background:var(--phx-warn-bg);color:var(--phx-warn);display:grid;place-items:center;box-shadow:inset 0 0 0 1px var(--phx-warn-bd)}

.wallet-copy{display:flex;flex-direction:column;gap:1px;padding-right:6px}

.wallet-copy small{font-size:10px;color:var(--phx-text-3);letter-spacing:.08em;line-height:1.3}

.wallet-copy strong{font-size:19px;line-height:1.25;font-weight:700;font-variant-numeric:tabular-nums;color:var(--phx-text);letter-spacing:.2px}

.wallet-edit{width:29px;height:29px;border-radius:8px;background:var(--ep-surface-3);color:var(--phx-text-2);display:grid;place-items:center;transition:background .15s,color .15s;box-shadow:inset 0 0 0 1px var(--phx-sep)}

.wallet-edit:hover{background:var(--ep-surface-4);color:var(--phx-warn)}


/* ── 内容骨架：分类轨 + 商品目录 ─────────────── */
.content{flex:1;min-height:0;display:grid;grid-template-columns:200px minmax(0,1fr);gap:16px;padding:0 26px 82px;position:relative}

.rail{height:100%;min-height:0;display:flex;flex-direction:column;padding:10px;background:linear-gradient(180deg,var(--phx-surface-2),var(--phx-surface));border:1px solid var(--phx-sep);border-radius:var(--phx-r-card);box-shadow:var(--phx-shadow-win)}

.rail-label{padding:4px 10px 8px;font-size:10px;font-weight:700;color:var(--phx-text-3);letter-spacing:.15em}

.cats{display:flex;flex-direction:column;gap:4px}

.cat{display:flex;align-items:center;gap:10px;width:100%;height:43px;padding:0 10px;border-radius:var(--phx-r-btn);color:var(--phx-text-2);text-align:left;font-size:13px;font-weight:550;letter-spacing:.1px;transition:background .16s,color .16s;position:relative}

.cat .ico{width:20px;height:20px;display:grid;place-items:center;color:var(--phx-text-3);transition:color .16s}

.cat:hover{background:var(--ep-surface-3);color:var(--phx-text)}

.cat[aria-pressed="true"]{background:var(--phx-accent-dim);color:var(--ep-accent-hi);font-weight:650;box-shadow:inset 0 0 0 1px var(--phx-accent-mid)}

.cat[aria-pressed="true"] .ico{color:var(--ep-accent-hi)}

.cat[aria-pressed="true"]::before{content:"";position:absolute;left:-10px;top:12px;bottom:12px;width:3px;border-radius:0 3px 3px 0;background:var(--phx-accent);box-shadow:0 0 12px var(--phx-accent)}

.cat-sep{height:1px;margin:9px 4px;background:var(--phx-sep);flex:none}

.rail-foot{margin-top:auto;display:flex;align-items:flex-start;gap:9px;padding:11px 9px 7px;border-top:1px solid var(--phx-sep);color:var(--phx-text-3)}

.rail-foot .shield{color:var(--phx-green);margin-top:1px;filter:drop-shadow(0 0 6px var(--phx-green-dim))}

.rail-foot b{display:block;font-size:11.5px;font-weight:600;color:var(--phx-text-2);letter-spacing:.2px;line-height:1.4}

.rail-foot span{display:block;font-size:10.5px;line-height:1.55;color:var(--phx-text-3);margin-top:2px}


.catalogue{min-width:0;min-height:0;display:flex;flex-direction:column}

.toolbar{flex:none;display:flex;align-items:center;justify-content:space-between;gap:12px;height:36px;margin-bottom:12px}

.result-title{display:flex;align-items:baseline;gap:8px;min-width:0;white-space:nowrap}

.result-title h2{margin:0;font-size:15px;line-height:1;font-weight:650;letter-spacing:.1px}

.result-title span{font-size:11.5px;color:var(--phx-text-3);font-variant-numeric:tabular-nums}

.tool-right{display:flex;align-items:center;gap:8px;min-width:0}

.search{height:34px;width:170px;display:flex;align-items:center;gap:7px;padding:0 10px;background:var(--phx-surface-2);border:1px solid var(--phx-sep);border-radius:var(--phx-r-btn);color:var(--phx-text-3);transition:border-color .16s,background .16s}

.search:focus-within{border-color:var(--phx-accent-mid);background:var(--phx-surface);box-shadow:0 0 0 3px var(--phx-accent-dim)}

.search input{min-width:0;width:100%;border:0;outline:0;background:none;color:var(--phx-text);font-size:12px;line-height:1}

.search input::placeholder{color:var(--phx-text-3);opacity:1}

.seg{display:flex;align-items:center;height:34px;padding:3px;gap:2px;background:var(--phx-surface);border:1px solid var(--phx-sep);border-radius:var(--phx-r-btn)}

.seg button{height:26px;padding:0 10px;border-radius:6px;color:var(--phx-text-3);font-size:11px;font-weight:550;white-space:nowrap;transition:background .16s,color .16s}

.seg button:hover{color:var(--phx-text-2)}

.seg button[aria-pressed="true"]{background:var(--ep-surface-4);color:var(--phx-text);box-shadow:inset 0 0 0 1px var(--phx-sep-strong)}



/* ── 扩展卡片 ───────────────────────────────── */
.grid{flex:1;min-height:0;overflow-y:auto;display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:12px;align-content:start;padding:1px 3px 3px 1px}

.card{position:relative;display:flex;flex-direction:column;height:254px;padding:0;background:var(--phx-surface-2);border:1px solid var(--phx-sep);border-radius:var(--phx-r-card);overflow:hidden;text-align:left;box-shadow:var(--phx-shadow-win);transition:transform .2s ease,border-color .2s ease,box-shadow .2s ease}

.card:hover{transform:translateY(-2px);border-color:var(--ep-border-3);box-shadow:var(--phx-shadow-win)}

.card:focus-visible{box-shadow:0 0 0 3px var(--phx-accent-mid);z-index:2}

.thumb{position:relative;height:158px;flex:none;background-color:var(--ep-surface-3);background-size:cover;background-position:center;overflow:hidden}

.thumb::after{content:"";position:absolute;inset:0;background:linear-gradient(180deg,var(--ep-veil) 0%,transparent 26%,transparent 54%,var(--ep-scrim) 128%);opacity:.9}

.badge{position:absolute;top:10px;right:10px;z-index:2;display:inline-flex;align-items:center;gap:5px;height:24px;padding:0 9px;border-radius:99px;background:var(--phx-glass);border:1px solid var(--phx-sep-strong);-webkit-backdrop-filter:blur(10px);backdrop-filter:blur(10px);font-size:10.5px;font-weight:650;letter-spacing:.15px;white-space:nowrap;color:var(--phx-text-2)}

.badge::before{content:"";width:5px;height:5px;border-radius:50%;background:currentColor;opacity:.9}

.badge.owned{color:var(--phx-green);border-color:var(--ep-green-border);background:var(--phx-glass)}

.badge.owned::before{box-shadow:0 0 7px var(--phx-green)}

.badge.missing{color:var(--phx-text-2)}

.badge.partial{color:var(--phx-warn);border-color:var(--phx-warn-bd)}

.card-cat{position:absolute;left:11px;bottom:9px;z-index:2;display:inline-flex;align-items:center;gap:5px;font-size:10px;font-weight:650;letter-spacing:.12em;color:var(--phx-text);text-shadow:0 1px 8px var(--phx-win-bg)}

.card-cat::before{content:"";width:3px;height:9px;border-radius:2px;background:var(--phx-orange);box-shadow:0 0 8px var(--phx-orange)}

.card-body{display:flex;flex-direction:column;flex:1;min-height:0;padding:10px 12px 11px}

.card-name{font-size:13.5px;line-height:19px;font-weight:650;letter-spacing:.1px;color:var(--phx-text);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}

.card-sub{margin-top:3px;color:var(--phx-text-2);font-size:11px;line-height:16px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}

.card-foot{margin-top:auto;display:flex;align-items:center;justify-content:space-between;gap:8px}

.price{display:inline-flex;align-items:center;gap:5px;color:var(--phx-warn);font-size:12.5px;line-height:20px;font-weight:700;font-variant-numeric:tabular-nums}

.card-more{display:inline-flex;align-items:center;gap:3px;color:var(--phx-text-3);font-size:10.5px;font-weight:550;transition:color .16s}

.card:hover .card-more{color:var(--ep-accent-hi)}

.empty{grid-column:1/-1;min-height:340px;display:flex;flex-direction:column;align-items:center;justify-content:center;text-align:center;border:1px dashed var(--phx-sep-strong);border-radius:var(--phx-r-card);background:var(--phx-surface);color:var(--phx-text-3)}

.empty-ico{width:52px;height:52px;border-radius:16px;display:grid;place-items:center;background:var(--phx-surface-2);border:1px solid var(--phx-sep);color:var(--phx-text-3);margin-bottom:12px}

.empty b{font-size:13.5px;font-weight:600;color:var(--phx-text-2)}


/* ── 右侧详情抽屉 ───────────────────────────── */
.scrim{position:absolute;inset:0;z-index:var(--phx-z-overlay);background:var(--ep-scrim);-webkit-backdrop-filter:blur(2px);backdrop-filter:blur(2px);opacity:0;pointer-events:none;transition:opacity .24s ease}

.expansion-page.has-drawer .scrim{opacity:1;pointer-events:auto}

.drawer{position:absolute;top:0;right:0;bottom:0;width:410px;z-index:calc(var(--phx-z-overlay) + 10);display:flex;flex-direction:column;background:linear-gradient(180deg,var(--phx-surface-2),var(--phx-surface) 54%);border-left:1px solid var(--phx-sep-strong);border-radius:18px 0 0 18px;box-shadow:var(--phx-shadow-win),inset 1px 0 0 var(--phx-sep);overflow:hidden;transform:translateX(104%);transition:transform .3s cubic-bezier(.2,.8,.2,1)}

.expansion-page.has-drawer .drawer{transform:none}

.drawer-hero{position:relative;height:190px;flex:none;background-color:var(--ep-surface-3);background-size:cover;background-position:center;overflow:hidden}

.drawer-hero::after{content:"";position:absolute;inset:0;background:linear-gradient(180deg,var(--ep-veil) 0%,transparent 30%,var(--ep-scrim) 132%)}

.drawer-close{position:absolute;z-index:2;top:14px;right:14px;width:32px;height:32px;border-radius:50%;display:grid;place-items:center;color:var(--phx-text);background:var(--phx-glass);border:1px solid var(--phx-sep-strong);-webkit-backdrop-filter:blur(12px);backdrop-filter:blur(12px);transition:background .16s,transform .16s}

.drawer-close:hover{background:var(--ep-surface-4);transform:rotate(5deg)}

.hero-tag{position:absolute;z-index:2;left:22px;bottom:14px;display:inline-flex;align-items:center;gap:7px;height:25px;padding:0 10px;border-radius:99px;background:var(--phx-glass);border:1px solid var(--phx-sep-strong);-webkit-backdrop-filter:blur(10px);backdrop-filter:blur(10px);font-size:10.5px;font-weight:650;letter-spacing:.08em;color:var(--phx-text)}

.hero-tag::before{content:"";width:5px;height:5px;border-radius:2px;background:var(--phx-orange);box-shadow:0 0 8px var(--phx-orange)}

.drawer-body{flex:1;min-height:0;overflow-y:auto;padding:17px 22px 12px;display:flex;flex-direction:column}

.drawer-body>*{flex-shrink:0}

.drawer-title-row{display:flex;align-items:flex-start;justify-content:space-between;gap:12px}

.drawer-title{flex:1;min-width:0;margin:0;font-size:21px;line-height:1.32;font-weight:700;letter-spacing:-.1px}

.drawer-sub{margin:8px 0 0;color:var(--phx-text-2);font-size:12px;line-height:1.68;white-space:pre-line;overflow-wrap:anywhere}

.drawer-desc:not(.expanded) .drawer-sub{display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:3;line-clamp:3;overflow:hidden}

.desc-toggle{display:inline-flex;align-items:center;gap:4px;margin-top:6px;padding:2px 0;color:var(--ep-accent-hi);font-size:11px;line-height:1.5;font-weight:600;letter-spacing:.02em}

.desc-toggle:hover{color:var(--phx-text)}

.desc-toggle svg{transition:transform .16s ease}

.desc-toggle[aria-expanded="true"] svg{transform:rotate(180deg)}

.own-pill{display:inline-flex;align-items:center;gap:6px;height:24px;padding:0 9px;border-radius:99px;font-size:10.5px;font-weight:650;white-space:nowrap;flex:none;margin-top:2px;border:1px solid var(--phx-sep-strong);color:var(--phx-text-2);background:var(--phx-surface-2)}

.own-pill::before{content:"";width:5px;height:5px;border-radius:50%;background:currentColor}

.own-pill.owned{color:var(--phx-green);background:var(--phx-green-dim);border-color:var(--ep-green-border)}

.own-pill.missing{color:var(--phx-warn);background:var(--phx-warn-bg);border-color:var(--phx-warn-bd)}

.own-pill.partial{color:var(--ep-accent-hi);background:var(--phx-accent-dim);border-color:var(--phx-accent-mid)}

.rule{height:1px;background:var(--phx-sep);margin:15px 0 14px}

.section-head{display:flex;align-items:center;justify-content:space-between;margin-bottom:9px}

.section-head h3{margin:0;font-size:11px;font-weight:650;color:var(--phx-text-3);letter-spacing:.08em}

.section-head span{font-size:10.5px;color:var(--phx-text-3)}

.pieces{display:flex;flex-direction:column;gap:7px}

.piece{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:8px 10px;background:var(--phx-surface-2);border:1px solid var(--phx-sep);border-radius:10px;transition:border-color .16s,background .16s}

.piece.on{border-color:var(--phx-accent-mid);background:linear-gradient(100deg,var(--phx-surface-2) 45%,var(--phx-accent-dim))}

.piece-ico{width:31px;height:31px;border-radius:8px;flex:none;display:grid;place-items:center;background:var(--ep-surface-3);color:var(--phx-text-3);transition:color .16s,background .16s}

.piece.on .piece-ico{background:var(--phx-accent-dim);color:var(--ep-accent-hi)}

.piece.tone-violet.on{border-color:var(--ep-orange-border);background:linear-gradient(100deg,var(--phx-surface-2) 45%,var(--phx-orange-dim))}

.piece.tone-violet.on .piece-ico{background:var(--phx-orange-dim);color:var(--phx-yellow)}

.piece.tone-gold.on{border-color:var(--phx-warn-bd);background:linear-gradient(100deg,var(--phx-surface-2) 45%,var(--phx-warn-bg))}

.piece.tone-gold.on .piece-ico{background:var(--phx-warn-bg);color:var(--phx-warn)}

.piece-copy{flex:1;min-width:0}

.piece-copy b{display:block;font-size:12.5px;line-height:1.38;font-weight:600;color:var(--phx-text);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}

.piece.on .piece-copy b{color:var(--phx-text)}

.piece-copy small{display:block;margin-top:2px;font-size:10.5px;line-height:1.4;color:var(--phx-text-3);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}

.switch{position:relative;flex:none;width:38px;height:22px;border-radius:11px;background:var(--ep-surface-4);box-shadow:inset 0 0 0 1px var(--phx-sep-strong);transition:background .18s ease,box-shadow .18s ease}

.switch::after{content:"";position:absolute;left:3px;top:3px;width:16px;height:16px;border-radius:50%;background:var(--phx-text-2);box-shadow:0 1px 3px var(--ep-scrim);transition:transform .18s ease,background .18s ease}

.switch:hover::after{background:var(--phx-text)}

.switch[aria-checked="true"]{background:var(--phx-accent);box-shadow:inset 0 0 0 1px var(--phx-accent-mid)}

.switch[aria-checked="true"]::after{transform:translateX(16px);background:var(--phx-on-accent)}

.meta-grid{display:grid;grid-template-columns:1fr 1fr;gap:8px;margin-top:11px}

.meta-box{padding:9px 11px;border-radius:10px;background:var(--phx-surface);border:1px solid var(--phx-sep)}

.meta-box small{display:block;font-size:10px;line-height:1.4;color:var(--phx-text-3);letter-spacing:.04em}

.meta-box b{display:block;margin-top:2px;font-size:12px;line-height:1.5;font-weight:600;color:var(--phx-text-2)}

.drawer-note{display:flex;align-items:flex-start;gap:8px;margin-top:auto;padding:9px 11px;border-radius:10px;background:var(--phx-surface);border:1px solid var(--phx-sep);color:var(--phx-text-3);font-size:11px;line-height:1.6}

.drawer-note svg{color:var(--ep-accent-hi);margin-top:2px;opacity:.85}

.drawer-foot{flex:none;min-height:68px;display:flex;align-items:center;justify-content:space-between;gap:10px;padding:14px 22px 16px;background:var(--phx-surface);border-top:1px solid var(--phx-sep)}

.foot-info{display:inline-flex;align-items:center;gap:7px;font-size:11px;color:var(--phx-text-3);white-space:nowrap}

.foot-info .dot{width:6px;height:6px;border-radius:50%;background:var(--phx-text-3);transition:background .16s,box-shadow .16s}

.foot-info.changed{color:var(--phx-warn)}

.foot-info.changed .dot{background:var(--phx-warn);box-shadow:0 0 8px var(--phx-warn)}

.foot-actions{display:flex;align-items:center;gap:8px}

.btn{height:36px;padding:0 15px;border-radius:9px;display:inline-flex;align-items:center;justify-content:center;gap:6px;font-size:12.5px;font-weight:650;letter-spacing:.15px;white-space:nowrap;transition:background .16s,color .16s,box-shadow .16s,transform .16s}

.btn:active:not(:disabled){transform:translateY(1px)}

.btn.primary{background:var(--phx-accent);color:var(--phx-on-accent);box-shadow:0 6px 18px var(--phx-accent-dim)}

.btn.primary:hover{background:color-mix(in srgb, var(--phx-accent) 86%, var(--phx-text))}

.btn.soft{background:var(--ep-surface-3);color:var(--phx-text);box-shadow:inset 0 0 0 1px var(--phx-sep-strong)}

.btn.soft:hover{background:var(--ep-surface-4)}

.btn.danger{background:var(--phx-red-dim);color:var(--phx-red);box-shadow:inset 0 0 0 1px var(--ep-red-border)}

.btn.danger:hover{background:var(--ep-surface-4);color:var(--phx-text)}

.btn:disabled{background:var(--phx-surface-2);color:var(--phx-text-3);box-shadow:inset 0 0 0 1px var(--phx-sep);opacity:.9}

.readout{margin-top:14px;padding:13px 14px;border-radius:12px;background:var(--phx-surface-2);border:1px solid var(--phx-sep)}

.readout-top{display:flex;align-items:flex-end;justify-content:space-between;gap:12px}

.readout-label{font-size:10.5px;color:var(--phx-text-3);letter-spacing:.04em}

.readout-value{margin-top:3px;display:flex;align-items:baseline;gap:5px;color:var(--phx-text)}

.readout-value strong{font-size:27px;line-height:1.15;font-weight:720;letter-spacing:-.4px;font-variant-numeric:tabular-nums}

.readout-value span{font-size:11.5px;color:var(--phx-text-2)}

.readout-cap{font-size:10.5px;color:var(--phx-text-3);padding-bottom:3px}

.cap-track{height:7px;border-radius:99px;margin-top:12px;background:var(--ep-surface-4);overflow:hidden}

.cap-fill{height:100%;width:100%;border-radius:inherit;background:linear-gradient(90deg,var(--phx-accent),var(--phx-green));box-shadow:0 0 12px var(--phx-accent-dim)}

.uncertain{display:flex;align-items:flex-start;gap:9px;margin-top:12px;padding:11px 12px;border-radius:10px;background:var(--phx-warn-bg);border:1px solid var(--phx-warn-bd);color:var(--phx-text-2);font-size:11.5px;line-height:1.62}

.uncertain svg{color:var(--phx-warn);margin-top:2px}

.uncertain b{display:block;color:var(--phx-warn);font-weight:650;margin-bottom:1px}


.modal-layer{position:absolute;inset:0;z-index:220;display:grid;place-items:center;background:var(--ep-scrim);-webkit-backdrop-filter:blur(5px);backdrop-filter:blur(5px);opacity:0;pointer-events:none;transition:opacity .2s ease}

.expansion-page.has-modal .modal-layer{opacity:1;pointer-events:auto}

.dialog{width:400px;padding:22px 22px 19px;border-radius:18px;background:linear-gradient(160deg,var(--ep-surface-3),var(--phx-surface-2) 62%);border:1px solid var(--phx-sep-strong);box-shadow:var(--phx-shadow-win),inset 0 1px 0 var(--phx-sep);transform:translateY(8px) scale(.98);transition:transform .22s ease}

.expansion-page.has-modal .dialog{transform:none}

.dialog-head{display:flex;align-items:flex-start;justify-content:space-between;gap:16px}

.dialog-head h2{margin:0;font-size:18px;line-height:1.35;font-weight:700;letter-spacing:-.1px}

.dialog-head p{margin:5px 0 0;font-size:11.5px;line-height:1.6;color:var(--phx-text-2)}

.dialog-x{width:30px;height:30px;border-radius:8px;display:grid;place-items:center;color:var(--phx-text-3);background:var(--ep-surface-3);box-shadow:inset 0 0 0 1px var(--phx-sep);flex:none;transition:color .16s,background .16s}

.dialog-x:hover{color:var(--phx-text);background:var(--ep-surface-4)}

.amount-panel{margin-top:17px;display:flex;align-items:center;gap:12px;padding:11px 14px;border-radius:12px;background:var(--phx-surface);border:1px solid var(--phx-sep-strong);transition:border-color .16s,box-shadow .16s}

.amount-panel:focus-within{border-color:var(--phx-warn-bd);box-shadow:0 0 0 3px var(--phx-warn-bg)}

.amount-coin{width:42px;height:42px;border-radius:11px;display:grid;place-items:center;flex:none;color:var(--phx-warn);background:var(--phx-warn-bg);box-shadow:inset 0 0 0 1px var(--phx-warn-bd)}

.amount-field{flex:1;min-width:0}

.amount-field label{display:block;font-size:10.5px;color:var(--phx-text-3);letter-spacing:.05em;margin-bottom:1px}

.amount-field input{display:block;width:100%;padding:0;border:0;outline:0;background:none;color:var(--phx-text);font-size:27px;line-height:1.25;font-weight:720;letter-spacing:.1px;font-variant-numeric:tabular-nums}

.amount-field input:focus-visible{box-shadow:none}

.quick{display:flex;align-items:center;gap:6px;margin-top:10px}

.quick-label{font-size:10.5px;color:var(--phx-text-3);margin-right:2px}

.quick button{height:27px;padding:0 10px;border-radius:7px;background:var(--phx-surface);border:1px solid var(--phx-sep);color:var(--phx-text-2);font-size:10.5px;font-weight:600;font-variant-numeric:tabular-nums;transition:background .15s,border-color .15s,color .15s}

.quick button:hover{background:var(--phx-warn-bg);border-color:var(--phx-warn-bd);color:var(--phx-warn)}

.dialog-range{margin:11px 0 0;font-size:10.5px;line-height:1.55;color:var(--phx-text-3)}

.dialog-tip{display:flex;align-items:center;gap:8px;margin-top:14px;padding:9px 11px;border-radius:9px;background:var(--phx-green-dim);border:1px solid var(--ep-green-border);color:var(--phx-text-2);font-size:11px;line-height:1.5}

.dialog-tip svg{color:var(--phx-green)}

.dialog-actions{display:flex;justify-content:flex-end;gap:8px;margin-top:17px}

  /* ── 生产页面补齐：状态、确认、输入错误与禁用反馈 ── */
  .page-header {
    padding: 20px 26px 16px;
  }

  .state-wrap {
    display: grid;
    flex: 1;
    min-height: 0;
    place-items: center;
    padding: 0 26px 82px;
  }

  .state-card {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    width: min(360px, 100%);
    min-height: 220px;
    padding: 28px;
    text-align: center;
    border: 1px solid var(--phx-sep);
    border-radius: var(--phx-r-card);
    background: linear-gradient(180deg, var(--phx-surface-2), var(--phx-surface));
    box-shadow: var(--phx-shadow-win);
  }

  .state-wide {
    width: min(480px, 100%);
  }

  .state-card .empty-ico {
    margin-bottom: 0;
  }

  .state-card b,
  .state-card h2 {
    margin: 0;
    color: var(--phx-text);
    font-size: 15px;
    font-weight: 650;
    line-height: 1.5;
  }

  .state-card p {
    margin: 0;
    color: var(--phx-text-2);
    font-size: 12px;
    line-height: 1.75;
  }

  .empty span {
    margin-top: 4px;
    font-size: 11.5px;
    line-height: 1.55;
  }

  .btn:disabled,
  .btn:disabled:hover {
    background: var(--phx-surface-2);
    color: var(--phx-text-3);
    box-shadow: inset 0 0 0 1px var(--phx-sep);
    opacity: 0.9;
  }

  .switch:disabled {
    opacity: 0.62;
  }

  .switch:disabled:hover::after {
    background: var(--phx-text-2);
  }

  .switch[aria-checked="true"]:disabled:hover::after {
    background: var(--phx-on-accent);
  }

  .uncertain p {
    margin: 0;
  }

  .confirm-text {
    margin: 12px 0 0;
    color: var(--phx-text-2);
    font-size: 12.5px;
    line-height: 1.8;
  }

  .balance-error {
    margin: 7px 0 0;
    color: var(--phx-red);
    font-size: 11px;
    line-height: 1.5;
  }

  .amount-field input::selection {
    background: var(--phx-warn-bg);
    color: var(--phx-warn);
  }

  .grid,
  .drawer-body {
    scrollbar-width: thin;
    scrollbar-color: var(--phx-fill-quaternary) transparent;
  }

  .drawer[aria-hidden="true"] {
    pointer-events: none;
  }

  @media (max-width: 980px) {
    .content {
      grid-template-columns: 176px minmax(0, 1fr);
    }

    .search {
      width: 138px;
    }

    .grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .expansion-page *,
    .expansion-page *::before,
    .expansion-page *::after {
      transition-duration: 0.01ms !important;
      animation-duration: 0.01ms !important;
    }
  }
</style>
