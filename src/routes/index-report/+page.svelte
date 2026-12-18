<script lang="ts">
  // 内容索引报告（0.4.0 地基）：把「这套库 × 当前档案」的对照结果摆出来，只读。
  // 数据由 Rust `indexer::index_report` 给出，落盘在 %APPDATA%\com.phoenix.drx\index\。
  // 视觉走 02b 主页同一套语言：页头 + 便当网格 + surface-2 卡片（不是自创的整行列表）。
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { t } from '$lib/i18n/i18n.svelte'
  import { phxIndex, type PhxIndexReport } from '$lib/ipc'

  let rep = $state<PhxIndexReport | null>(null)
  let err = $state('')
  let loading = $state(true)
  let busy = $state(false)
  let epoch = 0
  // 每行未知项的输入框草稿：tpl -> 用户填的目标模板 id
  let draft = $state<Record<string, string>>({})

  async function load(): Promise<void> {
    const token = ++epoch
    loading = true
    err = ''
    try {
      const next = await phxIndex.report()
      if (token !== epoch) return
      rep = next
    } catch (e) {
      if (token !== epoch) return
      // 切档或重读失败后不能继续展示上一份报告。
      rep = null
      err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      if (token === epoch) loading = false
    }
  }

  async function mapOne(tpl: string): Promise<void> {
    const target = (draft[tpl] ?? '').trim()
    if (!target || busy) return
    const token = epoch
    busy = true
    try {
      await phxIndex.map(tpl, target)
      draft[tpl] = ''
      if (token === epoch) await load()
    } catch (e) {
      if (token === epoch) err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      busy = false
    }
  }

  async function unmap(tpl: string): Promise<void> {
    if (busy) return
    const token = epoch
    busy = true
    try {
      await phxIndex.unmap(tpl)
      if (token === epoch) await load()
    } catch (e) {
      if (token === epoch) err = e instanceof Error ? e.message : JSON.stringify(e)
    } finally {
      busy = false
    }
  }

  async function refresh(): Promise<void> {
    draft = {}
    await load()
  }

  onMount(() => {
    void refresh()
    const off = listen('tray:profile-switched', () => void refresh())
    return () => { void off.then((unlisten) => unlisten()) }
  })
</script>

