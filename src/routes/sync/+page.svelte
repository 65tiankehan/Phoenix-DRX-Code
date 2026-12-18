<script lang="ts">
  // 档案间同步（0.4.0 T5）：把另一个档案的 items / quests / skills 搬进当前档案。
  // 三步：预览（只算不写）→ 应用（先备份再写）→ 撤回（按备份字节恢复并核对 sha256）。
  // 视觉走 02b 首页语汇：页头 + 便当卡 + surface-2。
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { t } from '$lib/i18n/i18n.svelte'
  import { phxProfile, phxProfileSync, type PhxProfileMeta, type PhxSyncPreview } from '$lib/ipc'
  import type { MessageKey } from '$lib/i18n/i18n.svelte'

  let profiles = $state<PhxProfileMeta[]>([])
  let source = $state('')
  let preview = $state<PhxSyncPreview | null>(null)
  let err = $state('')
  let busy = $state(false)
  let done = $state('')
  /** 档案上下文与操作的代次；旧档或旧操作的回包不得改写新档页面。 */
  let contextSeq = 0
  let opSeq = 0

  async function loadProfiles(): Promise<void> {
    const seq = contextSeq
    try {
      const list = await phxProfile.list()
      if (seq !== contextSeq) return
      profiles = list
      if (!profiles.some((p) => p.id === source)) source = profiles[0]?.id ?? ''
    } catch (e) {
      if (seq === contextSeq) err = e instanceof Error ? e.message : JSON.stringify(e)
    }
  }

  function invalidatePreview(): void {
    if (!preview) return
    preview = null
    done = ''
  }

  function onProfileSwitched(): void {
    contextSeq += 1
    opSeq += 1
    busy = false
    preview = null
    err = ''
    done = ''
    void loadProfiles()
  }

  async function runPreview(): Promise<void> {
    if (!source || busy) return
    const src = source
    const seq = contextSeq
    const op = ++opSeq
    busy = true
    err = ''
    done = ''
    preview = null
    try {
      const r = await phxProfileSync.preview(src)
      if (op !== opSeq || seq !== contextSeq) return
      const current = (await phxProfile.current()) ?? ''
      if (op !== opSeq || seq !== contextSeq) return
      // 切档竞态或用户已换源：这份计划已不对应当前页面，不能展示或用于应用。
      if (r.source !== src || source !== src || current !== r.target) return
      preview = r
    } catch (e) {
      if (op === opSeq && seq === contextSeq) {
        preview = null
        err = e instanceof Error ? e.message : JSON.stringify(e)
      }
    } finally {
      if (op === opSeq) busy = false
    }
  }

  async function applyNow(): Promise<void> {
    const p = preview
    if (!p || busy || p.shaAfter !== null || p.source !== source) return
    const seq = contextSeq
    const op = ++opSeq
    busy = true
    err = ''
    done = ''
    try {
      const current = (await phxProfile.current()) ?? ''
      if (op !== opSeq || seq !== contextSeq) return
      if (current !== p.target) {
        preview = null
        return
      }
      // 目标锁定为这份预览的 target；后端在写锁内再核对当前档，瞬时切档也不能改投新档。
      const r = await phxProfileSync.apply(p.source, p.target)
      if (op !== opSeq || seq !== contextSeq) return
      if (r.target !== p.target) {
        preview = null
        return
      }
      preview = r
      done = t('psync.applied')
    } catch (e) {
      if (op === opSeq && seq === contextSeq) {
        preview = null
        err = e instanceof Error ? e.message : JSON.stringify(e)
      }
    } finally {
      if (op === opSeq) busy = false
    }
  }

  async function undoNow(): Promise<void> {
    if (busy) return
    const seq = contextSeq
    const op = ++opSeq
    busy = true
    err = ''
    done = ''
    try {
      const r = await phxProfileSync.undo()
      if (op !== opSeq || seq !== contextSeq) return
      done = t('psync.undone') + ' ' + r.sha.slice(0, 12) + '…'
      preview = null
    } catch (e) {
      if (op === opSeq && seq === contextSeq) err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      if (op === opSeq) busy = false
    }
  }

  onMount(() => {
    let disposed = false
    const off = listen('tray:profile-switched', () => {
      if (!disposed) onProfileSwitched()
    })
    void loadProfiles()
    return () => {
      disposed = true
      contextSeq += 1
      opSeq += 1
      void off.then((unlisten) => unlisten())
    }
  })
</script>

