<script lang="ts">
  import { onDestroy, tick } from 'svelte'
  import type { Snippet } from 'svelte'

  let {
    label,
    placement = 'top',
    children
  }: {
    /** 提示文字 */
    label: string
    /** 出现位置 */
    placement?: 'top' | 'bottom'
    children: Snippet
  } = $props()

  let show = $state(false)
  let timer: number | undefined
  let wrapEl: HTMLSpanElement | undefined
  let bubbleEl = $state<HTMLSpanElement | undefined>(undefined)

  // 提示层挂到 body 后按视口 fixed 定位：留在行内 absolute 会被卡片 overflow:hidden 和滚动容器裁掉，
  // 也不能留在带恒等 transform 的入场动画祖先里（fixed 会被那个祖先当成包含块）。
  $effect(() => {
    if (!show) return
    void tick().then(place)
    window.addEventListener('scroll', place, true)
    window.addEventListener('resize', place)
    return () => {
      window.removeEventListener('scroll', place, true)
      window.removeEventListener('resize', place)
    }
  })

  onDestroy(() => window.clearTimeout(timer))

  function place(): void {
    if (!wrapEl || !bubbleEl) return
    const r = wrapEl.getBoundingClientRect()
    const w = bubbleEl.offsetWidth
    const h = bubbleEl.offsetHeight
    const gap = 8
    const edge = 8
    let top = placement === 'bottom' ? r.bottom + gap : r.top - gap - h
    // 贴边时优先翻到还有空间的一侧；两侧都放不下才夹在视口内。
    if (top < edge && r.bottom + gap + h <= window.innerHeight - edge) top = r.bottom + gap
    else if (top + h > window.innerHeight - edge && r.top - gap - h >= edge) top = r.top - gap - h
    top = Math.max(edge, Math.min(top, window.innerHeight - edge - h))
    const left = Math.max(edge, Math.min(r.left + r.width / 2 - w / 2, window.innerWidth - edge - w))
    bubbleEl.style.left = `${left}px`
    bubbleEl.style.top = `${top}px`
  }

  function portal(node: HTMLElement): { destroy: () => void } {
    document.body.appendChild(node)
    return {
      destroy() {
        node.remove()
      }
    }
  }

  function enter(): void {
    window.clearTimeout(timer)
    timer = window.setTimeout(() => {
      show = true
    }, 300)
  }

  function leave(): void {
    window.clearTimeout(timer)
    timer = undefined
    show = false
  }
</script>

<span
  class="tipwrap"
  bind:this={wrapEl}
  role="presentation"
  onmouseenter={enter}
  onmouseleave={leave}
  onfocusin={enter}
  onfocusout={leave}
>
  {@render children()}
  {#if show}
    <span bind:this={bubbleEl} use:portal class="tipbubble {placement}" role="tooltip">{label}</span>
  {/if}
</span>

<style>
  .tipwrap {
    position: relative;
    display: inline-flex;
  }
  /* 暗底 + 渐变描边（视觉基线 §一 悬停提示行），延迟 300ms 出现 */
  .tipbubble {
    position: fixed;
    top: 0;
    left: 0;
    padding: 5px 10px;
    border-radius: 8px;
    font-size: 12px;
    line-height: 1.4;
    color: var(--phx-text);
    white-space: nowrap;
    pointer-events: none;
    z-index: calc(var(--phx-z-modal) + 1);
    border: 1px solid transparent;
    background:
      linear-gradient(var(--phx-surface-2), var(--phx-surface-2)) padding-box,
      linear-gradient(135deg, rgba(127, 127, 127, 0.30), rgba(127, 127, 127, 0.10)) border-box;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
    animation: tip-in var(--phx-dur-fast) var(--phx-ease-out);
  }
  @keyframes tip-in {
    from {
      opacity: 0;
      transform: translateY(2px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }
</style>
