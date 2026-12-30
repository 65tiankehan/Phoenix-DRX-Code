<script lang="ts">
  import '../app.css'
  import '$lib/archive-theme.css'
  import '$lib/global-skin.css'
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
  import { phxProfile, phxStash } from '$lib/ipc'
  import type { PhxCheckupReport } from '$lib/ipc'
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

  /** 首页 / 角色：暖色氛围底从页面延伸到标题栏后方，壳层与页面不再分成上下两块。 */
  const home = $derived(page.route.id === '/home' || page.route.id === '/character')
  /** 转生 / 跳蚤：同样的全窗氛围底，各页沿用自身专属色调。 */
  const prestige = $derived(page.route.id === '/prestige')
  const flea = $derived(page.route.id === '/flea')
  const mapUnlock = $derived(page.route.id === '/map-unlock')
  /** 档案主题：关系、基地、装备、回溯、身份、设定与说明共用同一套沉浸表面。 */
  const archive = $derived(['/traders', '/hideout', '/presets', '/backup', '/account', '/settings', '/about'].includes(page.route.id ?? ''))
  const archTraders = $derived(page.route.id === '/traders')
  const archHideout = $derived(page.route.id === '/hideout')
  const archPresets = $derived(page.route.id === '/presets')
  const archBackup = $derived(page.route.id === '/backup')
  const archAccount = $derived(page.route.id === '/account')
  const archSettings = $derived(page.route.id === '/settings')
  const archAbout = $derived(page.route.id === '/about')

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
    void listen('tray:profile-switched', () => void autoCheckup()).then((fn) => {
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
  <div class="shell" class:maximized class:home class:prestige class:flea class:mapUnlock class:archive class:archTraders class:archHideout class:archPresets class:archBackup class:archAccount class:archSettings class:archAbout>
    <PhxTitlebar />
    {#key page.url.pathname}
      <main class="main" class:bare>
        {@render children()}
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

  /* 首页沉浸壳：渐变与点阵铺满整窗，透明标题栏和主内容共用同一张底。 */
  .shell.home {
    background:
      radial-gradient(820px 460px at 92% -12%, color-mix(in srgb, var(--phx-orange) 17%, transparent), transparent 70%),
      radial-gradient(680px 420px at -6% 112%, color-mix(in srgb, var(--phx-warn) 10%, transparent), transparent 72%),
      linear-gradient(138deg, color-mix(in srgb, var(--phx-surface) 92%, var(--phx-orange) 8%) 0%, var(--phx-win-bg) 50%, color-mix(in srgb, var(--phx-win-bg) 94%, var(--phx-orange) 6%) 100%);
  }

  .shell.home::before {
    content: '';
    position: absolute;
    inset: 0;
    z-index: 0;
    pointer-events: none;
    opacity: 0.36;
    background-image: radial-gradient(color-mix(in srgb, var(--phx-text) 20%, transparent) 0.7px, transparent 0.8px);
    background-size: 22px 22px;
    -webkit-mask-image: linear-gradient(128deg, var(--phx-win-bg) 0, transparent 32%, transparent 68%, var(--phx-win-bg));
    mask-image: linear-gradient(128deg, var(--phx-win-bg) 0, transparent 32%, transparent 68%, var(--phx-win-bg));
  }

  .shell.home .main {
    position: relative;
    z-index: 1;
  }

  /* 转生 / 跳蚤：页面自己的 .ambient 铺到整窗，内容仍从 44px 标题栏以下开始。 */
  .shell.prestige .main,
  .shell.flea .main,
  .shell.mapUnlock .main {
    padding-top: 0;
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
</style>
