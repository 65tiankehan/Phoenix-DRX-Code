<script lang="ts">
  // 跨版本迁移（0.4.x 迁移器 MVP）：当前档案 → 新版本库。
  // 流程：选旧/新库目录 → 预览（只算不写）→ 确认 → 应用（先备份再写）→ 撤回 / 导出报告。
  // 视觉沿用 02b 首页语汇：页头 + 便当卡 + surface-2，全部走 --phx-* token。
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { t } from '$lib/i18n/i18n.svelte'
  import type { MessageKey } from '$lib/i18n/i18n.svelte'
  import PhxDialog from '$lib/components/PhxDialog.svelte'
  import { phxMigrate, phxProfile, phxServer, type PhxMigratePlan, type PhxProfileMeta } from '$lib/ipc'

  /** 已知的失败/提醒码（只有这些才翻译；未知码原样展示，方便反馈） */
  const KNOWN_CODES = new Set([
    'duplicate_id', 'items_missing', 'item_incomplete', 'renamed', 'tpl_missing', 'dismantled_by_player',
    'no_old_class', 'slot_filter_class_blocked', 'no_candidate', 'stack_clamped', 'not_written'
  ])

  let env = $state<{ currentDb: string | null; currentProfile: string | null }>({ currentDb: null, currentProfile: null })
  let profiles = $state<PhxProfileMeta[]>([])
  let fromDb = $state('')
  let toDb = $state('')
  let plan = $state<PhxMigratePlan | null>(null)
  let err = $state('')
  let done = $state('')
  let busy = $state(false)
  let ready = $state(false)
  let applyOpen = $state(false)
  let undoOpen = $state(false)
  /** 预览实际对应的存档与代次；切档即作废，不能把旧预览应用到新档 */
  let previewProfileId = ''
  let previewGeneration = -1
  let profileGeneration = 0

  let cur = $derived(profiles.find((p) => p.id === env.currentProfile) ?? null)

  function isKnown(code: string): boolean {
    return KNOWN_CODES.has(code)
  }

  function codeText(code: string): string {
    return isKnown(code) ? t(('migrate.code.' + code) as MessageKey) : code
  }

  function levelText(level: string): string {
    if (level === 'error') return t('migrate.level.error')
    if (level === 'warn') return t('migrate.level.warn')
    return t('migrate.level.info')
  }

  function stateKey(): MessageKey {
    const p = plan
    if (!p) return 'migrate.stateIdle'
    if (p.writesNothing) return 'migrate.stateBlocked'
    if (p.shaAfter !== null) return p.verified ? 'migrate.stateApplied' : 'migrate.stateUnverified'
    return 'migrate.statePreview'
  }

  function invList(p: PhxMigratePlan): { key: MessageKey; ok: boolean }[] {
    const i = p.invariants
    return [
      { key: 'migrate.inv.i1', ok: i.i1UniqueIds },
      { key: 'migrate.inv.i2', ok: i.i2ParentChain },
      { key: 'migrate.inv.i3', ok: i.i3PlateSlots },
      { key: 'migrate.inv.i5', ok: i.i5Stacks },
      { key: 'migrate.inv.i6', ok: i.i6Weapons },
      { key: 'migrate.inv.i7', ok: i.i7Count }
    ]
  }

  function canApply(): boolean {
    return !busy && ready && plan !== null && plan.shaAfter === null && !plan.writesNothing
      && previewProfileId !== '' && previewProfileId === env.currentProfile
      && previewGeneration === profileGeneration
  }

  function resetPreview(): void {
    plan = null
    previewProfileId = ''
    previewGeneration = -1
    applyOpen = false
  }

  /** 任何目录改动都会让旧预览失效：旧摘要不能再拿来当「当前会改什么」看 */
  function touch(): void {
    if (plan && (plan.fromDb !== fromDb || plan.toDb !== toDb)) plan = null
    done = ''
  }

  async function pick(which: 'from' | 'to'): Promise<void> {
    if (busy) return
    err = ''
    try {
      const dir = await phxServer.pick()
      if (!dir) return
      if (which === 'from') fromDb = dir
      else toDb = dir
      touch()
    } catch (e) {
      err = e instanceof Error ? e.message : JSON.stringify(e)
    }
  }

  async function load(): Promise<void> {
    const epoch = profileGeneration
    ready = false
    try {
      const [e, list] = await Promise.all([phxMigrate.env(), phxProfile.list()])
      if (epoch !== profileGeneration) return
      env = e
      profiles = list
      if (!toDb && e.currentDb) toDb = e.currentDb
    } catch (e) {
      if (epoch !== profileGeneration) return
      env = { currentDb: null, currentProfile: null }
      err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      if (epoch === profileGeneration) ready = true
    }
  }

  function onProfileSwitched(): void {
    profileGeneration += 1
    resetPreview()
    undoOpen = false
    err = ''
    done = ''
    void load()
  }

  async function runPreview(): Promise<void> {
    if (busy || !ready || !env.currentProfile) return
    const epoch = profileGeneration
    const profileId = env.currentProfile
    busy = true
    err = ''
    done = ''
    resetPreview()
    try {
      const r = await phxMigrate.preview(fromDb.trim(), toDb.trim())
      if (epoch !== profileGeneration) return
      const currentId = await phxProfile.current()
      if (epoch !== profileGeneration || currentId !== profileId || currentId !== env.currentProfile) {
        resetPreview()
        return
      }
      // 预览结果也以它实际用的目录为准（输入框可能带首尾空白）
      fromDb = r.fromDb
      toDb = r.toDb
      previewProfileId = profileId
      previewGeneration = epoch
      plan = r
    } catch (e) {
      if (epoch !== profileGeneration) return
      resetPreview()
      err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      busy = false
    }
  }

  async function openApply(): Promise<void> {
    const p = plan
    const epoch = previewGeneration
    const profileId = previewProfileId
    if (busy || !p || !canApply()) return
    busy = true
    err = ''
    try {
      const currentId = await phxProfile.current()
      if (epoch !== profileGeneration || previewGeneration !== epoch || previewProfileId !== profileId
        || !plan || currentId !== profileId || currentId !== env.currentProfile) {
        resetPreview()
        return
      }
      applyOpen = true
    } catch (e) {
      if (epoch === profileGeneration) err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      busy = false
    }
  }

  async function doApply(): Promise<void> {
    const p = plan
    const epoch = previewGeneration
    const profileId = previewProfileId
    applyOpen = false
    if (busy || !p || !profileId || epoch !== profileGeneration || previewProfileId !== profileId
      || profileId !== env.currentProfile || p.shaAfter !== null || p.writesNothing || !ready) return
    busy = true
    err = ''
    done = ''
    try {
      const currentId = await phxProfile.current()
      if (epoch !== profileGeneration || previewGeneration !== epoch || previewProfileId !== profileId
        || !plan || currentId !== profileId || currentId !== env.currentProfile) {
        resetPreview()
        return
      }
      // 三个参数都锁定这份预览：即使校验后托盘瞬时切档，Rust 也只可能写预览对应的旧档，不会落到新档
      const r = await phxMigrate.apply(p.fromDb, p.toDb, p.profile)
      if (epoch !== profileGeneration || previewGeneration !== epoch || previewProfileId !== profileId) return
      plan = r
      if (r.shaAfter !== null) done = r.verified ? t('migrate.stateApplied') : t('migrate.stateUnverified')
    } catch (e) {
      if (epoch === profileGeneration) err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      busy = false
    }
  }

  async function doUndo(): Promise<void> {
    const epoch = profileGeneration
    busy = true
    err = ''
    done = ''
    try {
      const r = await phxMigrate.undo()
      if (epoch !== profileGeneration) return
      if (r.restored) {
        done = t('migrate.undoDone') + r.sha.slice(0, 16) + '…'
        // 撤回后档案回到迁移前，手里的预览/应用结果都过期了
        resetPreview()
      } else {
        err = t('migrate.undoBad') + ' sha256 ' + r.sha.slice(0, 16) + '…'
      }
    } catch (e) {
      if (epoch === profileGeneration) err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      busy = false
    }
  }

  async function exportNow(): Promise<void> {
    const p = plan
    const epoch = profileGeneration
    if (busy || !p || !ready || !previewProfileId || previewGeneration !== epoch) return
    busy = true
    err = ''
    done = ''
    try {
      const kind = p.shaAfter !== null ? 'apply' : 'preview'
      const r = await phxMigrate.exportReport(kind, p)
      if (epoch !== profileGeneration) return
      done = t('migrate.exported') + ' ' + r.path
    } catch (e) {
      if (epoch === profileGeneration) err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      busy = false
    }
  }

  onMount(() => {
    void load()
    const off = listen('tray:profile-switched', onProfileSwitched)
    return () => {
      void off.then((unlisten) => unlisten())
    }
  })
