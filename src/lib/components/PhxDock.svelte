<script lang="ts">
  import { page } from '$app/state'
  import { resolve } from '$app/paths'
  import { t } from '$lib/i18n/i18n.svelte'
  import { playSound } from '$lib/sound'
  import { NAV, navIndex } from '$lib/nav'
  import {
    clampNavScroll,
    measureNavScroll,
    navRevealDelta,
    navScrollTarget,
  } from '$lib/navScroll'

  /** 当前激活项序号（与 NAV 顺序一一对应，角色域 / 仓库域子页已归并）；-1 = 未命中 */
  const onIdx = $derived(navIndex(page.url.pathname))

  let wrap = $state<HTMLElement>()
  let viewport = $state<HTMLDivElement>()
  let track = $state<HTMLDivElement>()
  let links: HTMLAnchorElement[] = []
  /** 滑块几何：null = 未完成首测（不渲染，插入即终态，路由首屏无从 0 滑入的跳变） */
  let ind = $state<{ left: number; width: number } | null>(null)
  /** 视口是否有可滚动余量：箭头常驻，只有溢出时才可用（装得下时置灰、不响应）。 */
  let overflowing = $state(false)
  let atStart = $state(true)
  let atEnd = $state(true)
  /** 视口一次最多容纳的完整入口数；超过后 dock 宽度锁定为前 12 项的实测宽度 */
  const VISIBLE_CAPACITY = 12
  /** 按当前语种前 12 项的实测宽度算出的 dock 上限；入口不超过 12 个时为 null（自然宽度） */
  let capWidth = $state<number | null>(null)

  function measure(): void {
    const el = onIdx >= 0 ? links[onIdx] : undefined
    if (!el) {
      ind = null
      return
    }
    ind = { left: el.offsetLeft, width: el.offsetWidth }
  }

  /** 读取滚动位置与可滚动余量；滚动事件只更新边界按钮可用态，不重排滑块。 */
  function readViewport(): void {
    if (!viewport) return
    const m = measureNavScroll(viewport.scrollLeft, viewport.clientWidth, viewport.scrollWidth)
    overflowing = m.overflowing
    atStart = m.atStart
    atEnd = m.atEnd
  }

  /** 量出前 12 个入口的真实占位（含长标签撑出的宽度），把 dock 限制在「恰好装下 12 项」。
      不能只靠一个固定像素上限：短标签语种会在上限内露出第 13 项，而长标签语种又装不下第 12 项。 */
  function measureCapacity(): void {
    const host = wrap
    const v = viewport
    const tr = track
    if (!host || !v || !tr || NAV.length <= VISIBLE_CAPACITY) {
      capWidth = null
      return
    }
    const shown = links.slice(0, VISIBLE_CAPACITY)
    if (shown.length < VISIBLE_CAPACITY) return
    const overhead = host.clientWidth - v.clientWidth
    if (overhead <= 0) return
    const gap = Number.parseFloat(getComputedStyle(tr).columnGap) || 0
    const items = shown.reduce((sum, el) => sum + el.getBoundingClientRect().width, 0)
    capWidth = Math.ceil(overhead + items + gap * (shown.length - 1))
  }

  // 激活项变化（路由切换）时重测定位（measure 内同步读取自动追踪）
  $effect(() => {
    measure()
  })

  // 激活项因切页或语言切换落到视口外时，将它带进来（自动定位不做动画，避免首屏跳动）
  $effect(() => {
    const idx = onIdx
    if (!overflowing || idx < 0) return
    const v = viewport
    const el = links[idx]
    if (!v || !el) return
    const delta = navRevealDelta(el.offsetLeft, el.offsetWidth, v.scrollLeft, v.clientWidth)
    if (Math.abs(delta) < 0.5) return
    v.scrollTo({
      left: clampNavScroll(v.scrollLeft + delta, v.clientWidth, v.scrollWidth),
      behavior: 'auto',
    })
  })

  // 窗口、dock、轨道任一尺寸变化（含语言换长标签、出现箭头挤占空间）都重测溢出与滑块
  $effect(() => {
    const host = wrap
    const v = viewport
    const tr = track
    if (!host || !v || !tr) return
    const sync = (): void => {
      measureCapacity()
      readViewport()
      measure()
    }
    const ro = new ResizeObserver(sync)
    ro.observe(host)
    ro.observe(v)
    ro.observe(tr)
    sync()
    return () => ro.disconnect()
  })

  /** 左右箭头：每次推进约七成视口，平滑滚动；系统要求减少动态效果时直接到位。 */
  function nudge(direction: -1 | 1): void {
    const v = viewport
    if (!v || !overflowing) return
    const left = navScrollTarget(v.scrollLeft, direction, v.clientWidth, v.scrollWidth)
    if (Math.abs(left - v.scrollLeft) < 0.5) return
    const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false
    v.scrollTo({ left, behavior: reduce ? 'auto' : 'smooth' })
  }

  /** dock 切页音效：仅路由真正变化时响（感官层基线 §一映射表 nav 语义） */
  function go(target: string): void {
    if (page.url.pathname !== target) playSound('nav')
  }

  /** 鼠标跟随光源（nav 层事件委托）：写入相对坐标供链接 ::after 光斑定位 */
  function spotlight(e: MouseEvent): void {
    const el = (e.target as HTMLElement).closest('a')
    if (!el) return
    const r = el.getBoundingClientRect()
    el.style.setProperty('--mx', `${e.clientX - r.left}px`)
    el.style.setProperty('--my', `${e.clientY - r.top}px`)
  }
