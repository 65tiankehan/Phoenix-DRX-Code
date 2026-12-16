<script lang="ts">
  import '../app.css'
  import { onMount, untrack } from 'svelte'
  import type { Snippet } from 'svelte'
  import { page } from '$app/state'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { listen } from '@tauri-apps/api/event'
  import PhxTitlebar from '$lib/components/PhxTitlebar.svelte'
  import PhxDock from '$lib/components/PhxDock.svelte'
  import ToastHost from '$lib/components/ToastHost.svelte'
  import PhxAnnouncements from '$lib/components/PhxAnnouncements.svelte'
  import PhxCommandPalette from '$lib/components/PhxCommandPalette.svelte'
  import Splash from '$lib/components/Splash.svelte'
  import Onboarding from '$lib/components/Onboarding.svelte'
  import { phxApp, phxAnnouncement, phxUpdate, PHX_UPDATE_EVENT } from '$lib/ipc'
  import type { PhxUpdateStatus } from '$lib/ipc'
  import { phxProfile, phxStash, phxNative } from '$lib/ipc'
  import type { PhxCheckupReport, PhxNativeStatus } from '$lib/ipc'
  import { goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { navIntent } from '$lib/nav'
  import PhxDialog from '$lib/components/PhxDialog.svelte'
  import { seedAnnouncements } from '$lib/announcements.svelte'
  import { initSync } from '$lib/sync.svelte'
  import { markVisit } from '$lib/recent.svelte'
  import { applyMotionClass } from '$lib/motion'
  import { toast } from '$lib/toast.svelte'
  import { t } from '$lib/i18n/i18n.svelte'
  import { initTheme } from '$lib/theme.svelte'

  let { children }: { children: Snippet } = $props()

  const appWindow = getCurrentWindow()

  /** bare 屏（01 服务器选择）全窗独立：无 dock、留白收窄 */
  const bare = $derived(page.route.id === '/server-select')

  /** 托盘面板窗（/tray）：无窗口框架（无标题栏/dock/首启编排），仅渲染页面本体 */
  const isTray = $derived(page.route.id === '/tray')

  /** 更新薄窗（/update-window）：同托盘走极简渲染，无 dock/无 toast 域 */
  const isUpdateWin = $derived(page.route.id === '/update-window')

  /** 薄窗合并判定：托盘面板 + 更新薄窗共用（跳过首启编排与公告拉取） */
  const isThin = $derived(isTray || isUpdateWin)

  /* 最大化联动圆角：.shell.maximized 让 app.css 去圆角规则生效。
     （PhxTitlebar 内另有一份按钮态监听，职责不同，互不干扰） */
  let maximized = $state(false)

  $effect(() => {
    let unlisten: (() => void) | null = null
    let disposed = false

    const sync = (): void => {
      void appWindow.isMaximized().then((v) => {
        maximized = v
      })
    }
    sync()
    void appWindow.onResized(sync).then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })

    return () => {
      disposed = true
      unlisten?.()
    }
  })

  /** 顶栏「常去」记录：导航屏每切一页记一次（非导航屏由 store 自行忽略）。
   * untrack 必须有：markVisit 内部读写同一份 $state，否则本 effect 会把记录状态
   * 也收成依赖，写一次触发一次重跑，形成自激循环（实测整窗变卡）。 */
  $effect(() => {
    const path = page.url.pathname
    if (!bare && !isThin) untrack(() => markVisit(path))
  })

  /** 体检自动提示：打开/切换档案时静默跑一次，只有「会影响游戏」才弹。
   *  不天天骚扰：同一个档案同一份结果只提示一次（记在 localStorage 的 tuple 里），
   *  结果变了（比如改档后又坏了）会重新提示。 */
  let ckAuto = $state<PhxCheckupReport | null>(null)
  let ckBusy = $state(false)
  const CK_KEY = 'phx.checkup.seen'

  /* 原生版本闸门：/home 自己渲染只读概览，其余编辑页在加载前先确认是旧版 4.1。
     5.0 或识别失败时旧页面压根不挂载，避免任何旧读/写命令先跑一轮。 */
  const needsNativeGuard = $derived(!isThin && !bare && page.route.id !== '/home')
  let nativeEpoch = $state(0)
  let nativeStatus = $state<PhxNativeStatus | null>(null)
  /** 原生仓库页自己按版本分流并只挂原生只读层；其余非 legacy 页面仍由此处拦截。 */
  const nativeStashOwnView = $derived(
    page.route.id === '/stash' && nativeStatus?.mode === 'read_only'
  )

  $effect(() => {
    const path = page.url.pathname
    const epoch = nativeEpoch
    if (!needsNativeGuard) return
    let cancelled = false
    nativeStatus = null
    untrack(() => {
      void phxNative
        .status()
        .then((s) => {
          if (!cancelled && epoch === nativeEpoch && path === page.url.pathname) nativeStatus = s
        })
        .catch(() => {
          if (!cancelled && epoch === nativeEpoch && path === page.url.pathname) {
            nativeStatus = {
              mode: 'blocked',
              access: 'blocked',
              versionFamily: null,
              layout: 'unknown',
              reason: 'status_check_failed'
            }
          }
        })
    })
    return () => {
      cancelled = true
    }
  })

  function ckSeenKey(id: string): string {
    return `${CK_KEY}.${id}`
  }

  async function autoCheckup(): Promise<void> {
    if (ckBusy || ckAuto) return
    // 服务器选择页不弹：那里同时还有公告面板自动弹出，两个 Portal 层一叠，
    // 用户会把它当成「进不去也关不掉」的那种弹窗（2026-12-06 社区反馈）。
    if (isThin || bare) return
    ckBusy = true
    try {
      const status = await phxNative.status()
      if (status.mode !== 'legacy') return
      const id = await phxProfile.current()
      if (!id) return
      const rep = await phxStash.checkup(id)
      if (rep.errors <= 0) return
      const tuple = `${rep.errors}:${rep.warns}`
      try {
        if (localStorage.getItem(ckSeenKey(id)) === tuple) return
      } catch {
        /* 隐私模式读不到就照常提示 */
      }
      ckAuto = rep
    } catch {
      /* 体检失败不打扰用户：设置页里还能手动跑 */
    } finally {
      ckBusy = false
    }
  }

  function ckLater(): void {
    const rep = ckAuto
    ckAuto = null
    if (!rep) return
    void phxProfile.current().then((id) => {
      if (!id) return
      try {
        localStorage.setItem(ckSeenKey(id), `${rep.errors}:${rep.warns}`)
      } catch {
        /* 记不住就下次再提示 */
      }
    })
  }

  /** 上千的条数只报量级：把 7037 这个数字直接甩给玩家，只会让人以为档废了 */
  function ckNum(n: number): string {
    if (n < 1000) return String(n)
    return `≈${(Math.round(n / 100) * 100).toLocaleString('en-US')}`
  }

  function ckGoReport(): void {
    ckAuto = null
    navIntent.checkup = true
    void goto(resolve('/settings'))
  }

  /** 首启编排：Splash（首启 full ~2.9s / 回访 short ~1.5s）→ 引导页（仅首次） */
  let splashMode = $state<'' | 'full' | 'short'>('')
  let onboardVisible = $state(false)

  /* 主窗更新状态监听（薄窗不需要；unlisten 由 cleanup 兜底） */
  let unlistenUpdate: (() => void) | null = null

  onMount(() => {
    applyMotionClass() // 感官层基线：启动即挂减少动效偏好（托盘窗也要）
    initTheme() // 主题三档（视觉基线 §三）：薄窗也要，否则托盘面板在浅色下还是暗的
    if (isThin) return // 薄窗（托盘面板/更新窗）：不参与首启编排
    void phxApp.flags().then((flags) => {
      splashMode = flags.splashSeen ? 'short' : 'full'
      onboardVisible = !flags.onboarded
    })
    // 公告：启动拉取（三镜像/缓存回退/急停均在 Rust 侧），结果进公告面板（含未读自动弹出一次）
    void phxAnnouncement.fetch().then((payload) => {
      seedAnnouncements(payload.announcements, payload.source)
    })
    // GitHub 云同步：钩子注册 + 事件监听 + 会话首拉（登录态才 pull）
    void initSync()
    // 更新下载完成：全局 toast 提供立即重启（装包在 Rust 侧，退出后跑安装器）。
    // available 态不在此处理——Rust 侧检查到即自动开薄窗。
    let prevPhase = ''
    void listen<PhxUpdateStatus>(PHX_UPDATE_EVENT, (e) => {
      const s = e.payload
      if (s.phase === 'downloaded' && prevPhase !== 'downloaded') {
        toast.announce(t('update.readyToast', { version: s.version }), {
          label: t('update.restartNow'),
          url: '',
          onClick: () => {
            void phxUpdate.install().catch(() => {})
          }
        })
      }
      prevPhase = s.phase
    }).then((fn) => {
      unlistenUpdate = fn
    })
    // 体检自动入口：等用户真进了编辑器的某一屏再跑（服务器选择页上不弹）
    let unlistenSwitch: (() => void) | null = null
    void listen('tray:profile-switched', () => {
      ckAuto = null
      nativeEpoch += 1
      void autoCheckup()
    }).then((fn) => {
      unlistenSwitch = fn
    })
    return () => {
      unlistenUpdate?.()
      unlistenSwitch?.()
    }
  })

  /** 进到编辑器任意一屏之后补跑体检（选完档那一刻 autoCheckup 会被 bare 挡回来） */
  $effect(() => {
    const path = page.url.pathname
    if (!path || isThin || bare) return
    untrack(() => void autoCheckup())
  })

  async function splashDone(): Promise<void> {
    splashMode = ''
    await phxApp.markSplashSeen()
  }

  async function onboardDone(): Promise<void> {
    onboardVisible = false
    await phxApp.markOnboarded()
  }