</script>

<div class="page">
  <header class="main-head">
    <div>
      <h1 class="large-title">{t('migrate.title')}</h1>
      <p class="head-meta">{t('migrate.hint')}</p>
    </div>
  </header>

  <div class="scroll">
    {#if err}<p class="err">{err}</p>{/if}
    {#if done}<p class="ok">{done}</p>{/if}

    <section class="tile span4">
      <div class="t-head">
        <span class="t-name">{t('migrate.profile')}</span>
        {#if plan}<span class="badge" class:bad={plan.writesNothing} class:good={!plan.writesNothing && plan.shaAfter !== null && plan.verified} class:mid={!plan.writesNothing && plan.shaAfter === null}>{t(stateKey())}</span>{:else}<span class="t-count">{t('migrate.stateIdle')}</span>{/if}
      </div>
      {#if ready && !env.currentProfile}
        <p class="empty">{t('migrate.profileNone')}</p>
      {:else if env.currentProfile}
        <div class="mline"><span class="k">ID</span><code>{cur ? cur.nickname + ' · ' : ''}{env.currentProfile}</code></div>
      {/if}
    </section>

    <section class="tile span4">
      <div class="t-head"><span class="t-name">{t('migrate.title')}</span></div>
      <div class="dirrow">
        <div class="dirhead">
          <span class="dirlabel">{t('migrate.fromDb')}</span>
          <span class="dirlabel">{t('migrate.toDb')}</span>
        </div>
        <div class="dirline">
          <input class="inp path" bind:value={fromDb} oninput={touch} disabled={busy} placeholder={t('migrate.fromDbHint')} spellcheck="false" />
          <button class="mini" disabled={busy} onclick={() => void pick('from')}>{t('migrate.pick')}</button>
          <input class="inp path" bind:value={toDb} oninput={touch} disabled={busy} placeholder={t('migrate.toDbHint')} spellcheck="false" />
          <button class="mini" disabled={busy} onclick={() => void pick('to')}>{t('migrate.pick')}</button>
        </div>
        <p class="hint2">{t('migrate.fromDbHint')}</p>
        <p class="hint2">{t('migrate.toDbHint')}</p>
      </div>
      <div class="picker">
        <button class="mini primary" disabled={busy || !ready || !env.currentProfile || !fromDb.trim() || !toDb.trim()} onclick={() => void runPreview()}>
          {t('migrate.preview')}
        </button>
        <button class="mini primary" disabled={!canApply()} onclick={() => void openApply()}>{t('migrate.apply')}</button>
        <button class="mini ghost" disabled={busy} onclick={() => (undoOpen = true)}>{t('migrate.undo')}</button>
        <button class="mini" disabled={busy || !plan} onclick={() => void exportNow()}>{t('migrate.export')}</button>
      </div>
      <p class="hint2">{t('migrate.note')}</p>
    </section>

    <section class="tile span4">
      <div class="t-head"><span class="t-name">{t('migrate.policyTitle')}</span></div>
      <ul class="rows">
        <li class="pol">{t('migrate.policyA')}</li>
        <li class="pol">{t('migrate.policyB')}</li>
        <li class="pol">{t('migrate.policyC')}</li>
      </ul>
    </section>

    {#if plan}
      {@const p = plan}
      <section class="tile span4">
        <div class="t-head">
          <span class="t-name">{t('migrate.title')}</span>
          <span class="t-count">{p.profile.slice(0, 8)}… · {t('migrate.sum.total')} {p.summary.total}</span>
        </div>
        <div class="stats">
          <div class="stat"><span class="sv">{p.summary.total}</span><span class="sk">{t('migrate.sum.total')}</span></div>
          <div class="stat"><span class="sv">{p.summary.exact}</span><span class="sk">{t('migrate.sum.exact')}</span></div>
          <div class="stat"><span class="sv">{p.summary.renamed}</span><span class="sk">{t('migrate.sum.renamed')}</span></div>
          <div class="stat"><span class="sv">{p.summary.missing}</span><span class="sk">{t('migrate.sum.missing')}</span></div>
          <div class="stat"><span class="sv">{p.summary.platesAdded}</span><span class="sk">{t('migrate.sum.plates')}</span></div>
          <div class="stat"><span class="sv">{p.summary.armorZeroed}</span><span class="sk">{t('migrate.sum.zeroed')}</span></div>
          <div class="stat"><span class="sv" class:bad={p.summary.errors > 0}>{p.summary.errors}</span><span class="sk">{t('migrate.sum.errors')}</span></div>
          <div class="stat"><span class="sv" class:mid={p.summary.warnings > 0}>{p.summary.warnings}</span><span class="sk">{t('migrate.sum.warnings')}</span></div>
        </div>
      </section>

      <section class="tile span2">
        <div class="t-head">
          <span class="t-name">{t('migrate.invariants')}</span>
          <span class="t-count">{p.invariants.detail.length}</span>
        </div>
        <ul class="rows">
          {#each invList(p) as it (it.key)}
            <li class="row">
              <span class="mark" class:good={it.ok} class:bad={!it.ok}>{it.ok ? '✓' : '✗'}</span>
              <span class="invname">{t(it.key)}</span>
            </li>
          {/each}
        </ul>
        {#if p.invariants.detail.length > 0}
          <ul class="rows det">
            {#each p.invariants.detail as d, i (i)}
              <li class="detline">{d}</li>
            {/each}
          </ul>
        {/if}
      </section>

      <section class="tile span2">
        <div class="t-head">
          <span class="t-name">{p.shaAfter !== null ? t('migrate.shaAfter') : t('migrate.shaBefore')}</span>
          {#if p.shaAfter !== null}
            <span class="t-count" class:good={p.verified} class:bad={!p.verified}>{p.verified ? t('migrate.verified') : t('migrate.notVerified')}</span>
          {/if}
        </div>
        <div class="mline"><span class="k">{t('migrate.shaBefore')}</span><code>{p.shaBefore}</code></div>
        {#if p.shaAfter !== null}
          <div class="mline"><span class="k">{t('migrate.shaAfter')}</span><code>{p.shaAfter}</code></div>
        {/if}
        {#if p.backup}
          <div class="mline"><span class="k">{t('migrate.backup')}</span><code class="wrap">{p.backup}</code></div>
        {/if}
        <div class="mline"><span class="k">DB</span><code class="wrap">{p.fromDb} → {p.toDb}</code></div>
      </section>

      {#if p.plates.length > 0}
        <section class="tile span4">
          <div class="t-head">
            <span class="t-name">{t('migrate.plates')}</span>
            <span class="t-count">{p.plates.length}</span>
          </div>
          <ul class="rows">
            {#each p.plates as pl, i (pl.armorId + '#' + pl.slot + '#' + i)}
              <li class="row">
                <code class="tpl">{pl.armorId}</code>
                <span class="slot">{pl.slot}</span>
                <code class="tpl">{pl.tpl}</code>
                <span class="dur">{pl.durability} / {pl.maxDurability}</span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      <section class="tile span4">
        <div class="t-head">
          <span class="t-name">{t('migrate.entries')}</span>
          <span class="t-count">{p.entries.length}</span>
        </div>
        {#if p.entries.length === 0}
          <p class="empty">{t('migrate.entriesEmpty')}</p>
        {:else}
          <ul class="rows">
            {#each p.entries as e, i (i)}
              <li class="entry">
                <div class="eline">
                  <span class="lv" class:bad={e.level === 'error'} class:mid={e.level === 'warn'} class:info={e.level === 'info'}>{levelText(e.level)}</span>
                  <span class="ecode">{codeText(e.code)}</span>
                  {#if e.localId}<code class="tpl">{e.localId}</code>{/if}
                  {#if e.from && e.to && e.from !== e.to}<code class="tpl">{e.from} → {e.to}</code>{/if}
                </div>
                {#if e.candidates.length > 0}
                  <div class="esub">{t('migrate.candidates')}{e.candidates.join(', ')}</div>
                {/if}
                {#if e.detail}<div class="esub">{e.detail}</div>{/if}
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}
  </div>
</div>

<PhxDialog
  bind:open={applyOpen}
  heading={t('migrate.confirmApplyTitle')}
  text={t('migrate.confirmApplyBody')}
  confirmText={t('migrate.apply')}
  onconfirm={() => void doApply()}
/>
<PhxDialog
  bind:open={undoOpen}
  heading={t('migrate.confirmUndoTitle')}
  text={t('migrate.confirmUndoBody')}
  confirmText={t('migrate.undo')}
  onconfirm={() => void doUndo()}
/>

<style>
  .page { display: flex; flex-direction: column; height: 100%; }
  .main-head { padding: 24px 24px 0; display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; }
  .large-title { margin: 0; font-size: 34px; font-weight: 700; letter-spacing: -0.4px; color: var(--phx-text-primary); }
  .head-meta { margin: 6px 0 0; font-size: 13px; color: var(--phx-text-2); }
  .scroll { flex: 1; overflow: auto; padding: 16px 24px 104px; display: grid; grid-template-columns: repeat(4, 1fr); gap: 12px; align-content: start; }
  .tile { background: var(--phx-surface-2); border-radius: var(--phx-r-card); box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong); padding: 11px 14px 12px; min-width: 0; }
  .span4 { grid-column: span 4; }
  .span2 { grid-column: span 2; min-width: 0; }
  .t-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 8px; }
  .t-name { font-size: 13px; font-weight: 600; color: var(--phx-text-1); }
  .t-count { font: 500 12px/1.2 var(--phx-font-mono); color: var(--phx-text-3); min-width: 0; overflow-wrap: anywhere; text-align: right; }
  .t-count.good { color: var(--phx-green); }
  .t-count.bad { color: var(--phx-red); }
  .badge { font: 600 11.5px/1 var(--phx-font-sans); padding: 4px 8px; border-radius: 999px; background: var(--phx-fill-tertiary); color: var(--phx-text-2); }
  .badge.good { background: var(--phx-green-dim); color: var(--phx-green); }
  .badge.bad { background: var(--phx-red-dim); color: var(--phx-red); }
  .badge.mid { background: var(--phx-accent-dim); color: var(--phx-accent); }
  .dirrow { display: flex; flex-direction: column; gap: 4px; }
  .dirhead { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; }
  .dirlabel { font-size: 12px; font-weight: 600; color: var(--phx-text-2); }
  .dirline { display: grid; grid-template-columns: 1fr auto 1fr auto; gap: 8px; align-items: center; }
  .inp { height: 30px; padding: 0 10px; border-radius: 6px; border: 0.5px solid var(--phx-sep-strong); background: var(--phx-fill-tertiary); color: var(--phx-text-primary); font: 500 12px/1 var(--phx-font-sans); min-width: 0; }
  .inp.path { font-family: var(--phx-font-mono); width: 100%; box-sizing: border-box; }
  .inp:focus { outline: 1px solid var(--phx-accent); outline-offset: -1px; }
  .picker { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin-top: 10px; }
  .mini { height: 30px; padding: 0 12px; border-radius: 6px; border: 0; background: var(--phx-fill-tertiary); color: var(--phx-text-primary); font: 600 12px/1 var(--phx-font-sans); cursor: pointer; white-space: nowrap; }
  .mini.primary { background: var(--phx-accent); color: var(--phx-on-accent); }
  .mini.ghost { background: transparent; box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong); }
  .mini:disabled { opacity: 0.45; cursor: default; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .row { display: flex; align-items: center; gap: 10px; padding: 7px 0; border-top: 0.5px solid var(--phx-sep); font-size: 12.5px; color: var(--phx-text-2); }
  .row:first-child { border-top: 0; }
  .pol { padding: 7px 0; border-top: 0.5px solid var(--phx-sep); font-size: 12.5px; line-height: 1.55; color: var(--phx-text-2); }
  .pol:first-child { border-top: 0; }
  .stats { display: grid; grid-template-columns: repeat(8, 1fr); gap: 8px; }
  .stat { display: flex; flex-direction: column; gap: 4px; padding: 8px 10px; border-radius: 8px; background: var(--phx-fill-tertiary); min-width: 0; }
  .sv { font: 600 18px/1 var(--phx-font-mono); color: var(--phx-text-primary); }
  .sv.bad { color: var(--phx-red); }
  .sv.mid { color: var(--phx-warn); }
  .sk { font-size: 11.5px; color: var(--phx-text-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mark { width: 16px; text-align: center; font-weight: 700; }
  .mark.good { color: var(--phx-green); }
  .mark.bad { color: var(--phx-red); }
  .invname { font-size: 12.5px; color: var(--phx-text-2); }
  .det { margin-top: 6px; border-top: 0.5px solid var(--phx-sep); padding-top: 4px; }
  .detline { font: 500 11.5px/1.5 var(--phx-font-mono); color: var(--phx-text-3); padding: 2px 0; overflow-wrap: anywhere; }
  .mline { display: flex; gap: 10px; padding: 4px 0; font-size: 12px; color: var(--phx-text-2); align-items: baseline; }
  .mline .k { flex: none; min-width: 56px; color: var(--phx-text-3); }
  .mline code { font-family: var(--phx-font-mono); color: var(--phx-text-1); min-width: 0; overflow-wrap: anywhere; }
  .tpl { font: 500 11.5px/1.4 var(--phx-font-mono); color: var(--phx-text-2); }
  .slot { font: 600 11.5px/1 var(--phx-font-mono); color: var(--phx-text-1); }
  .dur { margin-left: auto; font: 500 11.5px/1 var(--phx-font-mono); color: var(--phx-text-3); }
  .entry { padding: 8px 0; border-top: 0.5px solid var(--phx-sep); display: flex; flex-direction: column; gap: 4px; }
  .entry:first-child { border-top: 0; }
  .eline { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .lv { font: 600 11px/1 var(--phx-font-sans); padding: 3px 7px; border-radius: 999px; background: var(--phx-fill-tertiary); color: var(--phx-text-2); }
  .lv.bad { background: var(--phx-red-dim); color: var(--phx-red); }
  .lv.mid { background: var(--phx-warn-bg); color: var(--phx-warn); }
  .lv.info { background: var(--phx-green-dim); color: var(--phx-green); }
  .ecode { font-size: 12.5px; color: var(--phx-text-1); }
  .esub { font-size: 11.5px; line-height: 1.5; color: var(--phx-text-3); overflow-wrap: anywhere; }
  .empty { margin: 4px 0; font-size: 12.5px; color: var(--phx-text-3); }
  .hint2 { margin: 6px 0 0; font-size: 12px; line-height: 1.6; color: var(--phx-text-3); overflow-wrap: anywhere; }
  .err { grid-column: span 4; margin: 0; color: var(--phx-red); font-size: 12.5px; overflow-wrap: anywhere; }
  .ok { grid-column: span 4; margin: 0; color: var(--phx-green); font-size: 12.5px; overflow-wrap: anywhere; }
</style>