</script>

<nav
  class="dock"
  bind:this={wrap}
  style:--nav-cap-width={capWidth === null ? undefined : `${capWidth}px`}
  onmousemove={spotlight}
>
  <div class="dock-logo">P</div>
  <div class="dock-sep"></div>

  <!-- 两侧箭头是导航的常驻控件与视觉边界。导航宽度上限为 12 个入口：
       12 个以内装得下时箭头保留并禁用，第 13 个起（或窗口更窄时）发生横向溢出，由它们驱动视口滚动。 -->
  <button
    type="button"
    class="nav-step"
    aria-label={t('nav.scrollPrev')}
    disabled={!overflowing || atStart}
    onclick={() => nudge(-1)}
  >
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M14.5 6 8.5 12l6 6" />
    </svg>
  </button>

  <div class="nav-viewport" bind:this={viewport} onscroll={readViewport}>
    <div class="nav-track" bind:this={track}>
      {#if ind}
        <div
          class="ind"
          style:transform={`translateX(${ind.left}px)`}
          style:width={`${ind.width}px`}
        ></div>
      {/if}

      {#each NAV as item, i (item.path)}
        <a
          href={resolve(item.path)}
          class:on={navIndex(item.path) === onIdx}
          onclick={() => go(item.path)}
          bind:this={links[i]}
        >
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
            {#each item.icon as d (d)}<path d={d} />{/each}
          </svg>
          <span class="lbl">{t(item.key)}</span>
        </a>
      {/each}
    </div>
  </div>

  <button
    type="button"
    class="nav-step"
    aria-label={t('nav.scrollNext')}
    disabled={!overflowing || atEnd}
    onclick={() => nudge(1)}
  >
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M9.5 6l6 6-6 6" />
    </svg>
  </button>
</nav>

<style>
  .dock {
    /* 导航容量上限 = 12 个入口。入口最小宽度 60px、间隔 2px；
       dock 超过 12 项时由 measureCapacity() 把宽度锁成「当前语种前 12 项的实际宽度（含两侧箭头）」，
       装得下 12 项时保持自然宽度（中文约 848px、俄语约 904px），不再随窗口继续变宽。
       907px 是九语实测 12 项所需的最大宽度（俄语约 904px），仅作首帧与兜底；入口再小会截断长标签。 */
    --nav-slot-min: 60px;
    --nav-slot-gap: 2px;
    --nav-max-width: 907px;
    --nav-cap-width: var(--nav-max-width);
    position: absolute;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    /* 宽度按内容撑开：绝对定位 left:50% 在 shrink-to-fit 时只按「剩余半宽」算可用宽度，
       俄语长标签会把每个条目压窄（标签被 overflow:hidden 从词中截断，真机复现）；
       max-content 让 dock 按内容生长，只有窗口窄到装不下时才退回整宽 + .lbl 省略号降级 */
    width: max-content;
    max-width: min(calc(100% - 32px), var(--nav-cap-width));
    z-index: var(--phx-z-header);
    display: flex;
    align-items: center;
    gap: var(--nav-slot-gap);
    padding: 5px;
    background: var(--phx-glass);
    border-radius: 13px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45), 0 0 0 0.5px var(--phx-sep-strong);
    backdrop-filter: blur(20px);
    -webkit-backdrop-filter: blur(20px);
  }

  .dock-logo {
    width: 30px;
    height: 30px;
    border-radius: 8px;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: center;
    font-family: var(--phx-font-brand);
    font-style: italic;
    font-weight: 700;
    font-size: 17px;
    background: var(--phx-accent);
    color: var(--skin-accent-ink);
  }

  .dock-sep {
    width: 0.5px;
    height: 22px;
    flex: none;
    background: var(--phx-fill-secondary);
    margin: 0 3px;
  }

  /* 未来新增入口只需继续往 NAV 追加；视口只横向滚动，滚动条隐藏而由两侧自绘箭头操作 */
  .nav-viewport {
    flex: 0 1 auto;
    min-width: 0;
    overflow-x: auto;
    overflow-y: hidden;
    border-radius: 9px;
    scrollbar-width: none;
    overscroll-behavior-x: contain;
  }
  .nav-viewport::-webkit-scrollbar {
    display: none;
  }

  .nav-track {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--nav-slot-gap);
    width: max-content;
  }

  .nav-step {
    flex: none;
    width: 26px;
    height: 42px;
    display: grid;
    place-items: center;
    padding: 0;
    border: 0;
    border-radius: 9px;
    background: transparent;
    color: var(--phx-text-2);
    cursor: pointer;
    transition:
      background var(--phx-dur-fast) var(--phx-ease-out),
      color var(--phx-dur-fast) var(--phx-ease-out),
      opacity var(--phx-dur-fast) var(--phx-ease-out);
  }
  .nav-step svg {
    width: 17px;
    height: 17px;
  }
  .nav-step:hover:not(:disabled) {
    background: var(--phx-fill-quaternary);
    color: var(--phx-text);
  }
  .nav-step:active:not(:disabled) {
    background: var(--phx-fill-secondary);
  }
  .nav-step:focus-visible {
    outline: 2px solid var(--phx-accent);
    outline-offset: -2px;
  }
  .nav-step:disabled {
    opacity: 0.24;
    cursor: default;
  }

  @media (prefers-reduced-motion: reduce) {
    .nav-step {
      transition: none;
    }
  }

  .dock a {
    position: relative;
    z-index: 1;
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-width: var(--nav-slot-min);
    /* 左右留白：法/德/俄等长标签相邻时（如 Préréglages / Sauvegardes）不留白会连成一个词 */
    padding: 0 6px;
    height: 42px;
    border-radius: 9px;
    text-decoration: none;
    overflow: hidden;
    transition:
      background var(--phx-dur-fast) var(--phx-ease-out),
      filter var(--phx-dur-fast) var(--phx-ease-out);
  }

  .dock a:active {
    filter: brightness(0.92);
  }

  .dock a svg {
    width: 19px;
    height: 19px;
    color: var(--phx-text-2);
    transition: color var(--phx-dur-fast) var(--phx-ease-out);
  }

  .dock a .lbl {
    font-size: 10px;
    /* 兜底：极窄窗口下 dock 已到 max-content 上限时，标签整词省略而不是从词中被切掉 */
    max-width: 100%;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-weight: 500;
    color: var(--phx-text-2);
    letter-spacing: 0.02em;
    transition:
      color var(--phx-dur-fast) var(--phx-ease-out),
      font-weight var(--phx-dur-fast) var(--phx-ease-out);
  }

  .dock a:hover {
    background: var(--phx-fill-quaternary);
  }

  /* hover 光源（跟随鼠标的光斑，与 PhxSegmented 同款规格）：--mx/--my 由 nav 委托 spotlight 写入 */
  .dock a::after {
    content: '';
    position: absolute;
    inset: 0;
    pointer-events: none;
    border-radius: inherit;
    background: radial-gradient(
      160px circle at var(--mx, 50%) var(--my, 50%),
      rgba(127, 127, 127, 0.10),
      transparent 60%
    );
    opacity: 0;
    transition: opacity var(--phx-dur-norm) var(--phx-ease-out);
  }
  .dock a:hover::after {
    opacity: 1;
  }

  /* 液体滑块：{#if} 插入即终态；仅路由切换时产生过渡（--phx-dur-norm + emphasized，感官层基线档位） */
  .ind {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    border-radius: 9px;
    background: var(--phx-accent);
    box-shadow: 0 0 18px color-mix(in srgb, var(--phx-accent) 20%, transparent);
    pointer-events: none;
    transition:
      transform var(--phx-dur-norm) var(--phx-ease-emphasized),
      width var(--phx-dur-norm) var(--phx-ease-emphasized);
  }

  .dock a.on svg {
    color: var(--skin-accent-ink);
  }

  .dock a.on .lbl {
    color: var(--skin-accent-ink);
    font-weight: 600;
  }
  .dock a.on:hover { background: transparent; }
</style>
