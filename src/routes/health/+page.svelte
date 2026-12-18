<script lang="ts">
  // 07 健康页：按 docs/prototypes/07 稿图逐项落地。
  // 数据口径：PMC / Scav 双侧九项指标（七部位 + 水分 / 能量）；联动规则对齐参考
  // CharacterMetric.Current setter——当前 > 上限时上限自动抬高到当前值（上限可单独
  // 下调、不反向联动当前值，当前最低 0）；比例条为稿图提案增补，纯展示不参与保存；
  // 800ms 防抖双侧全量自动保存（稿图无保存按钮），Rust 侧先备份再写盘。
  import { onMount } from 'svelte'
  import { beforeNavigate, goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { listen } from '@tauri-apps/api/event'
  import { t, type MessageKey } from '$lib/i18n/i18n.svelte'
  import { toast } from '$lib/toast.svelte'
  import { phxProfile, phxHealth, type PhxHealthSide, type PhxHealthVital } from '$lib/ipc'
  import { createSerialSaver, createSingleFlightLatest } from '$lib/serialSave'
  import PhxIcon from '$lib/components/PhxIcon.svelte'
  import PhxSegmented from '$lib/components/PhxSegmented.svelte'
  import { playSound } from '$lib/sound'
  import {
    parseHealthInput,
    restoreHealthSide,
    setHealthMetric,
    stepHealthMetric,
    type HealthField,
    type HealthMetric
  } from '$lib/healthModel'

  /** 骨架屏行序号生成 */
  const skRows = (n: number) => [...Array(n).keys()]

  const ICON = { chev: '<path d="M6 9.5 12 15.5 18 9.5"/>' }

  /** 顶层分段：PMC / Scav 两套独立数据（存档 characters.pmc / .scav 同构） */
  type Side = 'pmc' | 'scav'

  /** 分组定义：身体部位（4 列网格）与水分 / 能量（2 列网格），卡内字段键对照存档 */
  const GROUPS: Array<{
    key: string
    title: MessageKey
    cols: number
    rows: Array<{ k: HealthField; en: string; name: MessageKey }>
  }> = [
    {
      key: 'body',
      title: 'health.g.body',
      cols: 4,
      rows: [
        { k: 'head', en: 'Head', name: 'char.health.head' },
        { k: 'chest', en: 'Chest', name: 'char.health.chest' },
        { k: 'stomach', en: 'Stomach', name: 'char.health.stomach' },
        { k: 'leftArm', en: 'LeftArm', name: 'char.health.leftArm' },
        { k: 'rightArm', en: 'RightArm', name: 'char.health.rightArm' },
        { k: 'leftLeg', en: 'LeftLeg', name: 'char.health.leftLeg' },
        { k: 'rightLeg', en: 'RightLeg', name: 'char.health.rightLeg' }
      ]
    },
    {
      key: 'vitals',
      title: 'health.g.vitals',
      cols: 2,
      rows: [
        { k: 'hydration', en: 'Hydration', name: 'char.health.hydration' },
        { k: 'energy', en: 'Energy', name: 'char.health.energy' }
      ]
    }
  ]

  let currentId = $state('')
  let pmc = $state<PhxHealthSide>(blank())
  let scav = $state<PhxHealthSide>(blank())
  let loaded = $state(false)
  /** 首次加载中：骨架屏缓冲（感官层基线 §二）；数据到位或确认无档案后关闭 */
  let booting = $state(true)
  let saving = $state(false)
  let refreshing = $state(false)
  let seg = $state<Side>('pmc')
  let folded = $state<Record<string, boolean>>({})
  /** 自动保存防抖（非渲染态） */
  let saveTimer: ReturnType<typeof setTimeout> | undefined
  let dirty = false
  let pendingLeave: string | null = null
  let leaving = false
  let saveBlocked = $state(false)

  function blank(): PhxHealthSide {
    return {
      head: { current: 0, maximum: 0 },
      chest: { current: 0, maximum: 0 },
      stomach: { current: 0, maximum: 0 },
      leftArm: { current: 0, maximum: 0 },
      rightArm: { current: 0, maximum: 0 },
      leftLeg: { current: 0, maximum: 0 },
      rightLeg: { current: 0, maximum: 0 },
      hydration: { current: 0, maximum: 0 },
      energy: { current: 0, maximum: 0 }
    }
  }

  const sideOf = (): PhxHealthSide => (seg === 'pmc' ? pmc : scav)

  const metaText = $derived(loaded ? t('health.meta.loaded') : t('health.meta.none'))

  /** 比例条填充（上限防零；纯展示、不参与保存——稿图注 3） */
  const pctOf = (v: PhxHealthVital): number =>
    v.maximum > 0 ? Math.min(100, Math.round((v.current / v.maximum) * 100)) : 0

  function toggleFold(k: string): void {
    playSound('ui')
    folded[k] = !folded[k]
  }

  /** 指标写入：数值口径由 healthModel 承担；有效编辑才排入自动保存。 */
  function setMetric(v: PhxHealthVital, which: HealthMetric, raw: number): void {
    if (!loaded || refreshing || saveBlocked) return
    if (setHealthMetric(v, which, raw)) scheduleSave()
  }

  function stepMetric(v: PhxHealthVital, which: 'current' | 'maximum', delta: number): void {
    playSound('ui')
    if (!loaded || refreshing || saveBlocked) return
    if (stepHealthMetric(v, which, delta)) scheduleSave()
  }

  /** 数字框键入（可直接键入的编辑口径——稿图注 2：生产端为数字输入框） */
  function inputMetric(v: PhxHealthVital, which: 'current' | 'maximum', e: Event): void {
    const input = e.currentTarget as HTMLInputElement
    const raw = parseHealthInput(input.value)
    // 清空输入框或键入中间态（例如单独的负号）只是编辑过程，不能当作 0 写回。
    if (raw === null) return
    setMetric(v, which, raw)
    // 取整、封顶或与当前值相等时模型未必变化，浏览器却仍保留原始输入文本。
    // 把输入框同步回模型口径，避免看起来接受了超限值、失焦后又跳回。
    if (loaded && !refreshing && !saveBlocked && input.value !== String(v[which])) {
      input.value = String(v[which])
    }
  }

  function blurMetric(v: PhxHealthVital, which: HealthMetric, e: Event): void {
    const input = e.currentTarget as HTMLInputElement
    const next = String(v[which])
    if (input.value !== next) input.value = next
  }

  /** 全部回满（稿图注 4 提案增补）：当前页签全部指标当前值置为各自上限 */
  function restoreAll(): void {
    if (!loaded || refreshing || saveBlocked) return
    playSound('success')
    if (restoreHealthSide(sideOf())) scheduleSave()
  }

  /** 800ms 防抖全量自动保存；切档（refresh）时丢弃未落盘的防抖 */
  function scheduleSave(): void {
    if (refreshing || saveBlocked) return
    dirty = true
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = setTimeout(() => void doSave(), 800)
  }

  async function saveOnce(): Promise<boolean> {
    const id = currentId
    if (!id) return false
    // 写请求按点击这一笔的实际值发送；在途中继续编辑只进入下一笔，不能搭便车改变本次载荷。
    const payload = {
      pmc: Object.fromEntries(Object.entries(pmc).map(([k, v]) => [k, { ...v }])),
      scav: Object.fromEntries(Object.entries(scav).map(([k, v]) => [k, { ...v }]))
    } as { pmc: PhxHealthSide; scav: PhxHealthSide }
    dirty = false
    saving = true
    try {
      await phxHealth.save(id, payload)
      toast.success(t('health.toast.saved'))
      playSound('success')
      return true
    } catch {
      dirty = true
      toast.error(t('health.toast.failed'))
      return false
    } finally {
      saving = false
    }
  }

  const runSerialSave = createSerialSaver(saveOnce)

  async function doSave(): Promise<void> {
    saveTimer = undefined
    if (refreshing || !dirty || !currentId) return
    await runSerialSave()
  }

  /** 离页/刷新屏障：等待在途保存；明确失败时只做一次显式重试，仍失败则保留脏状态。 */
  async function flushPendingSave(): Promise<boolean> {
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = undefined
    if (!currentId || (!dirty && !saving)) return true
    if (dirty) await runSerialSave()
    if (await runSerialSave.whenIdle()) {
      if (!dirty) return true
      // 等前一笔落盘期间又改了一笔：清掉新设的防抖计时器，并把它并入本轮补写。
      if (saveTimer) clearTimeout(saveTimer)
      saveTimer = undefined
      await runSerialSave()
      return !dirty && (await runSerialSave.whenIdle())
    }
    if (!dirty) return true
    await runSerialSave()
    return !dirty && (await runSerialSave.whenIdle())
  }

  /**
   * 单飞刷新。托盘连续切档时排队再读，每个 await 后丢弃过期响应；
   * 新 id、数据与基态同一次提交，旧档保存未成功前不切到新档。
   */
  const refreshLatest = createSingleFlightLatest(async (isStale) => {
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = undefined
    if (!(await flushPendingSave()) || isStale()) return

    let id = ''
    let data: Awaited<ReturnType<typeof phxHealth.load>> = null
    try {
      id = (await phxProfile.current()) ?? ''
      if (isStale()) return
      if (id) data = await phxHealth.load(id)
    } catch {
      data = null
    }
    if (isStale()) return
    currentId = id
    pmc = data?.pmc ?? blank()
    scav = data?.scav ?? blank()
    loaded = Boolean(data)
    dirty = false
    seg = 'pmc'
    folded = {}
    booting = false
  })

  function refresh(): Promise<void> {
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = undefined
    refreshing = true
    return refreshLatest().finally(() => {
      refreshing = false
    })
  }

  async function leaveAfterFlush(): Promise<void> {
    const target = pendingLeave
    if (!target) return
    saveBlocked = true
    try {
      if (!(await flushPendingSave())) return
      leaving = true
      // target 是 beforeNavigate 提供的站内路径；类型重载按字面量路由收窄，运行时仍交给 resolve。
      await goto(resolve(target as '/'))
    } finally {
      saveBlocked = false
      leaving = false
      pendingLeave = null
    }
  }

  onMount(() => {
    void refresh()
    // 托盘「切换存档」后刷新健康页（Rust 侧 emit；本页卸载时退订并落盘未保存变更）
    const off = listen('tray:profile-switched', () => void refresh())
    return () => {
      void off.then((unlisten) => unlisten())
      if (saveTimer) clearTimeout(saveTimer)
      saveTimer = undefined
      void flushPendingSave()
    }
  })

  beforeNavigate(({ to, cancel, willUnload }) => {
    if (willUnload || !to || leaving || (!dirty && !saving)) return
    cancel()
    if (pendingLeave) return
    pendingLeave = `${to.url.pathname}${to.url.search}${to.url.hash}`
    void leaveAfterFlush()
  })

  function onBeforeUnload(e: BeforeUnloadEvent): void {
    if (!dirty && !saving) return
    e.preventDefault()
    e.returnValue = ''
  }
</script>

<svelte:window onbeforeunload={onBeforeUnload} />

<div class="page">
  <header class="main-head">
    <div>
      <div class="large-title">{t('health.title')}</div>
      <div class="head-meta">{metaText}</div>
    </div>
    <div class="head-actions">
      <button class="btn primary" type="button" onclick={restoreAll} disabled={!loaded || refreshing || saving}>
        {t('health.act.restore')}
      </button>
    </div>
  </header>

  <div class="body">
    <!-- 骨架层：镜像分段 + 指标分组真实布局；数据就绪加 .gone 淡出，与新内容交叉淡化（感官层基线 §二） -->
    <div class="boot phx-boot" class:gone={!booting}>
      <div class="toolbar">
        <i class="phx-sk seg-sk"></i>
        <i class="phx-sk seg-sk"></i>
      </div>
      <div class="scroll">
        <section class="qgroup">
          <div class="ghead">
            <i class="phx-sk slim" style="width:56px"></i>
            <i class="phx-sk gc-sk"></i>
            <i class="phx-sk chev-sk"></i>
          </div>
          <div class="qcard">
            <div class="qfold">
              <div class="mgrid">
                {#each skRows(4) as c (c)}
                  <div class="mcard">
                    <div class="mhead">
                      <i class="phx-sk" style="width:56px"></i>
                      <i class="phx-sk slim" style="width:34px"></i>
                    </div>
                    <i class="phx-sk mbar-sk"></i>
                    <div class="mrow"><i class="phx-sk slim" style="width:26px"></i><i class="phx-sk step-sk"></i></div>
                    <div class="mrow"><i class="phx-sk slim" style="width:26px"></i><i class="phx-sk step-sk"></i></div>
                  </div>
                {/each}
              </div>
            </div>
          </div>
        </section>
        <section class="qgroup">
          <div class="ghead">
            <i class="phx-sk slim" style="width:44px"></i>
            <i class="phx-sk gc-sk"></i>
            <i class="phx-sk chev-sk"></i>
          </div>
          <div class="qcard">
            <div class="qfold">
              <div class="mgrid g2">
                {#each skRows(2) as c (c)}
                  <div class="mcard">
                    <div class="mhead">
                      <i class="phx-sk" style="width:62px"></i>
                      <i class="phx-sk slim" style="width:34px"></i>
                    </div>
                    <i class="phx-sk mbar-sk"></i>
                    <div class="mrow"><i class="phx-sk slim" style="width:26px"></i><i class="phx-sk step-sk"></i></div>
                    <div class="mrow"><i class="phx-sk slim" style="width:26px"></i><i class="phx-sk step-sk"></i></div>
                  </div>
                {/each}
              </div>
            </div>
          </div>
        </section>
      </div>
    </div>

    {#if loaded}
    <div class="toolbar phx-fade-in">
      <PhxSegmented
        bind:value={seg}
        ariaLabel={t('health.seg.aria')}
        options={[
          { value: 'pmc', label: 'PMC' },
          { value: 'scav', label: 'SCAV' }
        ]}
      />
    </div>

    <div class="scroll phx-fade-in">
      {#each GROUPS as g (g.key)}
        <section class="qgroup" class:folded={folded[g.key]}>
          <button class="ghead" type="button" onclick={() => toggleFold(g.key)}>
            <span class="gtitle">{t(g.title)}</span>
            <span class="gcount">{g.rows.length}</span>
            <span class="gchev"><PhxIcon markup={ICON.chev} /></span>
          </button>
          <div class="qcard">
            <div class="qfold">
            <div class="mgrid" class:g2={g.cols === 2} style={`--cols:${g.cols}`}>
              {#each g.rows as row (row.k)}
                {@const v = sideOf()[row.k]}
                <div class="mcard">
                  <div class="mhead">
                    <span class="mname">{t(row.name)}</span>
                    <span class="mkey">{row.en}</span>
                  </div>
                  <div class="mbar"><i style={`width:${pctOf(v)}%`}></i></div>
                  <div class="mrow">
                    <span class="mlabel">{t('health.row.cur')}</span>
                    <div class="stepper">
                      <button type="button" disabled={refreshing} aria-label={t('health.aria.dec', { name: t(row.name) })} onclick={() => stepMetric(v, 'current', -1)}>−</button>
                      <input
                        class="val"
                        type="number"
                        min="0"
                        disabled={refreshing}
                        value={v.current}
                        aria-label={t('health.aria.cur', { name: t(row.name) })}
                        oninput={(e) => inputMetric(v, 'current', e)}
                        onblur={(e) => blurMetric(v, 'current', e)}
                      />
                      <button type="button" disabled={refreshing} aria-label={t('health.aria.inc', { name: t(row.name) })} onclick={() => stepMetric(v, 'current', 1)}>+</button>
                    </div>
                  </div>
                  <div class="mrow" class:dim={v.current >= v.maximum}>
                    <span class="mlabel">{t('health.row.max')}</span>
                    <div class="stepper">
                      <button type="button" disabled={refreshing} aria-label={t('health.aria.decMax', { name: t(row.name) })} onclick={() => stepMetric(v, 'maximum', -1)}>−</button>
                      <input
                        class="val"
                        type="number"
                        min="0"
                        disabled={refreshing}
                        value={v.maximum}
                        aria-label={t('health.aria.max', { name: t(row.name) })}
                        oninput={(e) => inputMetric(v, 'maximum', e)}
                        onblur={(e) => blurMetric(v, 'maximum', e)}
                      />
                      <button type="button" disabled={refreshing} aria-label={t('health.aria.incMax', { name: t(row.name) })} onclick={() => stepMetric(v, 'maximum', 1)}>+</button>
                    </div>
                  </div>
                </div>
              {/each}
            </div>
            </div>
          </div>
        </section>
      {/each}
    </div>
  {:else}
    <div class="empty">{t('health.empty.noprofile')}</div>
  {/if}
  </div>
</div>

<style>
  /* ---- 公共（与 quests / skills 页同源） ---- */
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
  }
  .head-meta {
    margin-top: 6px;
    font-size: 13px;
    color: var(--phx-text-2);
  }
  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-bottom: 2px;
  }
  .btn {
    height: 32px;
    padding: 0 15px;
    border: none;
    border-radius: var(--phx-r-btn);
    font-size: 13px;
    font-weight: 600;
    font-family: inherit;
    cursor: pointer;
  }
  .btn.primary {
    background: var(--phx-accent);
    color: var(--phx-on-accent);
  }
  .btn.primary:not(:disabled):hover {
    filter: brightness(1.12);
  }
  .btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 24px 104px;
  }
  .empty {
    margin-top: 18px;
    padding: 60px 0;
    text-align: center;
    font-size: 13px;
    color: var(--phx-text-3);
  }

  /* ---- 加载骨架屏缓冲 ---- */
  /* 页级定位包装层：包住常驻骨架层与内容，骨架 absolute 覆盖时避开页头 */
  .body {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /* 骨架内复用真实布局 class（自带边距），仅覆写控件形状 */
  .boot .seg-sk {
    width: 64px;
    height: 30px;
    border-radius: 8px;
  }

  .boot .gc-sk {
    width: 24px;
    height: 16px;
    border-radius: 8px;
  }

  .boot .chev-sk {
    width: 12px;
    height: 12px;
    border-radius: 3px;
    margin-left: auto;
  }

  .boot .mbar-sk {
    height: 4px;
    border-radius: 2px;
    margin: 11px 0 13px;
  }

  .boot .step-sk {
    width: 94px;
    height: 28px;
    border-radius: 8px;
  }

  /* ---- 工具行：阵营分段 ---- */
  .toolbar {
    margin: 12px 24px 0;
    display: flex;
    align-items: center;
    gap: 10px;
  }

  /* ---- 分组（iOS grouped list：组头在卡外，卡内指标网格） ---- */
  .qgroup {
    margin-top: 16px;
  }
  .ghead {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 0 2px 8px;
    border: none;
    background: transparent;
    font-family: inherit;
    text-align: left;
    cursor: pointer;
    user-select: none;
  }
  .gtitle {
    font-size: 13px;
    font-weight: 600;
    color: var(--phx-text-2);
    letter-spacing: 0.02em;
  }
  .gcount {
    font-family: var(--phx-font-mono);
    font-size: 11px;
    color: var(--phx-text-3);
    background: var(--phx-fill-tertiary);
    border-radius: 8px;
    padding: 1px 7px;
  }
  .gchev {
    width: 12px;
    height: 12px;
    color: var(--phx-text-3);
    margin-left: auto;
    display: flex;
    transition: transform var(--phx-dur-fast) var(--phx-ease-out);
  }
  .gchev :global(svg) {
    width: 12px;
    height: 12px;
  }
  .qgroup.folded .gchev {
    transform: rotate(-90deg);
  }
  .qcard {
    background: var(--phx-surface);
    border-radius: var(--phx-r-card);
    overflow: hidden;
    /* 展开收起高度过渡：单行 grid 1fr↔0fr（感官层基线档位） */
    display: grid;
    grid-template-rows: 1fr;
    transition: grid-template-rows var(--phx-dur-norm) var(--phx-ease-emphasized);
  }
  .qgroup.folded .qcard {
    grid-template-rows: 0fr;
  }
  /* 收起动画结束后再移出可聚焦范围；展开瞬间恢复 */
  .qfold {
    min-height: 0;
    overflow: hidden;
    transition: visibility 0s var(--phx-dur-norm);
  }
  .qgroup.folded .qfold {
    visibility: hidden;
  }
  .qgroup:not(.folded) .qfold {
    visibility: visible;
    transition: visibility 0s;
  }

  /* ---- 指标卡：部位名 + 当前/上限比例条（提案）+ 当前/上限双步进 ---- */
  .mgrid {
    display: grid;
    grid-template-columns: repeat(var(--cols, 4), 1fr);
    gap: 10px;
    padding: 12px;
  }
  .mgrid.g2 {
    grid-template-columns: repeat(2, 1fr);
  }
  .mcard {
    background: var(--phx-surface-2);
    border-radius: 9px;
    padding: 12px 14px;
  }
  .mhead {
    display: flex;
    align-items: baseline;
    gap: 7px;
    min-width: 0;
  }
  .mname {
    font-size: 14px;
    font-weight: 600;
    color: var(--phx-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .mkey {
    font-size: 11px;
    color: var(--phx-text-3);
    font-family: var(--phx-font-mono);
    white-space: nowrap;
  }
  .mbar {
    height: 4px;
    border-radius: 2px;
    background: var(--phx-fill-quaternary);
    margin: 11px 0 13px;
    overflow: hidden;
  }
  .mbar i {
    display: block;
    height: 100%;
    border-radius: 2px;
    background: var(--phx-accent);
    transition: width var(--phx-dur-norm) var(--phx-ease-out);
  }
  .mrow {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .mrow + .mrow {
    margin-top: 7px;
  }
  .mlabel {
    font-size: 11px;
    color: var(--phx-text-2);
    width: 26px;
    flex: none;
  }
  .mrow.dim .mlabel,
  .mrow.dim .stepper .val {
    color: var(--phx-text-3);
  }
  .stepper {
    display: flex;
    align-items: center;
    height: 28px;
    flex: none;
    border-radius: 8px;
    background: var(--phx-fill-tertiary);
    overflow: hidden;
  }
  .stepper button {
    width: 28px;
    height: 100%;
    border: none;
    background: transparent;
    color: var(--phx-accent);
    font-size: 16px;
    font-weight: 600;
    cursor: pointer;
    padding: 0;
    transition:
      background 0.12s,
      transform var(--phx-dur-fast) var(--phx-ease-out);
  }
  .stepper button:hover {
    background: var(--phx-fill-quaternary);
  }
  /* 参考编辑器口径：可直接键入的数字框（稿图 ±1 步进器为示意，此处输入框嵌步进中段） */
  .stepper .val {
    width: 46px;
    min-width: 0;
    border: none;
    outline: none;
    background: transparent;
    text-align: center;
    font-family: var(--phx-font-mono);
    font-size: 12px;
    color: var(--phx-text);
    -moz-appearance: textfield;
    appearance: textfield;
  }
  .stepper .val::-webkit-outer-spin-button,
  .stepper .val::-webkit-inner-spin-button {
    -webkit-appearance: none;
    margin: 0;
  }
</style>
