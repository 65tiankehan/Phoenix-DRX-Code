<script lang="ts">
  // 跳蚤市场档案：只读展示存档里的信誉、累计成交与在售报价，不发出任何写回命令。
  import { onMount } from 'svelte'
  import { i18n, t } from '$lib/i18n/i18n.svelte'
  import { phxFlea, type PhxFleaOverview } from '$lib/ipc'

  let overview = $state<PhxFleaOverview | null>(null)
  let loading = $state(true)
  let loadError = $state(false)
  let requestId = 0

  const offers = $derived(overview?.offers ?? [])
  const offerCount = $derived(offers.length)
  const trend = $derived(overview?.isRatingGrowing === true ? 'up' : overview?.isRatingGrowing === false ? 'flat' : 'none')
  const ratingDisplay = $derived.by(() => {
    const value = overview?.rating
    if (typeof value !== 'number' || !Number.isFinite(value)) return null
    return new Intl.NumberFormat(i18n.locale, { minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(value)
  })

  function validNumber(value: number | null | undefined): value is number {
    return typeof value === 'number' && Number.isFinite(value)
  }

  function formatNumber(value: number): string {
    return new Intl.NumberFormat(i18n.locale, { maximumFractionDigits: 0 }).format(value)
  }

  function offerQuantity(quantity: number | null): string | null {
    if (!validNumber(quantity) || quantity <= 1) return null
    return `${formatNumber(quantity)} ${t('fl.unitItem')}`
  }

  async function load(): Promise<void> {
    const id = ++requestId
    loading = true
    loadError = false
    try {
      const next = await phxFlea.load(i18n.locale)
      if (id !== requestId) return
      overview = next
    } catch {
      if (id === requestId) {
        overview = null
        loadError = true
      }
    } finally {
      if (id === requestId) loading = false
    }
  }

  onMount(() => {
    void load()
    return () => { requestId++ }
  })
</script>

<svelte:head><title>{t('fl.titleA')}{t('fl.titleB')} · Phoenix-DRX</title></svelte:head>

<div class="flea-page">
  <div class="ambient" aria-hidden="true"></div>
  <header class="page-head">
    <div>
      <div class="kicker">
        <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="M2 3h12v5l-7 7-5-5z"/><circle cx="5.1" cy="5.6" r="1" fill="currentColor" stroke="none"/></svg>
        {t('fl.kicker')}
      </div>
      <h1 class="page-title">{t('fl.titleA')}<em>{t('fl.titleB')}</em></h1>
      <p class="page-sub">{t('fl.sub')}</p>
    </div>
    {#if overview?.supported}
      <div class="head-side">
        <span class="view-tag">{t('fl.viewTag')}</span>
        <span class="readonly">
          <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><rect x="3.5" y="7" width="9" height="6.5" rx="1.5"/><path d="M5.5 7V5a2.5 2.5 0 015 0v2"/></svg>
          {t('arc.readonly')}
        </span>
      </div>
    {/if}
  </header>

  {#if loading}
    <div class="archive-state" role="status" aria-live="polite">
      <span class="loader" aria-hidden="true"></span><p>{t('arc.loading')}</p>
    </div>
  {:else if loadError}
    <div class="archive-state" role="alert">
      <h2>{t('arc.errorTitle')}</h2><p>{t('arc.errorBody')}</p>
      <button type="button" class="retry" onclick={() => void load()}>{t('arc.retry')}</button>
    </div>
  {:else if !overview?.supported}
    <div class="archive-state">
      <h2>{t('arc.unsupportedTitle')}</h2>
      <p>{t('arc.unsupportedBody', { version: overview?.version || t('arc.versionEmpty') })}</p>
    </div>
  {:else}
    <section class="ledger">
      <aside class="rep" aria-label={t('fl.reputation')}>
        <div class="rep-head">
          <span class="rep-label">
            <span class="rep-icon" aria-hidden="true"><svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M8 1.7l5.4 3.1v6.4L8 14.3l-5.4-3.1V4.8z"/><path d="M5.4 9.4l2.1-2.5 1.8 1.5 1.7-2.2M9.4 6.2h1.9v1.9" stroke-linecap="round" stroke-linejoin="round"/></svg></span>
            {t('fl.reputation')}
          </span>
          <span class="rep-code" aria-hidden="true">RAGFAIR · REPUTATION</span>
        </div>

        <div class="gauge" class:missing={ratingDisplay === null} role="img" aria-label={ratingDisplay === null ? t('fl.ratingMissing') : t('fl.ratingAria', { value: ratingDisplay })}>
          <span class="orbit a"></span><span class="orbit b"></span><span class="orbit c"></span><span class="gauge-glow"></span>
          <div class="rating">
            <small>{t('fl.ratingLabel')}</small>
            <strong>{ratingDisplay ?? '—'}</strong>
            <span class="den">
              {#if ratingDisplay === null}
                {t('fl.ratingMissing')}
              {:else}
                <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><path d="M8 1.7l5.4 3.1v6.4L8 14.3l-5.4-3.1V4.8z"/><path d="M5.4 9.4l2.1-2.5 1.8 1.5 1.7-2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>
                {t('fl.byServer')}
              {/if}
            </span>
          </div>
        </div>

        <div class="trend-wrap">
          <span class="trend {trend}">
            {#if trend === 'up'}
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12l4-4 3 2 5-6M10 4h4v4"/></svg>
            {:else}
              <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true"><path d="M3 8h10M8 3v10" opacity=".45"/><path d="M3 11l3-3 3 2 4-4"/></svg>
            {/if}
            {t(trend === 'up' ? 'fl.trendUp' : trend === 'flat' ? 'fl.trendFlat' : 'fl.trendNone')}
          </span>
          <span class="trend-cap">{t(trend === 'up' ? 'fl.trendCapUp' : trend === 'flat' ? 'fl.trendCapFlat' : 'fl.trendCapNone')}</span>
        </div>

        <div class="rep-rule">
          <div class="rule up">
            <span class="rule-icon" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 12l8-8M6 4h6v6"/></svg></span>
            <div><b>{t('fl.ruleUpTitle')}</b><p>{t('fl.ruleUpBody')}</p></div>
          </div>
          <div class="rule down">
            <span class="rule-icon" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 4l8 8M10 12H4V6"/></svg></span>
            <div><b>{t('fl.ruleDownTitle')}</b><p>{t('fl.ruleDownBody')}</p></div>
          </div>
        </div>
      </aside>

      <div class="right">
        <div class="metrics">
          <section class="metric offers">
            <div class="metric-top">
              <span class="metric-label"><span class="metric-icon" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"><path d="M2 5.5l6-3 6 3v5l-6 3-6-3z"/><path d="M2 5.5l6 3 6-3M8 8.5v5"/></svg></span>{t('fl.metricOffers')}</span>
              <span class="metric-unit" aria-hidden="true">OFFERS</span>
            </div>
            <div class="metric-value"><strong>{formatNumber(offerCount)}</strong><small>{t('fl.unitItem')}</small></div>
            <div class="metric-foot">{t(offerCount > 0 ? 'fl.footOffersActive' : 'fl.footOffers')}</div>
          </section>
          <section class="metric sold">
            <div class="metric-top">
              <span class="metric-label"><span class="metric-icon" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 8.3l3.4 3.4 7.6-7.7"/></svg></span>{t('fl.metricSold')}</span>
              <span class="metric-unit" aria-hidden="true">SOLD</span>
            </div>
            <div class="metric-value">
              {#if validNumber(overview.sellSum)}
                <strong>{formatNumber(overview.sellSum)}</strong><small>₽</small>
              {:else}
                <strong class="empty">—</strong>
              {/if}
            </div>
            <div class="metric-foot">{t(validNumber(overview.sellSum) ? 'fl.footSold' : 'fl.footSoldMissing')}</div>
          </section>
          <section class="metric unsold">
            <div class="metric-top">
              <span class="metric-label"><span class="metric-icon" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3 5h9a1.5 1.5 0 011.5 1.5v2A1.5 1.5 0 0112 10H3a1.5 1.5 0 01-1.5-1.5v-2A1.5 1.5 0 013 5z"/><path d="M5 5V3.7M6.5 5V4"/><path d="M11.5 3.5l-6 8" stroke-width="1.25"/></svg></span>{t('fl.metricUnsold')}</span>
              <span class="metric-unit" aria-hidden="true">RETURNED</span>
            </div>
            <div class="metric-value">
              {#if validNumber(overview.notSellSum)}
                <strong>{formatNumber(overview.notSellSum)}</strong><small>₽</small>
              {:else}
                <strong class="empty">—</strong>
              {/if}
            </div>
            <div class="metric-foot">{t(validNumber(overview.notSellSum) ? 'fl.footUnsold' : 'fl.footUnsoldMissing')}</div>
          </section>
        </div>

        <section class="stall" aria-label={t('fl.stallTitle')}>
          <div class="stall-head">
            <div class="stall-title">
              <span class="mark" aria-hidden="true"><svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"><path d="M2 6l1.3-3h9.4L14 6v.8a2 2 0 01-4 0 2 2 0 01-4 0 2 2 0 01-4 0z"/><path d="M3.2 7v5.5h9.6V7M6.3 12.5V9.2h3.4v3.3"/></svg></span>
              <div><h2>{t('fl.stallTitle')}</h2><p>{t('fl.stallSub')}</p></div>
            </div>
            <span class="stall-status" class:has={offerCount > 0}><i></i>{offerCount > 0 ? t('fl.statusHas', { n: offerCount }) : t('fl.statusEmpty')}</span>
          </div>

          {#if offers.length === 0}
            <div class="empty">
              <div class="empty-art" aria-hidden="true">
                <svg viewBox="0 0 240 136" fill="none">
                  <ellipse cx="120" cy="114" rx="92" ry="10" fill="var(--phx-win-bg)" opacity=".67"/>
                  <g transform="translate(116 67) rotate(13) translate(-116 -67)" opacity=".32">
                    <path d="M75 44h73l31 23-31 23H75a9 9 0 01-9-9V53a9 9 0 019-9z" fill="var(--phx-surface)" stroke="var(--phx-accent)" stroke-width="1.3"/>
                    <circle cx="88" cy="67" r="5" stroke="var(--phx-accent)" stroke-width="1.3"/>
                  </g>
                  <g>
                    <path d="M65 34h92a10 10 0 0110 10v46a10 10 0 01-10 10H65a10 10 0 01-10-10V44a10 10 0 0110-10z" fill="var(--phx-surface-2)" stroke="var(--phx-accent)" stroke-width="1.6"/>
                    <path d="M75 34h8a12 12 0 0012 12 12 12 0 0012-12h8" stroke="var(--phx-accent-mid)" stroke-width="1.25" opacity=".65" transform="translate(8 0)"/>
                    <circle cx="84" cy="68" r="7.5" fill="var(--phx-win-bg)" stroke="var(--ice)" stroke-width="1.5"/>
                    <circle cx="84" cy="68" r="2.1" fill="var(--ice)"/>
                    <path d="M113 51v34M113 51h11.5a9.5 9.5 0 010 19H113M125 68v10" stroke="var(--ice)" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>
                    <path d="M113 85v.05" stroke="var(--ice)" stroke-width="3.2" stroke-linecap="round"/>
                  </g>
                  <g stroke="var(--ice)" stroke-linecap="round" opacity=".55">
                    <path d="M47 48v10M42 53h10" stroke-width="1.25"/><path d="M189 80v8M185 84h8" stroke-width="1.15" opacity=".7"/>
                    <circle cx="192" cy="40" r="1.5" fill="var(--ice)" stroke="none"/><circle cx="42" cy="91" r="1.3" fill="var(--ice)" stroke="none" opacity=".6"/>
                    <path d="M185 26l2.2 2.2M187.2 26l-2.2 2.2" stroke-width="1" opacity=".5"/>
                  </g>
                  <path d="M56 113h14M170 113h14" stroke="var(--phx-fill-secondary)" stroke-width="1" stroke-linecap="round"/>
                </svg>
              </div>
              <h3>{t('fl.emptyTitle')}</h3>
              <p>{t('fl.emptyBody1')}<br>{t('fl.emptyBody2')}</p>
              <button type="button" class="empty-hint" aria-label={t('fl.refresh')} onclick={() => void load()}>
                <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13.2 6.2A5.4 5.4 0 003 5M2.8 9.8A5.4 5.4 0 0013 11"/><path d="M13.5 2.8v3.6h-3.6M2.5 13.2V9.6h3.6"/></svg>
                {t('fl.emptyButton')}
              </button>
            </div>
          {:else}
            <div class="offers">
              {#each offers as offer, index (`${index}-${offer.id}`)}
                <div class="offer">
                  <span class="thumb" aria-hidden="true"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"><path d="M3 8.2L12 3.5l9 4.7v7.6L12 20.5l-9-4.7z"/><path d="M3 8.2l9 4.8 9-4.8M12 13v7.5"/></svg></span>
                  <div class="offer-copy">
                    <div class="offer-name">{offer.name ?? t('fl.offerUnknown')}</div>
                    <div class="offer-meta">
                      <span class="live"><i></i>{t('fl.offerLive')}</span>
                      {#if offerQuantity(offer.quantity) !== null}<span aria-hidden="true">·</span><span>{offerQuantity(offer.quantity)}</span>{/if}
                    </div>
                  </div>
                  <div class="offer-price">
                    {#if validNumber(offer.price)}
                      <b>₽ {formatNumber(offer.price)}</b><small>{t('fl.metricOffers')}</small>
                    {:else}
                      <b class="unknown-price">{t('fl.offerPriceUnknown')}</b>
                    {/if}
                  </div>
                </div>
              {/each}
            </div>
          {/if}

          <div class="stall-note">
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><rect x="3.5" y="7" width="9" height="6.5" rx="1.5"/><path d="M5.5 7V5a2.5 2.5 0 015 0v2"/></svg>
            <span>{t('fl.note')}</span>
          </div>
        </section>
      </div>
    </section>
  {/if}
</div>

<style>
  .flea-page {
    --ice: color-mix(in srgb, var(--phx-accent) 42%, var(--phx-text));
    --line: color-mix(in srgb, var(--phx-text) 8%, transparent);
    --line-strong: color-mix(in srgb, var(--phx-text) 14%, transparent);
    --ring: 0 0 0 2px var(--phx-win-bg), 0 0 0 4px var(--phx-accent);
    position: relative;
    isolation: isolate;
    flex: 1;
    min-height: 0;
    height: 100%;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    padding-top: 44px;
    color: var(--phx-text);
    font: 14px/1.45 var(--phx-font-sans);
    -webkit-font-smoothing: antialiased;
  }
  .flea-page button { font: inherit; color: inherit; border: 0; padding: 0; background: none; cursor: pointer; }
  .flea-page button:focus-visible { outline: none; box-shadow: var(--ring); }
  .ambient { position: absolute; inset: 0; z-index: -1; pointer-events: none; background:
    radial-gradient(680px 360px at 88% -4%, color-mix(in srgb, var(--phx-accent) 13%, transparent), transparent 72%),
    radial-gradient(620px 420px at -4% 36%, color-mix(in srgb, var(--phx-accent) 7%, transparent), transparent 74%),
    linear-gradient(180deg, var(--phx-surface) 0, var(--phx-win-bg) 54%); }
  .ambient::after { content: ''; position: absolute; inset: 0; opacity: .23; background-image: linear-gradient(90deg, color-mix(in srgb, var(--phx-text) 15%, transparent) .6px, transparent .6px), linear-gradient(0deg, color-mix(in srgb, var(--phx-text) 15%, transparent) .6px, transparent .6px); background-size: 24px 24px; -webkit-mask-image: radial-gradient(680px 480px at 84% 0%, var(--phx-win-bg), transparent 80%); mask-image: radial-gradient(680px 480px at 84% 0%, var(--phx-win-bg), transparent 80%); }
  .page-head { flex: none; display: flex; align-items: flex-end; justify-content: space-between; gap: 24px; padding: 15px 26px 13px; }
  .kicker { display: flex; align-items: center; gap: 7px; color: var(--ice); font-size: 10px; font-weight: 700; letter-spacing: .2em; text-transform: uppercase; line-height: 1.2; }
  .kicker svg { filter: drop-shadow(0 0 7px var(--phx-accent-dim)); }
  .page-title { margin: 7px 0 0; font-size: 32px; line-height: 1.12; font-weight: 750; letter-spacing: -.5px; }
  .page-title em { font-style: normal; font-weight: 600; color: var(--ice); }
  .page-sub { margin: 7px 0 0; color: var(--phx-text-2); font-size: 12.5px; letter-spacing: .1px; }
  .head-side { display: flex; align-items: center; gap: 9px; padding-bottom: 3px; }
  .view-tag { display: inline-flex; align-items: center; height: 28px; padding: 0 8px; color: var(--phx-text-2); font-size: 10.5px; white-space: nowrap; }
  .readonly { display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 10px; border-radius: 20px; background: var(--phx-fill-tertiary); border: 1px solid var(--line); color: var(--phx-text-2); font-size: 11px; font-weight: 600; white-space: nowrap; }
  .readonly svg { color: var(--ice); }

  .archive-state { flex: 1; min-height: 0; margin: 8px 26px 82px; padding: 34px; display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; border-radius: var(--phx-r-card); background: var(--phx-surface-2); border: 1px solid var(--line); }
  .archive-state h2 { margin: 0; font-size: 19px; font-weight: 650; }
  .archive-state p { margin: 8px 0 0; max-width: 540px; color: var(--phx-text-2); font-size: 12.5px; line-height: 1.7; }
  .loader { width: 24px; height: 24px; margin-bottom: 12px; border-radius: 50%; border: 2px solid var(--phx-fill-secondary); border-top-color: var(--ice); animation: spin .8s linear infinite; }
  .retry { margin-top: 15px; height: 32px; padding: 0 16px; border-radius: var(--phx-r-btn); background: var(--phx-accent); color: var(--phx-on-accent); font-size: 12px; font-weight: 650; }

  .ledger { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(300px, 356px) minmax(0, 1fr); gap: 12px; padding: 0 26px 82px; }
  .rep { position: relative; overflow: hidden; min-height: 0; display: flex; flex-direction: column; padding: 17px 18px 16px; border-radius: var(--phx-r-card); border: 1px solid color-mix(in srgb, var(--phx-accent) 25%, var(--line)); background: radial-gradient(280px 230px at 50% 35%, color-mix(in srgb, var(--phx-accent) 15%, transparent), transparent 72%), linear-gradient(158deg, color-mix(in srgb, var(--phx-surface-2) 93%, var(--phx-accent) 7%), var(--phx-surface-2) 58%); }
  .rep::before { content: ''; position: absolute; inset: 0; pointer-events: none; opacity: .3; background: repeating-linear-gradient(0deg, transparent 0 31px, var(--phx-fill-tertiary) 31px 32px); -webkit-mask-image: linear-gradient(180deg, transparent, var(--phx-win-bg) 35%, transparent); mask-image: linear-gradient(180deg, transparent, var(--phx-win-bg) 35%, transparent); }
  .rep::after { content: 'R'; position: absolute; right: -18px; bottom: 168px; font: 800 220px/1 Georgia, 'Times New Roman', serif; color: var(--phx-fill-tertiary); transform: rotate(7deg); pointer-events: none; }
  .rep-head { position: relative; z-index: 1; display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .rep-label { display: flex; align-items: center; gap: 8px; font-size: 12.5px; font-weight: 650; letter-spacing: .5px; white-space: nowrap; }
  .rep-icon { width: 27px; height: 27px; border-radius: 8px; display: grid; place-items: center; color: var(--ice); background: var(--phx-accent-dim); border: 1px solid color-mix(in srgb, var(--phx-accent) 23%, transparent); }
  .rep-code { font: 600 9.5px var(--phx-font-mono); letter-spacing: .12em; color: var(--phx-text-3); white-space: nowrap; }
  .gauge { position: relative; z-index: 1; width: 236px; height: 218px; margin: 7px auto 0; display: grid; place-items: center; flex: none; }
  .orbit { position: absolute; border-radius: 50%; pointer-events: none; }
  .orbit.a { inset: 6px; border: 1px solid color-mix(in srgb, var(--phx-accent) 30%, transparent); background: repeating-conic-gradient(from 8deg, var(--phx-accent-mid) 0 1deg, transparent 1deg 12deg); -webkit-mask-image: radial-gradient(transparent 0 68%, var(--phx-win-bg) 69% 71%, transparent 72%); mask-image: radial-gradient(transparent 0 68%, var(--phx-win-bg) 69% 71%, transparent 72%); opacity: .58; }
  .orbit.b { inset: 23px; border: 1px dashed color-mix(in srgb, var(--phx-accent) 25%, transparent); }
  .orbit.c { inset: 37px; border: 1px solid var(--line-strong); background: radial-gradient(circle at 40% 30%, var(--phx-fill-tertiary), transparent 65%); }
  .gauge-glow { position: absolute; width: 165px; height: 165px; border-radius: 50%; background: radial-gradient(circle, color-mix(in srgb, var(--phx-accent) 18%, transparent), transparent 69%); filter: blur(5px); }
  .gauge.missing .orbit.a, .gauge.missing .gauge-glow { opacity: .22; }
  .rating { position: relative; text-align: center; display: flex; flex-direction: column; align-items: center; }
  .rating small { font-size: 10px; color: var(--phx-text-3); letter-spacing: .16em; font-weight: 600; }
  .rating strong { font: 650 56px/.98 var(--phx-font-mono); letter-spacing: -3px; color: var(--phx-text); text-shadow: 0 0 26px color-mix(in srgb, var(--phx-accent) 22%, transparent); margin-top: 3px; }
  .gauge.missing .rating strong { color: var(--phx-text-3); letter-spacing: 0; }
  .rating .den { display: flex; align-items: center; justify-content: center; gap: 5px; margin-top: 7px; max-width: 150px; font-size: 10px; color: var(--phx-text-2); letter-spacing: .04em; line-height: 1.4; }
  .rating .den svg { color: var(--ice); }
  .trend-wrap { position: relative; z-index: 1; display: flex; flex-direction: column; align-items: center; gap: 5px; margin-top: 1px; }
  .trend { display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 12px; border-radius: 15px; font-size: 11.5px; font-weight: 650; letter-spacing: .1px; white-space: nowrap; }
  .trend.up { color: var(--phx-green); background: var(--phx-green-dim); border: 1px solid color-mix(in srgb, var(--phx-green) 23%, transparent); }
  .trend.flat { color: var(--phx-warn); background: var(--phx-warn-bg); border: 1px solid var(--phx-warn-bd); }
  .trend.none { color: var(--phx-text-2); background: var(--phx-fill-tertiary); border: 1px solid var(--line); }
  .trend-cap { font-size: 10px; color: var(--phx-text-2); opacity: .74; letter-spacing: .03em; text-align: center; }
  .rep-rule { position: relative; z-index: 1; margin-top: auto; padding-top: 11px; border-top: 1px solid var(--line); display: flex; flex-direction: column; gap: 8px; }
  .rule { display: grid; grid-template-columns: 28px minmax(0, 1fr); gap: 8px; align-items: start; }
  .rule-icon { width: 27px; height: 27px; border-radius: 8px; display: grid; place-items: center; margin-top: 1px; }
  .rule.up .rule-icon { background: var(--phx-green-dim); color: var(--phx-green); }
  .rule.down .rule-icon { background: var(--phx-warn-bg); color: var(--phx-warn); }
  .rule b { display: block; font-size: 11px; font-weight: 650; line-height: 1.5; color: var(--phx-text); }
  .rule p { margin: 1px 0 0; font-size: 10px; line-height: 1.58; color: var(--phx-text-2); text-wrap: pretty; }

  .right { min-width: 0; min-height: 0; display: flex; flex-direction: column; gap: 12px; }
  .metrics { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; flex: none; }
  .metric { --tone: var(--ice); --tint: var(--phx-accent-dim); position: relative; min-width: 0; overflow: hidden; padding: 13px 15px 12px; border-radius: var(--phx-r-card); background: var(--phx-surface-2); border: 1px solid var(--line); }
  .metric::after { content: ''; position: absolute; right: -22px; top: 19px; width: 76px; height: 76px; border-radius: 50%; background: var(--tint); filter: blur(29px); opacity: .65; pointer-events: none; }
  .metric-top { position: relative; z-index: 1; display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .metric-label { display: flex; align-items: center; gap: 7px; font-size: 11px; font-weight: 600; color: var(--phx-text-2); letter-spacing: .15px; white-space: nowrap; min-width: 0; }
  .metric-icon { width: 25px; height: 25px; flex: none; border-radius: 7px; display: grid; place-items: center; color: var(--tone); background: var(--tint); border: 1px solid color-mix(in srgb, var(--tone) 21%, transparent); }
  .metric-unit { font: 600 9.5px var(--phx-font-mono); letter-spacing: .1em; color: var(--phx-text-3); white-space: nowrap; }
  .metric-value { position: relative; z-index: 1; margin-top: 6px; display: flex; align-items: baseline; gap: 5px; min-height: 35px; }
  .metric-value strong { font: 650 30px/1.05 var(--phx-font-mono); letter-spacing: -1.3px; color: var(--phx-text); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .metric-value strong.empty { color: var(--phx-text-3); letter-spacing: 0; font-weight: 500; }
  .metric-value small { font-size: 11px; color: var(--phx-text-3); font-weight: 500; }
  .metric-foot { margin-top: 5px; font-size: 10px; line-height: 1.45; color: var(--phx-text-2); opacity: .76; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .metric.sold { --tone: var(--phx-green); --tint: var(--phx-green-dim); }
  .metric.unsold { --tone: var(--phx-warn); --tint: var(--phx-warn-bg); }

  .stall { position: relative; flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden; padding: 15px 17px 12px; border-radius: var(--phx-r-card); background: linear-gradient(165deg, var(--phx-surface-2), color-mix(in srgb, var(--phx-surface-2) 94%, var(--phx-accent) 6%)); border: 1px solid var(--line); }
  .stall::before { content: ''; position: absolute; width: 340px; height: 240px; right: -90px; top: -110px; border-radius: 50%; background: radial-gradient(closest-side, color-mix(in srgb, var(--phx-accent) 9%, transparent), transparent); pointer-events: none; }
  .stall-head { position: relative; z-index: 1; display: flex; align-items: center; justify-content: space-between; gap: 12px; flex: none; }
  .stall-title { display: flex; align-items: center; gap: 9px; min-width: 0; }
  .mark { width: 29px; height: 29px; flex: none; border-radius: 9px; display: grid; place-items: center; color: var(--ice); background: var(--phx-accent-dim); border: 1px solid color-mix(in srgb, var(--phx-accent) 23%, transparent); }
  .stall-title h2 { margin: 0; font-size: 12.5px; font-weight: 650; letter-spacing: .25px; }
  .stall-title p { margin: 2px 0 0; font-size: 10px; color: var(--phx-text-2); opacity: .76; }
  .stall-status { display: inline-flex; align-items: center; gap: 6px; height: 24px; padding: 0 9px; border-radius: 12px; font-size: 10px; font-weight: 600; color: var(--phx-text-2); background: var(--phx-fill-tertiary); border: 1px solid var(--line); white-space: nowrap; flex: none; }
  .stall-status i { width: 5px; height: 5px; border-radius: 50%; background: var(--phx-text-3); }
  .stall-status.has { color: var(--ice); background: var(--phx-accent-dim); border-color: color-mix(in srgb, var(--phx-accent) 24%, transparent); }
  .stall-status.has i { background: var(--phx-green); box-shadow: 0 0 7px var(--phx-green-dim); }
  .empty { position: relative; z-index: 1; flex: 1; min-height: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; padding-bottom: 4px; }
  .empty-art { position: relative; width: 250px; height: 142px; display: grid; place-items: center; margin-bottom: 3px; flex: none; }
  .empty-art::before { content: ''; position: absolute; width: 122px; height: 122px; border-radius: 50%; background: radial-gradient(circle, var(--phx-accent-dim), transparent 69%); filter: blur(4px); }
  .empty-art svg { position: relative; z-index: 1; width: 228px; height: 132px; overflow: visible; }
  .empty h3 { position: relative; margin: 0; font-size: 14px; font-weight: 650; letter-spacing: .2px; }
  .empty p { position: relative; margin: 6px 0 0; max-width: 438px; color: var(--phx-text-2); font-size: 11.5px; line-height: 1.75; text-wrap: pretty; }
  .empty-hint { position: relative; margin-top: 11px; display: inline-flex; align-items: center; gap: 6px; max-width: 100%; min-height: 26px; padding: 4px 9px; border-radius: 7px; color: var(--phx-text-2); background: var(--phx-fill-tertiary); border: 1px solid var(--line); font-size: 10px; line-height: 1.4; transition: background .16s, color .16s; }
  .empty-hint:hover { background: var(--phx-fill-quaternary); color: var(--phx-text); }
  .empty-hint svg { flex: none; color: var(--ice); }
  .stall-note { position: relative; z-index: 1; margin-top: auto; display: flex; align-items: flex-start; gap: 7px; padding-top: 10px; border-top: 1px solid var(--line); font-size: 10px; line-height: 1.6; color: var(--phx-text-2); flex: none; }
  .stall-note svg { margin-top: 1px; flex: none; color: var(--ice); opacity: .9; }

  .offers { position: relative; z-index: 1; flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; margin-top: 8px; padding-right: 2px; }
  .offer { display: grid; grid-template-columns: 42px minmax(0, 1fr) auto; align-items: center; gap: 10px; padding: 8px 4px; border-top: 1px solid var(--line); animation: rise .22s ease both; }
  .thumb { width: 40px; height: 40px; border-radius: 9px; display: grid; place-items: center; color: var(--ice); background: radial-gradient(circle at 30% 25%, var(--phx-fill-quaternary), var(--phx-fill-tertiary)); border: 1px solid var(--line-strong); }
  .offer-copy { min-width: 0; }
  .offer-name { font-size: 11.5px; font-weight: 600; line-height: 1.45; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .offer-meta { display: flex; align-items: center; gap: 6px; margin-top: 2px; font-size: 9.5px; color: var(--phx-text-3); white-space: nowrap; }
  .offer-meta .live { display: inline-flex; align-items: center; gap: 4px; color: var(--phx-green); }
  .offer-meta .live i { width: 4px; height: 4px; border-radius: 50%; background: var(--phx-green); }
  .offer-price { text-align: right; }
  .offer-price b { display: block; font: 650 12px var(--phx-font-mono); color: var(--phx-warn); letter-spacing: -.2px; white-space: nowrap; }
  .offer-price b.unknown-price { font: 550 10.5px var(--phx-font-sans); color: var(--phx-text-2); white-space: normal; max-width: 130px; }
  .offer-price small { display: block; font-size: 9.5px; color: var(--phx-text-3); margin-top: 2px; white-space: nowrap; }

  @keyframes rise { from { opacity: 0; transform: translateY(4px); } to { opacity: 1; transform: none; } }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .flea-page *, .flea-page *::before, .flea-page *::after { animation: none !important; transition: none !important; } }
  @media (max-width: 960px) {
    .ledger { grid-template-columns: 292px minmax(0, 1fr); }
    .rep { padding-left: 14px; padding-right: 14px; }
    .rep-code { display: none; }
    .metric { padding-left: 11px; padding-right: 11px; }
    .metric-unit { display: none; }
    .metric-value strong { font-size: 26px; letter-spacing: -1px; }
  }
</style>
