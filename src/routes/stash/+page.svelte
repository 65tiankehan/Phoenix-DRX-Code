<script lang="ts">
  /**
   * /stash 只做版本分流，旧仓库实现仅在确认 legacy 后才挂载。
   * 旧页一挂载就读写 legacy 命令，不能先挂载再用 CSS 隐藏。
   */
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { phxNative, phxProfile, type PhxNativeStatus } from '$lib/ipc'
  import { t } from '$lib/i18n/i18n.svelte'
  import PhxNativeWarehouse from '$lib/components/PhxNativeWarehouse.svelte'
  import StashLegacyView from './StashLegacyView.svelte'

  let status = $state<PhxNativeStatus | null>(null)
  let profileId = $state('')
  let failed = $state(false)
  let epoch = 0
  let seq = 0

  async function resolveVersion(): Promise<void> {
    const mine = ++seq
    const myEpoch = epoch
    failed = false
    try {
      const next = await phxNative.status()
      if (mine !== seq || myEpoch !== epoch) return
      if (next.mode === 'read_only') {
        const id = await phxProfile.current()
        if (mine !== seq || myEpoch !== epoch) return
        status = next
        profileId = id ?? ''
        return
      }
      profileId = ''
      status = next
    } catch {
      if (mine !== seq || myEpoch !== epoch) return
      status = null
      failed = true
    }
  }

  onMount(() => {
    let disposed = false
    let unlisten: (() => void) | null = null
    void resolveVersion()
    void listen('tray:profile-switched', () => {
      epoch += 1
      void resolveVersion()
    }).then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })
    return () => {
      disposed = true
      epoch += 1
      seq += 1
      unlisten?.()
    }
  })
</script>

{#if status?.mode === 'legacy'}
  <StashLegacyView />
{:else if status?.mode === 'read_only'}
  {#if profileId}
    <PhxNativeWarehouse {profileId} />
  {:else}
    <div class="warehouse-gate" aria-live="polite">
      <div class="wg-card">
        <span class="wg-badge">{t('native.gate.emptyTitle')}</span>
        <p>{t('native.gate.emptyBody')}</p>
        <button type="button" onclick={() => void goto(resolve('/server-select'))}>{t('native.gate.home')}</button>
      </div>
    </div>
  {/if}
{:else if failed}
  <div class="warehouse-gate" aria-live="polite">
    <div class="wg-card">
      <span class="wg-badge closed">{t('native.gate.blockedTitle')}</span>
      <p>{t('native.gate.blockedBody')}</p>
      <button type="button" onclick={() => void resolveVersion()}>{t('native.warehouse.retry')}</button>
    </div>
  </div>
{:else if status}
  <div class="warehouse-gate" aria-live="polite">
    <div class="wg-card">
      <span class="wg-badge closed">{status.mode === 'empty' ? t('native.gate.emptyTitle') : t('native.gate.blockedTitle')}</span>
      <p>{status.mode === 'empty' ? t('native.gate.emptyBody') : t('native.gate.blockedBody')}</p>
      <button type="button" onclick={() => void goto(resolve('/home'))}>{t('native.gate.home')}</button>
    </div>
  </div>
{:else}
  <div class="warehouse-gate" aria-live="polite">
    <div class="wg-card"><span class="wg-badge">{t('native.checking')}</span></div>
  </div>
{/if}

<style>
  .warehouse-gate {
    min-height: 100%;
    display: grid;
    place-items: center;
    padding: 96px 32px 120px;
    color: var(--phx-text);
  }
  .wg-card {
    width: min(520px, 100%);
    padding: 26px;
    border: 1px solid var(--phx-sep-strong);
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    text-align: center;
  }
  .wg-badge {
    color: var(--phx-accent);
    font-size: 12px;
    font-weight: 700;
  }
  .wg-badge.closed { color: var(--phx-warn); }
  p { margin: 12px 0 18px; color: var(--phx-text-dim); line-height: 1.7; }
  button {
    border: 0;
    border-radius: var(--phx-r-btn);
    padding: 10px 18px;
    color: var(--phx-on-accent);
    background: var(--phx-accent);
    font: inherit;
    cursor: pointer;
  }
</style>
