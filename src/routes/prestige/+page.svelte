<script lang="ts">
  // 转生档案：只读展示存档中已有的官方六阶记录；重置、转移与发奖只在游戏内发生。
  import { onMount } from 'svelte'
  import { i18n, t } from '$lib/i18n/i18n.svelte'
  import { phxPrestige, type PhxPrestigeOverview } from '$lib/ipc'
  import { PRESTIGE_TIERS, formatClaimDate, tierFor, type PrestigeIcon, type PrestigeMode } from '$lib/prestige-data'

  let overview = $state<PhxPrestigeOverview | null>(null)
  let loading = $state(true)
  let loadError = $state(false)
  let selectedStage = $state(1)
  let mode = $state<PrestigeMode>('regular')
  let requestId = 0

  const claims = $derived(new Map((overview?.claims ?? []).map((claim) => [claim.stage, claim])))
  const current = $derived(tierFor(selectedStage))
  const currentClaim = $derived(claims.get(current.stage) ?? null)
  const done = $derived(currentClaim !== null)
  function claimDate(stage: number): string | null {
    return formatClaimDate(claims.get(stage)?.recordedAt ?? null, i18n.locale)
  }

  async function load(): Promise<void> {
    const id = ++requestId
    loading = true
    loadError = false
    try {
      const next = await phxPrestige.load()
      if (id !== requestId) return
      overview = next
      if (next.supported) {
        mode = next.selectedMode === 'pve' ? 'pve' : 'regular'
        const recorded = next.claims.map((claim) => claim.stage)
        selectedStage = recorded.length === 0 ? 1 : Math.min(6, Math.max(...recorded) + 1)
      }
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

  const ICON_PATHS: Record<PrestigeIcon, string> = {
    level: 'M3 2.5h10a1 1 0 011 1v9a1 1 0 01-1 1H3a1 1 0 01-1-1v-9a1 1 0 011-1zM4.8 5.5h6.4M4.8 8h4.9M4.8 10.5h3',
    quest: 'M3 4h10v9H3zM5.5 4V2.5M10.5 4V2.5M5 7.5l2 2 4-4M4 13l-1 1.5M12 13l1 1.5',
    skill: 'M8 1.5l1.6 3.6 3.9.5-2.9 2.7.8 3.9L8 10.3l-3.4 1.9.8-3.9L2.5 5.6l3.9-.5z',
    hideout: 'M2 7l6-4.5L14 7M3.8 6v7.2h8.4V6M6.8 13.2V9.7h2.4v3.5',
    wallet: 'M2 4.5h12a1 1 0 011 1v6.2a1 1 0 01-1 1H2a1 1 0 01-1-1V5.5a1 1 0 011-1zM11 7.5h4v2.2h-4a1.1 1.1 0 010-2.2zM3 4.5V3h8.5v1.5'
  }
</script>

<svelte:head><title>{t('pre.titleA')}{t('pre.titleB')} · Phoenix-DRX</title></svelte:head>

<div class="prestige-page">
  <div class="ambient" aria-hidden="true"></div>
  <header class="page-head">
    <div>
      <div class="kicker">
        <svg width="11" height="11" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M8 0l2.1 5.1L15 6l-4 3.3L12 15 8 12 4 15l1-5.7L1 6l4.9-.9z"/></svg>
        {t('pre.kicker')}
      </div>
      <h1 class="page-title">{t('pre.titleA')}<em>{t('pre.titleB')}</em></h1>
      <p class="page-sub">{t('pre.sub')}</p>
    </div>
    <div class="head-side">
      <span class="readonly">
        <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><rect x="3.5" y="7" width="9" height="6.5" rx="1.5"/><path d="M5.5 7V5a2.5 2.5 0 015 0v2"/></svg>
        {t('arc.readonly')}
      </span>
      {#if overview?.supported}
        <div class="mode-box">
          <span class="mode-note">{t('pre.modeNote')}</span>
          <div class="segmented" role="group" aria-label={t('pre.modeNote')}>
            {#each ['regular', 'pve'] as const as choice (choice)}
              <button type="button" class="seg-btn" class:on={mode === choice} aria-pressed={mode === choice} onclick={() => (mode = choice)}>
                {t(choice === 'regular' ? 'pre.modePvp' : 'pre.modePve')}
                <span class="seg-count">{overview.levels[choice] ?? '—'}</span>
              </button>
            {/each}
          </div>
        </div>
      {/if}
    </div>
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
    <section class="stage">
      <aside class="rail" aria-label={t('pre.railTitle')}>
        <div class="rail-head">
          <div><h2 class="rail-title">{t('pre.railTitle')}</h2><p class="rail-sub">{t('pre.railSub')}</p></div>
          <div class="rail-count"><b>{overview.claims.length} / 6</b><span>{t('pre.railCountLabel')}</span></div>
        </div>
        <div class="tiers">
          {#each PRESTIGE_TIERS as tier (tier.stage)}
            {@const archived = claims.has(tier.stage)}
            <button type="button" class="tier" class:on={selectedStage === tier.stage} class:archived aria-pressed={selectedStage === tier.stage} onclick={() => (selectedStage = tier.stage)}>
              <span class="crest"><img src="/prestige/badge{tier.stage}.webp" alt="" aria-hidden="true" draggable="false" /></span>
              <span>
                <span class="tier-name">{t('pre.tier', { n: tier.stage, roman: tier.roman })}</span>
                <span class="tier-state"><i class="dot" class:done={archived}></i>{archived ? (claimDate(tier.stage) ? t('pre.recorded', { date: claimDate(tier.stage) ?? '' }) : t('pre.dateUnknown')) : t('pre.notRecorded')}</span>
              </span>
              <svg class="tier-chev" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="M3.5 8h9M9 4.5L12.5 8 9 11.5"/></svg>
            </button>
          {/each}
        </div>
        <div class="rail-foot">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" aria-hidden="true"><path d="M8 1.5l5.5 2v4.2c0 3.1-2.1 5.6-5.5 6.8-3.4-1.2-5.5-3.7-5.5-6.8V3.5z"/><path d="M5.5 8l1.7 1.7 3.3-3.4"/></svg>
          <div><b>{t('pre.railFootTitle')}</b>{t('pre.railFootBody')}{#if overview.unknownRecords > 0}<p class="unknown-note">{t('pre.unknownRecords', { n: overview.unknownRecords })}</p>{/if}</div>
        </div>
      </aside>

      <section class="detail" aria-label={t('pre.heroTitle', { n: current.stage })}>
        <article class="hero" class:done data-numeral={current.roman}>
          <div class="seal" aria-hidden="true">
            <span class="seal-rings"></span><span class="seal-glow"></span>
            <img src="/prestige/badge{current.stage}.webp" alt="" draggable="false" />
          </div>
          <div class="hero-copy">
            <div class="hero-top">
              <span class="hero-index">{t('pre.tier', { n: current.stage, roman: current.roman })} · {done ? t('pre.heroDone') : t('pre.heroWait')}</span>
              <span class="state-pill" class:done><i class="dot" class:done={done}></i>{done ? t('pre.badgeDone') : t('pre.badgePending')}</span>
            </div>
            <h2>{t('pre.heroTitle', { n: current.stage })} <span>{t(mode === 'pve' ? 'pre.heroViewPve' : 'pre.heroViewPvp')}</span></h2>
            <p class="hero-lede">{t(current.lede)}</p>
            <div class="fate">
              <div class="fate-item lose">
                <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="M8 2v10M4.5 8.5L8 12l3.5-3.5"/></svg>
                <div><small>{t('pre.shedTitle')}</small><p>{t('pre.shedBody')}</p></div>
              </div>
              <div class="fate-item keep">
                <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="M8 13V3M4.5 6.5L8 3l3.5 3.5"/></svg>
                <div><small>{t('pre.carryTitle')}</small><p>{t('pre.carryBody')}</p></div>
              </div>
            </div>
          </div>
        </article>

        <div class="lower">
          <section class="paper">
            <div class="paper-head">
              <h3 class="paper-title"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" aria-hidden="true"><path d="M3 2.5h10a1 1 0 011 1v9a1 1 0 01-1 1H3a1 1 0 01-1-1v-9a1 1 0 011-1z"/><path d="M4.8 5.5h6.4M4.8 8h4.9M4.8 10.5h3"/></svg>{t('pre.reqTitle')}</h3>
              <span class="paper-meta">{done ? t('pre.reqReviewed') : t('pre.reqOfficial', { n: current.requirements.length })}</span>
            </div>
            <div class="req-list">
              {#each current.requirements as req, index (`${current.stage}-${req.icon}-${index}`)}
                {@const icon = ICON_PATHS[req.icon]}
                {@const tint = req.icon === 'wallet' ? 'green' : req.icon === 'skill' ? 'red' : req.icon === 'hideout' ? 'blue' : ''}
                <div class="req">
                  <span class="req-icon {tint}" aria-hidden="true"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><path d={icon}/></svg></span>
                  <span><span class="req-cat">{t(req.category)}</span><span class="req-val">{t(req.line, req.tokens)}</span></span>
                  <span class="req-tag">
                    {#if req.count !== null}
                      {t('pre.reqCount', { n: req.count })}
                    {:else if req.icon === 'level'}
                      {t('pre.unitLevel')}
                    {:else if req.icon === 'wallet'}
                      {t('pre.unitFunds')}
                    {:else}
                      {t(req.category)}
                    {/if}
                  </span>
                </div>
              {/each}
            </div>
            <p class="paper-foot">{t('pre.reqFootNote')}</p>
          </section>

          <section class="paper yield">
            <div class="paper-head">
              <h3 class="paper-title"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" aria-hidden="true"><path d="M8 1.8l4.8 1.7v4c0 2.8-1.8 4.9-4.8 6-3-1.1-4.8-3.2-4.8-6v-4z"/><path d="M8 5v4M6 7h4"/></svg>{t('pre.rewardTitle')}</h3>
              <span class="paper-meta">{t('pre.rewardMeta')}</span>
            </div>
            <div class="retention">
              <div class="keep"><b>{current.rewards.keep}%</b><span><small>{t('pre.retSkill')}</small>{t('pre.retKeep')}</span></div>
              <div class="keep"><b>{current.rewards.keep}%</b><span><small>{t('pre.retMastering')}</small>{t('pre.retKeep')}</span></div>
            </div>
            <div class="yield-row">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" aria-hidden="true"><rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M2 6h12M6 6v7M10 6v7"/></svg>
              <span>{t('pre.transfer', { grid: current.rewards.grid, rows: current.rewards.rows })}</span>
            </div>
            <div class="rewards">
              <span class="reward"><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><circle cx="8" cy="8" r="5.5"/><path d="M8 4.8v6.4M5.5 8h5"/></svg><b>{t('pre.rewardTarcoin', { n: current.rewards.tarcoin })}</b></span>
              <span class="reward"><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><path d="M8 1.5l1.6 3.6 3.9.5-2.9 2.7.8 3.9L8 10.3l-3.4 1.9.8-3.9L2.5 5.6l3.9-.5z"/></svg><b>{t('pre.rewardCharisma', { n: current.rewards.charisma })}</b></span>
              <span class="reward"><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><path d="M8 2l1.4 3.4L13 6.8l-3.6 1.4L8 12 6.6 8.2 3 6.8l3.6-1.4z"/></svg><b>{t('pre.rewardCosmetic', { n: current.rewards.cosmetics })}</b></span>
              <span class="reward"><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><path d="M2.5 5.5L8 2.5l5.5 3v5L8 13.5l-5.5-3zM2.5 5.5L8 8.5l5.5-3M8 8.5v5"/></svg><b>{t('pre.rewardItems', { n: current.rewards.items })}</b></span>
              {#if current.rewards.extraDaily > 0}
                <span class="reward"><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><rect x="2.5" y="3.5" width="11" height="10" rx="1.5"/><path d="M2.5 6.5h11M5.5 2v3M10.5 2v3M5.5 9.5h5"/></svg><b>{t('pre.rewardExtra', { n: current.rewards.extraDaily })}</b></span>
              {/if}
            </div>
            <p class="yield-note">{t('pre.yieldFootNote')}</p>
          </section>
        </div>
      </section>
    </section>
  {/if}
</div>

<style>
  .prestige-page {
    --line: color-mix(in srgb, var(--phx-text) 8%, transparent);
    --line-strong: color-mix(in srgb, var(--phx-text) 14%, transparent);
    --panel-4: color-mix(in srgb, var(--phx-text) 10%, var(--phx-surface-2));
    --gold: var(--phx-warn);
    --gold-dim: var(--phx-warn-bg);
    --gold-line: var(--phx-warn-bd);
    --scrim: color-mix(in srgb, var(--phx-win-bg) 72%, transparent);
    --ring: 0 0 0 2px var(--phx-win-bg), 0 0 0 4px var(--phx-accent);
    position: relative;
    isolation: isolate;
    flex: 1;
    min-height: 0;
    height: 100%;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    color: var(--phx-text);
    font: 14px/1.45 var(--phx-font-sans);
    -webkit-font-smoothing: antialiased;
  }
  .prestige-page button { font: inherit; color: inherit; border: 0; padding: 0; background: none; cursor: pointer; }
  .prestige-page button:focus-visible { outline: none; box-shadow: var(--ring); position: relative; z-index: 2; }
  .ambient { position: absolute; inset: 0; z-index: -1; pointer-events: none; background:
    radial-gradient(620px 320px at 81% 3%, color-mix(in srgb, var(--phx-warn) 10%, transparent), transparent 72%),
    radial-gradient(660px 360px at 2% 8%, var(--phx-orange-dim), transparent 72%),
    linear-gradient(180deg, var(--phx-surface) 0, var(--phx-win-bg) 52%); }
  .ambient::after { content: ''; position: absolute; inset: 0; opacity: .3; background-image: radial-gradient(color-mix(in srgb, var(--phx-text) 24%, transparent) .7px, transparent .7px); background-size: 16px 16px; -webkit-mask-image: linear-gradient(180deg, var(--phx-win-bg), transparent 50%); mask-image: linear-gradient(180deg, var(--phx-win-bg), transparent 50%); }
  .page-head { flex: none; display: flex; align-items: flex-end; justify-content: space-between; gap: 24px; padding: 15px 26px 13px; }
  .kicker { display: flex; align-items: center; gap: 7px; color: var(--phx-orange); font-size: 10px; font-weight: 700; letter-spacing: .2em; text-transform: uppercase; line-height: 1.2; }
  .kicker svg { filter: drop-shadow(0 0 6px var(--phx-orange-dim)); }
  .page-title { margin: 7px 0 0; font-size: 32px; line-height: 1.12; font-weight: 750; letter-spacing: -.5px; }
  .page-title em { font-style: normal; color: var(--gold); font-weight: 600; }
  .page-sub { margin: 7px 0 0; font-size: 12.5px; color: var(--phx-text-2); letter-spacing: .1px; }
  .head-side { display: flex; align-items: center; gap: 10px; padding-bottom: 3px; }
  .readonly { display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 10px; border-radius: 20px; background: var(--phx-fill-tertiary); border: 1px solid var(--line); color: var(--phx-text-2); font-size: 11px; font-weight: 600; white-space: nowrap; }
  .readonly svg { color: var(--gold); }
  .mode-box { display: flex; align-items: center; gap: 8px; }
  .mode-note { font-size: 10.5px; color: var(--phx-text-3); white-space: nowrap; }
  .segmented { display: flex; gap: 2px; padding: 3px; border-radius: 10px; background: var(--phx-fill-tertiary); border: 1px solid var(--line); }
  .seg-btn { height: 30px; display: flex; align-items: center; gap: 7px; padding: 0 10px; border-radius: 7px; color: var(--phx-text-2); font-size: 11.5px; font-weight: 600; white-space: nowrap; transition: background .16s, color .16s; }
  .seg-btn:hover { color: var(--phx-text); background: var(--phx-fill-tertiary); }
  .seg-btn.on { color: var(--phx-text); background: var(--panel-4); box-shadow: inset 0 0 0 1px var(--line-strong); }
  .seg-count { display: inline-grid; place-items: center; min-width: 18px; height: 18px; padding: 0 5px; border-radius: 9px; background: var(--phx-fill-tertiary); font: 600 10px var(--phx-font-mono); color: var(--phx-text-2); }
  .seg-btn.on .seg-count { background: var(--gold-dim); color: var(--gold); }

  .archive-state { flex: 1; min-height: 0; margin: 8px 26px 82px; padding: 34px; display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; border-radius: var(--phx-r-card); background: var(--phx-surface-2); border: 1px solid var(--line); }
  .archive-state h2 { margin: 0; font-size: 19px; font-weight: 650; }
  .archive-state p { margin: 8px 0 0; max-width: 540px; color: var(--phx-text-2); font-size: 12.5px; line-height: 1.7; }
  .loader { width: 24px; height: 24px; margin-bottom: 12px; border-radius: 50%; border: 2px solid var(--phx-fill-secondary); border-top-color: var(--gold); animation: spin .8s linear infinite; }
  .retry { margin-top: 15px; height: 32px; padding: 0 16px; border-radius: var(--phx-r-btn); background: var(--phx-accent); color: var(--phx-on-accent); font-size: 12px; font-weight: 650; }

  .stage { flex: 1; min-height: 0; display: grid; grid-template-columns: 266px minmax(0, 1fr); gap: 14px; padding: 0 26px 82px; }
  .rail { display: flex; flex-direction: column; min-height: 0; overflow-y: auto; padding: 14px 10px 10px; border-radius: var(--phx-r-card); background: linear-gradient(180deg, color-mix(in srgb, var(--phx-surface-2) 94%, var(--phx-warn) 6%), var(--phx-surface-2) 38%); border: 1px solid var(--line); box-shadow: 0 10px 26px color-mix(in srgb, var(--phx-win-bg) 24%, transparent); }
  .rail-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; padding: 2px 7px 10px; }
  .rail-title { margin: 0; font-size: 12.5px; font-weight: 650; letter-spacing: .5px; }
  .rail-sub { margin: 3px 0 0; color: var(--phx-text-3); font-size: 10.5px; }
  .rail-count { text-align: right; white-space: nowrap; }
  .rail-count b { display: block; font: 600 15px var(--phx-font-mono); color: var(--gold); letter-spacing: -.4px; }
  .rail-count span { font-size: 9.5px; color: var(--phx-text-3); letter-spacing: .08em; }
  .tiers { display: flex; flex-direction: column; gap: 3px; position: relative; }
  .tier { position: relative; display: grid; grid-template-columns: 46px minmax(0, 1fr) 18px; align-items: center; gap: 9px; width: 100%; min-height: 54px; padding: 5px 8px 5px 6px; border-radius: 10px; text-align: left; border: 1px solid transparent; transition: background .18s, border-color .18s, transform .18s; }
  .tier:hover { background: var(--phx-fill-tertiary); }
  .tier:active { transform: scale(.992); }
  .tier.on { background: linear-gradient(100deg, var(--gold-dim), color-mix(in srgb, var(--phx-surface-2) 30%, transparent)); border-color: var(--gold-line); }
  .tier.on::before { content: ''; position: absolute; left: -1px; top: 16px; bottom: 16px; width: 2px; border-radius: 2px; background: var(--gold); box-shadow: 0 0 10px var(--gold); }
  .crest { width: 44px; height: 44px; border-radius: 9px; display: grid; place-items: center; background: radial-gradient(circle at 50% 42%, var(--phx-fill-quaternary), var(--phx-fill-tertiary) 62%, transparent 100%); border: 1px solid var(--line); }
  .crest img { width: 36px; height: 36px; object-fit: contain; filter: saturate(.3) brightness(.72); transition: filter .25s, transform .25s; }
  .tier.on .crest { border-color: var(--gold-line); background: radial-gradient(circle at 50% 42%, var(--gold-dim), var(--phx-fill-tertiary) 66%, transparent); }
  .tier.on .crest img { filter: saturate(.92) brightness(1.06) drop-shadow(0 3px 5px var(--scrim)); transform: scale(1.04); }
  .tier.archived .crest img { filter: saturate(.9) brightness(1.03); }
  .tier-name { display: block; font-size: 12.5px; font-weight: 650; color: var(--phx-text-2); letter-spacing: .1px; }
  .tier.on .tier-name { color: var(--phx-text); }
  .tier-state { display: flex; align-items: center; gap: 5px; margin-top: 2px; font-size: 10px; color: var(--phx-text-3); }
  .dot { width: 4px; height: 4px; border-radius: 50%; background: var(--phx-text-3); flex: none; }
  .dot.done { background: var(--phx-green); box-shadow: 0 0 6px var(--phx-green-dim); }
  .tier-chev { color: var(--phx-text-3); transition: transform .18s, color .18s; }
  .tier.on .tier-chev { color: var(--gold); transform: translateX(1px); }
  .rail-foot { margin-top: auto; display: flex; align-items: flex-start; gap: 8px; padding: 11px 8px 2px; border-top: 1px solid var(--line); color: var(--phx-text-3); font-size: 10px; line-height: 1.6; }
  .rail-foot svg { margin-top: 1px; color: var(--gold); opacity: .9; }
  .rail-foot b { display: block; color: var(--phx-text-2); font-weight: 600; font-size: 10.5px; }
  .unknown-note { margin: 4px 0 0; color: var(--gold); opacity: .9; }

  .detail { min-width: 0; min-height: 0; display: flex; flex-direction: column; gap: 12px; animation: rise .24s ease backwards; }
  .hero { position: relative; flex: none; min-height: 238px; display: grid; grid-template-columns: 198px minmax(0, 1fr); gap: 16px; padding: 16px 22px 16px 16px; overflow: hidden; border-radius: var(--phx-r-card); border: 1px solid color-mix(in srgb, var(--phx-warn) 24%, var(--line)); background: radial-gradient(330px 230px at 11% 50%, color-mix(in srgb, var(--phx-warn) 13%, transparent), transparent 72%), linear-gradient(122deg, var(--phx-surface-2) 0%, color-mix(in srgb, var(--phx-surface-2) 88%, var(--phx-orange) 12%) 100%); }
  .hero::before { content: ''; position: absolute; inset: 0; pointer-events: none; background: repeating-linear-gradient(115deg, transparent 0 18px, var(--phx-fill-tertiary) 18px 19px); opacity: .24; -webkit-mask-image: linear-gradient(90deg, transparent, var(--phx-win-bg)); mask-image: linear-gradient(90deg, transparent, var(--phx-win-bg)); }
  .hero::after { content: attr(data-numeral); position: absolute; right: 10px; bottom: -44px; font: 800 188px/1 Georgia, 'Times New Roman', serif; letter-spacing: -13px; color: var(--phx-fill-tertiary); pointer-events: none; }
  .seal { position: relative; display: grid; place-items: center; min-height: 204px; }
  .seal-rings { position: absolute; width: 190px; height: 190px; border-radius: 50%; border: 1px solid var(--gold-line); opacity: .48; background: repeating-conic-gradient(from 0deg, var(--phx-fill-quaternary) 0 1deg, transparent 1deg 15deg); -webkit-mask-image: radial-gradient(transparent 0 67%, var(--phx-win-bg) 68%); mask-image: radial-gradient(transparent 0 67%, var(--phx-win-bg) 68%); }
  .seal-rings::after { content: ''; position: absolute; inset: 14px; border-radius: 50%; border: 1px solid var(--gold-line); }
  .seal-glow { position: absolute; width: 152px; height: 152px; border-radius: 50%; background: radial-gradient(circle, color-mix(in srgb, var(--phx-warn) 21%, transparent), transparent 68%); filter: blur(6px); }
  .seal img { position: relative; display: block; width: 172px; height: 172px; object-fit: contain; filter: drop-shadow(0 14px 15px var(--phx-win-bg)) drop-shadow(0 0 16px color-mix(in srgb, var(--phx-warn) 13%, transparent)); transition: opacity .16s; }
  .hero-copy { position: relative; z-index: 1; min-width: 0; display: flex; flex-direction: column; justify-content: center; padding: 1px 0; }
  .hero-top { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 5px; }
  .hero-index { display: flex; align-items: center; gap: 7px; color: var(--gold); font-size: 10px; font-weight: 700; letter-spacing: .16em; text-transform: uppercase; }
  .hero-index::before { content: ''; width: 16px; height: 1px; background: var(--gold); opacity: .75; }
  .state-pill { display: inline-flex; align-items: center; gap: 5px; height: 22px; padding: 0 9px; border-radius: 11px; background: var(--phx-fill-tertiary); border: 1px solid var(--line); color: var(--phx-text-2); font-size: 10px; font-weight: 600; letter-spacing: .03em; white-space: nowrap; }
  .state-pill.done { color: var(--phx-green); background: var(--phx-green-dim); border-color: color-mix(in srgb, var(--phx-green) 24%, transparent); }
  .hero h2 { margin: 0; font-size: 28px; line-height: 1.2; font-weight: 750; letter-spacing: -.3px; }
  .hero h2 span { color: var(--phx-text-2); font-weight: 450; }
  .hero-lede { margin: 6px 0 0; max-width: 555px; color: var(--phx-text-2); font-size: 12.5px; line-height: 1.68; text-wrap: pretty; }
  .fate { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1.08fr); gap: 8px; margin-top: 12px; max-width: 620px; }
  .fate-item { display: flex; gap: 8px; align-items: flex-start; padding: 8px 9px; border-radius: 9px; background: color-mix(in srgb, var(--phx-win-bg) 36%, transparent); border: 1px solid var(--line); }
  .fate-item > svg { margin-top: 1px; }
  .fate-item.lose > svg { color: var(--phx-danger); }
  .fate-item.keep > svg { color: var(--phx-green); }
  .fate-item small { display: block; font-size: 9.5px; font-weight: 700; letter-spacing: .1em; color: var(--phx-text-3); margin-bottom: 1px; }
  .fate-item.lose small { color: color-mix(in srgb, var(--phx-danger) 78%, var(--phx-text-2)); }
  .fate-item.keep small { color: color-mix(in srgb, var(--phx-green) 76%, var(--phx-text)); }
  .fate-item p { margin: 0; font-size: 10.5px; line-height: 1.55; color: var(--phx-text-2); }

  .lower { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1.06fr) minmax(0, .94fr); gap: 12px; }
  .paper { min-width: 0; min-height: 0; display: flex; flex-direction: column; padding: 15px 17px 13px; border-radius: var(--phx-r-card); background: var(--phx-surface-2); border: 1px solid var(--line); box-shadow: 0 8px 22px color-mix(in srgb, var(--phx-win-bg) 20%, transparent); }
  .paper-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; margin-bottom: 9px; }
  .paper-title { display: flex; align-items: center; gap: 7px; margin: 0; font-size: 12.5px; font-weight: 650; letter-spacing: .2px; }
  .paper-title svg { color: var(--gold); }
  .paper-meta { font-size: 10px; color: var(--phx-text-3); white-space: nowrap; }
  .req-list { display: flex; flex-direction: column; }
  .req { display: grid; grid-template-columns: 28px minmax(0, 1fr) auto; align-items: center; gap: 8px; min-height: 42px; padding: 5px 0; border-top: 1px solid var(--line); animation: rise .22s ease backwards; }
  .req-icon { width: 26px; height: 26px; border-radius: 7px; display: grid; place-items: center; background: var(--gold-dim); color: var(--gold); }
  .req-icon.blue { background: var(--phx-accent-dim); color: var(--phx-accent); }
  .req-icon.green { background: var(--phx-green-dim); color: var(--phx-green); }
  .req-icon.red { background: var(--phx-red-dim); color: var(--phx-red); }
  .req-cat { display: block; font-size: 9.5px; color: var(--phx-text-3); letter-spacing: .06em; }
  .req-val { display: block; font-size: 11.5px; color: var(--phx-text); font-weight: 550; line-height: 1.45; font-variant-numeric: tabular-nums; }
  .req-tag { font: 600 9.5px var(--phx-font-mono); color: var(--phx-text-3); border: 1px solid var(--line); border-radius: 5px; padding: 2px 5px; white-space: nowrap; }
  .paper-foot { margin-top: auto; padding-top: 8px; border-top: 1px solid var(--line); color: var(--phx-text-3); font-size: 10px; line-height: 1.55; }
  .yield { padding-left: 17px; }
  .retention { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; }
  .keep { display: flex; align-items: center; gap: 9px; padding: 8px 10px; border-radius: 9px; background: var(--phx-green-dim); border: 1px solid color-mix(in srgb, var(--phx-green) 20%, transparent); }
  .keep b { font: 650 21px/1 var(--phx-font-mono); color: var(--phx-green); letter-spacing: -1px; }
  .keep span { display: block; font-size: 10.5px; color: var(--phx-text-2); line-height: 1.45; }
  .keep small { display: block; color: var(--phx-text); font-size: 10.5px; font-weight: 600; }
  .yield-row { display: flex; align-items: center; gap: 7px; margin-top: 8px; font-size: 11px; color: var(--phx-text-2); }
  .yield-row > svg { color: var(--gold); }
  .rewards { display: flex; flex-wrap: wrap; gap: 5px; margin-top: 8px; padding-top: 9px; border-top: 1px solid var(--line); animation: rise .22s ease backwards; }
  .reward { display: inline-flex; align-items: center; gap: 4px; height: 23px; padding: 0 7px; border-radius: 6px; background: var(--phx-fill-tertiary); border: 1px solid var(--line); color: var(--phx-text-2); font-size: 10px; white-space: nowrap; }
  .reward svg { color: var(--gold); }
  .reward b { color: var(--gold); font-weight: 650; }
  .yield-note { margin-top: auto; padding-top: 7px; font-size: 10px; line-height: 1.55; color: var(--phx-text-3); }
  @keyframes rise { from { opacity: 0; transform: translateY(4px); } to { opacity: 1; transform: none; } }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .prestige-page *, .prestige-page *::before, .prestige-page *::after { animation: none !important; transition: none !important; } }
</style>
