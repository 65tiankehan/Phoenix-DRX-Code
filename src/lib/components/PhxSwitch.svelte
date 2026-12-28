<script lang="ts">
  import { playSound } from '$lib/sound'

  let {
    checked = $bindable(false),
    label = '',
    disabled = false,
    size = 'md',
    onchange
  }: {
    /** 开关状态 */
    checked?: boolean
    /** 无障碍名称 */
    label?: string
    disabled?: boolean
    /** 尺寸变体：md=40×24（默认）/ lg=51×31（04 商人屏稿图规格） */
    size?: 'md' | 'lg'
    /** 状态变化回调（bind 场景可不用；受控场景用此接管） */
    onchange?: (v: boolean) => void
  } = $props()

  function toggle(): void {
    if (!disabled) {
      playSound('toggle')
      checked = !checked
      onchange?.(checked)
    }
  }

  function onKeydown(e: KeyboardEvent): void {
    if (disabled) return
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault()
      toggle()
    }
  }
</script>

<div
  class="sw"
  class:on={checked}
  class:disabled
  class:lg={size === 'lg'}
  role="switch"
  aria-checked={checked}
  aria-label={label || undefined}
  aria-disabled={disabled || undefined}
  tabindex={disabled ? -1 : 0}
  onclick={toggle}
  onkeydown={onKeydown}
></div>

<style>
  /* 15 屏稿图原值：40×24 轨道 + 18px 滑块 */
  .sw {
    width: 40px;
    height: 24px;
    border-radius: 12px;
    flex: none;
    cursor: pointer;
    background: var(--phx-switch-off);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
    position: relative;
    transition: background var(--phx-dur-fast);
  }
  .sw::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--skin-fg, var(--phx-on-accent));
    /* 旋钮描边用 token：浅色主题下白球压浅轨道也要有轮廓（2026-12-05 浅色收口） */
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.22), 0 0 0 0.5px var(--phx-sep-strong);
    transition: transform var(--phx-dur-fast);
  }
  .sw.on {
    background: var(--phx-accent);
    box-shadow: none;
  }
  .sw.on::after {
    background: var(--skin-accent-ink, var(--phx-on-accent));
  }
  .sw.on::after {
    transform: translateX(16px);
  }
  /* 三态（视觉基线 §四）：hover 提亮 / active 压暗 / disabled 置灰 */
  .sw:not(.disabled):hover {
    filter: brightness(1.15);
  }
  .sw:not(.disabled):active {
    filter: brightness(0.92);
  }
  .sw.disabled {
    opacity: 0.45;
    cursor: default;
    filter: none;
  }
  /* 04 商人屏稿图原值：51×31 轨道 + 27px 白球（带投影），off 底 fill-tertiary */
  .sw.lg {
    width: 51px;
    height: 31px;
    border-radius: 16px;
    background: var(--phx-switch-off);
    transition: background 0.2s;
  }
  .sw.lg::after {
    top: 2px;
    left: 2px;
    width: 27px;
    height: 27px;
    background: var(--skin-fg, var(--phx-on-accent));
    box-shadow: 0 2px 4px rgba(0, 0, 0, 0.35), 0 0 0 0.5px var(--phx-sep-strong);
    transition: transform 0.2s;
  }
  .sw.lg.on::after {
    background: var(--skin-accent-ink, var(--phx-on-accent));
    transform: translateX(20px);
  }
</style>