</script>

{#if isThin}
  <!-- 薄窗（托盘面板/更新窗）：无窗口框架，仅渲染页面本体 -->
  {@render children()}
{:else}
  <div class="shell" class:maximized>
    <PhxTitlebar />
    {#key page.url.pathname}
      <main class="main" class:bare>
        {#if needsNativeGuard && nativeStatus?.mode !== 'legacy' && !nativeStashOwnView}
          <div class="native-gate" aria-live="polite">
            {#if nativeStatus === null}
              <div class="ng-card">
                <span class="ng-badge">{t('native.checking')}</span>
              </div>
            {:else}
              <div class="ng-card">
                <span class="ng-badge" class:ro={nativeStatus.mode === 'read_only'}>
                  {nativeStatus.mode === 'read_only' ? t('native.badge.readonly') : t('native.badge.closed')}
                </span>
                <h1>
                  {nativeStatus.mode === 'read_only'
                    ? t('native.gate.readOnlyTitle')
                    : nativeStatus.mode === 'empty'
                      ? t('native.gate.emptyTitle')
                      : t('native.gate.blockedTitle')}
                </h1>
                <p>
                  {nativeStatus.mode === 'read_only'
                    ? t('native.gate.readOnlyBody')
                    : nativeStatus.mode === 'empty'
                      ? t('native.gate.emptyBody')
                      : t('native.gate.blockedBody')}
                </p>
                <button type="button" class="ng-btn" onclick={() => void goto(resolve('/home'))}>
                  {t('native.gate.home')}
                </button>
              </div>
            {/if}
          </div>
        {:else}
          {@render children()}
        {/if}
      </main>
    {/key}
    {#if !bare}
      <PhxDock />
    {/if}
    <ToastHost />
    <PhxAnnouncements />
    <PhxCommandPalette />
    <!-- 体检自动提示：只在「会影响游戏」时出现，同一个结果只提示一次 -->
    {#if ckAuto}
      <PhxDialog
        open={true}
        heading={t('checkup.auto.title')}
        text={t('checkup.auto.text', { n: ckNum(ckAuto.errors), m: ckNum(ckAuto.warns) })}
        confirmText={t('checkup.auto.view')}
        cancelText={t('checkup.auto.later')}
        onconfirm={ckGoReport}
        oncancel={ckLater}
      />
    {/if}
    {#if splashMode}
      <Splash short={splashMode === 'short'} onDone={() => void splashDone()} />
    {:else if onboardVisible}
      <Onboarding onDone={() => void onboardDone()} />
    {/if}
  </div>
{/if}

<style>
  .shell {
    position: relative;
    display: flex;
    height: 100vh;
    background: var(--phx-win-bg);
    color: var(--phx-text);
    /* 透明窗口的视觉圆角由前端提供（Rust 侧 DWM 为系统级补充） */
    border-radius: var(--phx-r-win);
    overflow: hidden;
  }

  /* 最大化时窗口铺满屏幕，圆角归零（.sp/.ob 的联动在 app.css） */
  .shell.maximized {
    border-radius: 0;
  }

  /* main 直达窗口底：内容从悬浮 dock 底下穿过（通透布局，参考 Nowbar 式）。
     顶部让位随标题栏 44px（2026-10-22）；dock 避让留白由各页 .scroll 的
     padding-bottom 承担（104px = dock 76px 占位 + 28px 呼吸） */
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    padding: 44px 0 0;
    /* 页面入场：随 {#key} 每次导航重放（感官层基线 §二）；backwards 防动画结束后
       保留恒等矩阵劫持 fixed 包含块（PhxDropdown 滚动错位实坑），终态=基态无需前向填充 */
    animation: phx-page-enter var(--phx-dur-norm) var(--phx-ease-out) backwards;
  }

  /* 入场只动 opacity + translateY；reduced-motion 双通道降级为静态 */
  @keyframes phx-page-enter {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  /* bare 屏（01 稿图 .content padding 原值 +4 随标题栏 44px） */
  .main.bare {
    padding: 54px 0 26px;
  }

  .native-gate {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px 24px 80px;
    overflow: auto;
  }
  .ng-card {
    width: min(480px, 100%);
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 12px;
    padding: 28px 30px;
    border-radius: var(--phx-r-card);
    background: var(--phx-surface-2);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .ng-badge {
    display: inline-flex;
    align-items: center;
    padding: 3px 9px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    color: var(--phx-orange);
    background: var(--phx-orange-dim);
  }
  .ng-badge.ro {
    color: var(--phx-green);
    background: var(--phx-green-dim);
  }
  .ng-card h1 {
    margin: 0;
    font-size: 24px;
    line-height: 1.25;
    font-weight: 700;
    letter-spacing: -0.2px;
    color: var(--phx-text);
  }
  .ng-card p {
    margin: 0;
    font-size: 14px;
    line-height: 1.65;
    color: var(--phx-text-2);
  }
  .ng-btn {
    height: 32px;
    margin-top: 4px;
    padding: 0 15px;
    border: none;
    border-radius: var(--phx-r-btn);
    background: var(--phx-accent);
    color: var(--phx-on-accent);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
    transition: filter var(--phx-dur-fast) var(--phx-ease-out);
  }
  .ng-btn:hover {
    filter: brightness(1.12);
  }
</style>