<div class="page">
  <header class="main-head">
    <div>
      <h1 class="large-title">{t('index.title')}</h1>
      <p class="head-meta">{t('index.hint')}</p>
    </div>
  </header>

  <div class="scroll">
    {#if err}
      <p class="err">{err}</p>
    {/if}

    {#if loading}
      <div class="bento boot">
        {#each [0, 1, 2, 3, 4, 5] as i (i)}
          <div class="tile"><i class="phx-sk" style="width:52%"></i><i class="phx-sk" style="width:36%;height:22px"></i></div>
        {/each}
        <div class="tile span4"><i class="phx-sk" style="width:24%"></i><i class="phx-sk" style="width:72%"></i></div>
      </div>
    {:else if rep}
      <div class="bento phx-fade-in">
        <div class="facts">
        <!-- 六个事实格：与主页 stat 同构（k 小字 + v 等宽数字） -->
        <section class="tile">
          <div class="k">{t('index.tplCount')}</div>
          <div class="v">{rep.tplCount}</div>
        </section>
        <section class="tile">
          <div class="k">{t('index.itemCount')}</div>
          <div class="v">{rep.itemCount}</div>
        </section>
        <section class="tile">
          <div class="k">{t('index.used')}</div>
          <div class="v">{rep.usedTplCount}</div>
        </section>
        <section class="tile">
          <div class="k">{t('index.known')}</div>
          <div class="v">{rep.knownTplCount}</div>
        </section>
        <section class="tile">
          <div class="k">{t('index.unknown')}</div>
          <div class="v" class:warn={rep.unknown.length > 0}>{rep.unknown.length}</div>
        </section>
        <section class="tile">
          <div class="k">{t('index.builtMs')}</div>
          <div class="v">{rep.builtMs} ms</div>
        </section>
        </div>

        <!-- 认不出的条目 -->
        <section class="tile span4">
          <div class="t-head">
            <span class="t-name">{t('index.unknownTitle')}</span>
            <span class="t-count">{rep.unknown.length}</span>
          </div>
          {#if rep.unknown.length === 0}
            <p class="empty">{t('index.unknownEmpty')}</p>
          {:else}
            <ul class="rows">
              {#each rep.unknown as u (u.tpl)}
                <li class="row">
                  <code class="tpl">{u.tpl}</code>
                  <span class="cnt">×{u.count}</span>
                  {#if u.parent}<span class="parent">{u.parent}</span>{/if}
                  <input
                    class="inp"
                    placeholder={t('index.mapPlaceholder')}
                    bind:value={draft[u.tpl]}
                    disabled={busy}
                    onkeydown={(e) => { if (e.key === 'Enter' && !busy) void mapOne(u.tpl) }}
                  />
                  <button class="mini" disabled={busy} onclick={() => void mapOne(u.tpl)}>{t('index.mapSave')}</button>
                </li>
              {/each}
            </ul>
          {/if}
          <p class="hint2">{t('index.mapHint')}</p>
        </section>

        <!-- 已手工指定 -->
        <section class="tile span4">
          <div class="t-head">
            <span class="t-name">{t('index.mappedTitle')}</span>
            <span class="t-count">{rep.mapped.length}</span>
          </div>
          {#if rep.mapped.length === 0}
            <p class="empty">{t('index.mappedEmpty')}</p>
          {:else}
            <ul class="rows">
              {#each rep.mapped as m (m.tpl)}
                <li class="row">
                  <code class="tpl">{m.tpl}</code>
                  <span class="cnt">×{m.count}</span>
                  <span class="arrow">→</span>
                  <code class="tpl">{m.target}</code>
                  <button class="mini" disabled={busy} onclick={() => void unmap(m.tpl)}>{t('index.unmap')}</button>
                </li>
              {/each}
            </ul>
          {/if}
        </section>

        <!-- 疑似重复 -->
        <section class="tile span4">
          <div class="t-head">
            <span class="t-name">{t('index.dupsTitle')}</span>
            <span class="t-count">{rep.dups.length}</span>
          </div>
          {#if rep.dups.length === 0}
            <p class="empty">{t('index.dupsEmpty')}</p>
          {:else}
            <ul class="rows">
              {#each rep.dups as d, i (d.name + '#' + i)}
                <li class="row">
                  <span class="dupname">{d.name}</span>
                  <span class="tpls">{d.tpls.join(' · ')}</span>
                </li>
              {/each}
            </ul>
          {/if}
        </section>

        <!-- 索引信息 -->
        <section class="tile span4">
          <div class="t-head">
            <span class="t-name">{t('index.file')}</span>
            {#if rep.fromCache}<span class="badge">{t('index.cached')}</span>{/if}
          </div>
          <div class="mline"><span class="k">{t('index.dbFp')}</span><code>{rep.dbFingerprint}</code></div>
          <div class="mline"><span class="k">{t('index.profileFp')}</span><code>{rep.profileFingerprint}</code></div>
          <div class="mline"><span class="k">{t('index.file')}</span><code>{rep.path}</code></div>
        </section>
      </div>
    {/if}
  </div>
</div>

<style>
  /* 02b 稿图原值：页头 + 4 列便当网格，卡片一律 surface-2 + 0.5px 内描边 */
  .page {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .main-head {
    padding: 24px 24px 0;
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
  }
  .large-title {
    font-size: 34px;
    font-weight: 700;
    letter-spacing: -0.4px;
    line-height: 1.15;
    margin: 0;
  }
  .head-meta {
    margin: 6px 0 0;
    font-size: 13px;
    color: var(--phx-text-2);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 24px 104px;
  }
  .bento {
    margin-top: 16px;
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 12px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    background: var(--phx-surface-2);
    border-radius: var(--phx-r-card);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
    padding: 11px 14px 12px;
    font-size: 13px;
    color: var(--phx-text);
    min-width: 0;
  }
  .facts {
    grid-column: span 4;
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }
  .span4 {
    grid-column: span 4;
  }
  .k {
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .v {
    margin-top: 6px;
    font-family: var(--phx-font-mono);
    font-size: 20px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }
  .v.warn {
    color: var(--phx-yellow);
  }
  .t-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
  }
  .t-name {
    font-size: 13px;
    font-weight: 600;
  }
  .t-count {
    margin-left: auto;
    font-family: var(--phx-font-mono);
    font-size: 12px;
    color: var(--phx-text-2);
  }
  .badge {
    margin-left: auto;
    padding: 2px 8px;
    border-radius: var(--phx-r-pill);
    background: var(--phx-accent-dim);
    color: var(--phx-accent);
    font-size: 11px;
    font-weight: 600;
  }
  .rows {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 340px;
    overflow: auto;
  }
  .row {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 7px 0;
    border-top: 0.5px solid var(--phx-sep);
    min-width: 0;
  }
  .row:first-child {
    border-top: none;
  }
  .tpl {
    font-family: var(--phx-font-mono);
    font-size: 12px;
    color: var(--phx-text-2);
    flex: none;
  }
  .cnt {
    font-family: var(--phx-font-mono);
    font-size: 12px;
    color: var(--phx-yellow);
    flex: none;
  }
  .parent {
    font-family: var(--phx-font-mono);
    font-size: 11px;
    color: var(--phx-text-3);
    margin-left: auto;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dupname {
    flex: none;
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
  }
  .tpls {
    font-family: var(--phx-font-mono);
    font-size: 11px;
    color: var(--phx-text-3);
    line-height: 1.6;
    min-width: 0;
    word-break: break-all;
  }
  .mline {
    display: flex;
    gap: 10px;
    padding: 6px 0;
    border-top: 0.5px solid var(--phx-sep);
    min-width: 0;
  }
  .mline:first-of-type {
    border-top: none;
  }
  .mline code {
    font-family: var(--phx-font-mono);
    font-size: 12px;
    color: var(--phx-text-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .empty {
    margin: 4px 0 2px;
    font-size: 12px;
    color: var(--phx-text-3);
  }
  .err {
    margin: 16px 0 0;
    font-size: 13px;
    color: var(--phx-danger);
  }

  .inp {
    margin-left: auto;
    width: 190px;
    height: 26px;
    padding: 0 8px;
    border-radius: 6px;
    border: 0.5px solid var(--phx-sep-strong);
    background: var(--phx-fill-tertiary);
    color: var(--phx-text-primary);
    font: 500 11.5px/1 var(--phx-font-mono);
  }
  .inp::placeholder {
    color: var(--phx-text-3);
    font-family: var(--phx-font-sans);
  }
  .mini {
    height: 26px;
    padding: 0 10px;
    border-radius: 6px;
    border: 0;
    background: var(--phx-fill-tertiary);
    color: var(--phx-text-primary);
    font: 600 12px/1 var(--phx-font-sans);
    cursor: pointer;
  }
  .mini:hover { background: var(--phx-fill-secondary); }
  .arrow { color: var(--phx-text-3); font-size: 12px; }
  .hint2 {
    margin: 8px 0 0;
    font-size: 12px;
    line-height: 1.6;
    color: var(--phx-text-3);
  }
</style>