<div class="page">
  <header class="main-head">
    <div>
      <h1 class="large-title">{t('psync.title')}</h1>
      <p class="head-meta">{t('psync.hint')}</p>
    </div>
  </header>

  <div class="scroll">
    {#if err}<p class="err">{err}</p>{/if}
    {#if done}<p class="ok">{done}</p>{/if}

    <section class="tile span4">
      <div class="t-head"><span class="t-name">{t('psync.source')}</span></div>
      <div class="picker">
        <select class="inp sel" bind:value={source} onchange={invalidatePreview}>
          {#each profiles as p (p.id)}
            <option value={p.id}>{p.nickname} · {p.id.slice(0, 8)}</option>
          {/each}
        </select>
        <button class="mini" disabled={busy || !source} onclick={() => void runPreview()}>{t('psync.preview')}</button>
        <button class="mini primary" disabled={busy || !preview || preview.shaAfter !== null} onclick={() => void applyNow()}>
          {t('psync.apply')}
        </button>
        <button class="mini" disabled={busy} onclick={() => void undoNow()}>{t('psync.undo')}</button>
      </div>
      <p class="hint2">{t('psync.note')}</p>
    </section>

    {#if preview}
      <section class="tile span4">
        <div class="t-head">
          <span class="t-name">{t('psync.changes')}</span>
          <span class="t-count">sha {preview.shaBefore.slice(0, 12)}…</span>
        </div>
        <ul class="rows">
          {#each preview.changes as c (c.domain)}
            <li class="row">
              <span class="dom">{t(('psync.domain.' + c.domain) as MessageKey)}</span>
              <span class="strat">{c.strategy}</span>
              <span class="cnt">+{c.added}</span>
              <span class="cnt">↻{c.updated}</span>
              <span class="cnt muted">skip {c.skipped}</span>
            </li>
          {/each}
        </ul>
      </section>

      <section class="tile span4">
        <div class="t-head">
          <span class="t-name">{t('psync.conflicts')}</span>
          <span class="t-count">{preview.conflicts.length}</span>
        </div>
        {#if preview.conflicts.length === 0}
          <p class="empty">{t('psync.conflictsEmpty')}</p>
        {:else}
          <ul class="rows">
            {#each preview.conflicts as x, i (x.domain + '#' + i)}
              <li class="row">
                <span class="dom">{t(('psync.domain.' + x.domain) as MessageKey)}</span>
                <code class="tpl">{x.key}</code>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      {#if preview.shaAfter}
        <section class="tile span4">
          <div class="t-head"><span class="t-name">{t('psync.written')}</span></div>
          <div class="mline"><span class="k">sha</span><code>{preview.shaAfter}</code></div>
          {#if preview.backup}
            <div class="mline"><span class="k">{t('psync.backup')}</span><code>{preview.backup}</code></div>
          {/if}
        </section>
      {/if}
    {/if}
  </div>
</div>

<style>
  .page { display: flex; flex-direction: column; height: 100%; }
  .main-head { padding: 24px 24px 0; display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; }
  .large-title { margin: 0; font-size: 34px; font-weight: 700; letter-spacing: -0.4px; color: var(--phx-text-primary); }
  .head-meta { margin: 6px 0 0; font-size: 13px; color: var(--phx-text-2); }
  .scroll { flex: 1; overflow: auto; padding: 16px 24px 104px; display: grid; grid-template-columns: repeat(4, 1fr); gap: 12px; align-content: start; }
  .tile { background: var(--phx-surface-2); border-radius: var(--phx-r-card); box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong); padding: 11px 14px 12px; }
  .span4 { grid-column: span 4; }
  .t-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 8px; }
  .t-name { font-size: 13px; font-weight: 600; color: var(--phx-text-1); }
  .t-count { font: 500 12px/1 var(--phx-font-mono); color: var(--phx-text-3); }
  .picker { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .inp { height: 30px; padding: 0 10px; border-radius: 6px; border: 0.5px solid var(--phx-sep-strong); background: var(--phx-fill-tertiary); color: var(--phx-text-primary); font: 500 12px/1 var(--phx-font-sans); }
  .sel { min-width: 260px; }
  .mini { height: 30px; padding: 0 12px; border-radius: 6px; border: 0; background: var(--phx-fill-tertiary); color: var(--phx-text-primary); font: 600 12px/1 var(--phx-font-sans); cursor: pointer; }
  .mini.primary { background: var(--phx-accent); color: var(--phx-on-accent); }
  .mini:disabled { opacity: 0.45; cursor: default; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .row { display: flex; align-items: center; gap: 10px; padding: 8px 0; border-top: 0.5px solid var(--phx-sep); font-size: 12.5px; color: var(--phx-text-2); }
  .row:first-child { border-top: 0; }
  .dom { width: 90px; font-weight: 600; color: var(--phx-text-1); }
  .strat { width: 110px; color: var(--phx-text-3); }
  .cnt { margin-left: auto; font: 500 12px/1 var(--phx-font-mono); color: var(--phx-text-1); }
  .cnt.muted { color: var(--phx-text-3); margin-left: 6px; }
  .tpl { font: 500 11.5px/1 var(--phx-font-mono); color: var(--phx-text-2); }
  .mline { display: flex; gap: 10px; padding: 4px 0; font-size: 12px; color: var(--phx-text-2); }
  .mline code { font-family: var(--phx-font-mono); color: var(--phx-text-1); }
  .empty { margin: 4px 0; font-size: 12.5px; color: var(--phx-text-3); }
  .hint2 { margin: 8px 0 0; font-size: 12px; line-height: 1.6; color: var(--phx-text-3); }
  .err { grid-column: span 4; margin: 0; color: var(--phx-red); font-size: 12.5px; }
  .ok { grid-column: span 4; margin: 0; color: var(--phx-green); font-size: 12.5px; }
</style>
