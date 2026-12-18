/**
 * GitHub 账号与云同步全局状态（19 稿图生产实现；主窗消费，薄窗不参与）。
 *
 * 职责（方案 §5/§6）：会话状态、配对码登录流、合并引擎、防回环闸门、防抖节流冷却。
 * Rust 侧只做 Gist IO（ipc.ts phxAuth/phxSync）；合并决策与触发时机全在前端。
 *
 * 同步语义（方案 §5.2）：
 * - soundEnabled / motionEnabled / locale：last-write-wins（本地脏标记判新旧）
 * - readAnnouncements：并集（只增不减，pull 永远可应用）
 * 触发时机（§6.2）：登录成功/应用启动各 pull 一次；变更防抖 1.5s + 距上次推送 ≥15s；
 * 失败后 60s 冷却（自动路径）；手动同步/重试绕过冷却；登出不推只清场。
 */
import { listen } from '@tauri-apps/api/event'
import { openUrl } from '@tauri-apps/plugin-opener'
import { SvelteMap, SvelteSet } from 'svelte/reactivity'
import {
  phxAuth,
  phxSync,
  PHX_AUTH_DEVICE_SUCCESS,
  PHX_AUTH_DEVICE_ERROR,
  PHX_AUTH_SESSION_CHANGED
} from './ipc'
import type { PhxAuthStatus, PhxSyncSettings } from './ipc'
import { isSoundEnabled, onSoundChange, setSoundEnabled } from './sound'
import { isReducedMotion, onMotionChange, setReducedMotion } from './motion'
import { i18n, onLocaleChange, setLocale, t } from './i18n/i18n.svelte'
import type { Locale, MessageKey } from './i18n/i18n.svelte'
import { LOCALES } from './i18n/locale'
import { announcements, importReadIds, onReadIdsChange } from './announcements.svelte'
import { toast } from './toast.svelte'

// —— 节奏常量（方案 §6.2）——
const DEBOUNCE_MS = 1500 // 本地变更防抖
const THROTTLE_MS = 15000 // 距上次推送的最小间隔（超出部分挂 trailing 补推）
const COOLDOWN_MS = 60000 // 失败后自动路径冷却

type SyncKey = 'soundEnabled' | 'motionEnabled' | 'locale' | 'readAnnouncements'

/**
 * 待推送键 + 逐键修订号。push 只能确认“发起时看到的那一版”：
 * 在途期间同一键被再次修改，修订号会前进，成功回执不得把它清掉。
 * 独立导出便于用假 IPC 做定向测试，不依赖 Tauri 运行时。
 */
export function createDirtyTracker<K extends string>() {
  const dirty = new SvelteSet<K>()
  const revisions = new SvelteMap<K, number>()
  return {
    mark(key: K): void {
      dirty.add(key)
      revisions.set(key, (revisions.get(key) ?? 0) + 1)
    },
    get size(): number {
      return dirty.size
    },
    has(key: K): boolean {
      return dirty.has(key)
    },
    snapshot(): ReadonlyMap<K, number> {
      return new SvelteMap([...dirty].map((key) => [key, revisions.get(key) ?? 0]))
    },
    /** 只清掉仍是快照那一版的键；返回剩余脏键数。 */
    acknowledge(snapshot: ReadonlyMap<K, number>): number {
      for (const [key, revision] of snapshot) {
        if (dirty.has(key) && revisions.get(key) === revision) dirty.delete(key)
      }
      return dirty.size
    },
    clear(): void {
      dirty.clear()
    }
  }
}

/** 本地待推送键集合（push 按修订号确认；无 UI 消费，仅引擎内部读写） */
const DIRTY = createDirtyTracker<SyncKey>()

/** 镜像：last-write-wins 三键的当前值，用于去重（$effect 回填触发 setter 时同值忽略） */
const mirror: { soundEnabled: boolean; motionEnabled: boolean; locale: Locale } = {
  soundEnabled: true,
  motionEnabled: false,
  locale: 'zh-CN'
}

/** 闸门：远端数据落本地期间为 true，本轮回调不上推（防回环，方案 §4.5） */
let remoteApplying = false

let debounceTimer: ReturnType<typeof setTimeout> | null = null
let trailingTimer: ReturnType<typeof setTimeout> | null = null
let countdownTimer: ReturnType<typeof setInterval> | null = null
let lastPushMs = 0
let cooldownUntil = 0
let activePush: Promise<void> | null = null
let activePull: Promise<void> | null = null
let initialized = false

/** 云同步 UI 状态（设置页 GitHub 账号分区渲染依据） */
export const sync = $state({
  /** 会话首帧是否已拉到（false 时不渲染分区，避免闪烁） */
  sessionLoaded: false,
  configured: false,
  login: null as string | null,
  avatarUrl: null as string | null,
  /** 配对码登录流进行中（null = 无流程；remainingSec 每秒递减，归零自清） */
  flow: null as { userCode: string; verificationUri: string; remainingSec: number } | null,
  /** 最近一次成功同步（pull/pull 均算）本地时间；null = 从未同步 */
  lastSyncMs: null as number | null,
  /** 最近一次同步是否失败（badge err 态） */
  lastError: false,
  /** 手动同步进行中（立即同步/立即重试按钮 loading） */
  syncing: false
})

// —— 合并引擎（方案 §5.2）——

/** 当前本地全量设置，push 载荷用 */
function collectSettings(): PhxSyncSettings {
  return {
    soundEnabled: mirror.soundEnabled,
    motionEnabled: mirror.motionEnabled,
    locale: mirror.locale,
    readAnnouncements: [...announcements.readIds]
  }
}

/** 远端设置落本地（闸门内执行；三键 last-write-wins 且脏键让位本地，readAnnouncements 只增不减） */
function applyRemote(s: PhxSyncSettings): void {
  remoteApplying = true
  try {
    if (
      s.soundEnabled !== undefined &&
      s.soundEnabled !== mirror.soundEnabled &&
      !DIRTY.has('soundEnabled')
    ) {
      mirror.soundEnabled = s.soundEnabled
      setSoundEnabled(s.soundEnabled)
    }
    if (
      s.motionEnabled !== undefined &&
      s.motionEnabled !== mirror.motionEnabled &&
      !DIRTY.has('motionEnabled')
    ) {
      mirror.motionEnabled = s.motionEnabled
      setReducedMotion(s.motionEnabled)
    }
    if (
      typeof s.locale === 'string' &&
      (LOCALES as readonly string[]).includes(s.locale) &&
      s.locale !== mirror.locale &&
      !DIRTY.has('locale')
    ) {
      mirror.locale = s.locale as Locale
      setLocale(s.locale as Locale)
    }
    // 已读是并集：本地新学到的远端项、或远端缺少的本地项，都要回推补齐。
    // 只在“远端有新增”时标脏会漏掉第二种情况：另一台设备用较旧子集覆盖远端后，
    // 本地已读并不会再增加，若不回推，下一次别的设备拉取就会把这批已读覆盖掉。
    if (Array.isArray(s.readAnnouncements)) {
      const remoteIds = new Set(s.readAnnouncements)
      const grew = importReadIds(s.readAnnouncements)
      const remoteMissingLocal = [...announcements.readIds].some((id) => !remoteIds.has(id))
      if (grew || remoteMissingLocal) {
        DIRTY.mark('readAnnouncements')
        schedulePush()
      }
    }
  } finally {
    remoteApplying = false
  }
}

// —— 推送编排（方案 §6.2）——

/** 挂唯一的自动补推定时器（节流剩余时间 / 失败冷却 / 防抖共用，后到的更晚到期会覆盖早的）。 */
function scheduleAutoFlush(delay: number): void {
  if (trailingTimer) clearTimeout(trailingTimer)
  trailingTimer = setTimeout(() => {
    trailingTimer = null
    autoFlush()
  }, Math.max(0, delay))
}

/** 自动路径到期：同时受节流与失败冷却约束；有脏键就一定安排下一次补推，不靠用户再改一次设置。 */
function autoFlush(): void {
  if (!sync.configured || DIRTY.size === 0 || activePush) return
  const now = Date.now()
  const due = Math.max(lastPushMs + THROTTLE_MS, cooldownUntil)
  if (now < due) {
    scheduleAutoFlush(due - now)
    return
  }
  void doPush(true)
}

/** 本地变更后调：防抖 → 自动到期检查（节流/冷却不足则挂 trailing 补推）→ 推送 */
function schedulePush(): void {
  if (!sync.configured) return
  if (debounceTimer) clearTimeout(debounceTimer)
  debounceTimer = setTimeout(() => {
    debounceTimer = null
    autoFlush()
  }, DEBOUNCE_MS)
}

function stopPushTimers(): void {
  if (debounceTimer) {
    clearTimeout(debounceTimer)
    debounceTimer = null
  }
  if (trailingTimer) {
    clearTimeout(trailingTimer)
    trailingTimer = null
  }
}

/**
 * 推送；auto=false（手动路径）绕过冷却。
 * 开始时取脏键修订快照，成功只确认未在途变更的键；在途又被改过的键留在 DIRTY，
 * 本次 finally 会安排补推，因此不会被旧请求的成功回执误清。
 */
async function doPush(auto: boolean): Promise<void> {
  // 手动同步恰好撞上自动推送时，等它结束后再按手动规则（忽略冷却）尝试一次。
  while (activePush) await activePush
  if (!sync.configured || DIRTY.size === 0) return
  if (auto && Date.now() < cooldownUntil) {
    scheduleAutoFlush(cooldownUntil - Date.now())
    return
  }
  const snapshot = DIRTY.snapshot()
  const payload = collectSettings()
  let ok = false
  const run = (async () => {
    try {
      await phxSync.push(payload)
      ok = true
      DIRTY.acknowledge(snapshot)
      lastPushMs = Date.now()
      sync.lastSyncMs = lastPushMs
      sync.lastError = false
      cooldownUntil = 0
    } catch {
      cooldownUntil = Date.now() + COOLDOWN_MS
      sync.lastError = true
    } finally {
      activePush = null
      if (sync.configured && DIRTY.size > 0) {
        const now = Date.now()
        // 成功但还有在途新改动 → 节流窗口后的 trailing；失败 → 冷却后自动重试。
        scheduleAutoFlush(ok ? Math.max(0, lastPushMs + THROTTLE_MS - now) : Math.max(0, cooldownUntil - now))
      }
    }
  })()
  activePush = run
  await run
}

/** 拉取远端并合并；成功也更新最近同步时间并解除冷却 */
async function doPull(): Promise<void> {
  if (activePull) {
    await activePull
    return
  }
  const run = (async () => {
    try {
      const r = await phxSync.pull()
      if (r.settings) applyRemote(r.settings)
      sync.lastSyncMs = Date.now()
      sync.lastError = false
      cooldownUntil = 0
      // 本地已有未上云改动（包括离线期间积累的脏键）在登录/启动拉取后补推。
      if (sync.configured && DIRTY.size > 0) schedulePush()
    } catch {
      sync.lastError = true
    } finally {
      activePull = null
    }
  })()
  activePull = run
  await run
}

/** 手动「立即同步 / 立即重试」：先拉后推（有脏键才推），绕过冷却 */
export async function confirmSync(): Promise<void> {
  if (sync.syncing || !sync.configured) return
  sync.syncing = true
  try {
    await doPull()
    await doPush(false)
  } finally {
    sync.syncing = false
  }
}

// —— 配对码登录流（方案 §4，19 稿图 C 态）——

function stopCountdown(): void {
  if (countdownTimer) {
    clearInterval(countdownTimer)
    countdownTimer = null
  }
}

/** 开始 GitHub 登录：取配对码 → 起倒计时 → 开浏览器 → 剪贴板复制码 */
export async function startLogin(): Promise<void> {
  if (sync.flow || sync.configured) return
  try {
    const d = await phxAuth.deviceStart()
    sync.flow = { userCode: d.userCode, verificationUri: d.verificationUri, remainingSec: d.expiresIn }
    countdownTimer = setInterval(() => {
      if (!sync.flow) {
        stopCountdown()
        return
      }
      sync.flow.remainingSec -= 1
      if (sync.flow.remainingSec <= 0) {
        stopCountdown()
        sync.flow = null
      }
    }, 1000)
    await openUrl(d.verificationUri).catch(() => {})
    try {
      await navigator.clipboard.writeText(d.userCode)
      toast.success(t('sync.codeCopied'))
    } catch {
      /* 剪贴板不可用不阻塞登录 */
    }
  } catch {
    toast.error(t('sync.errGeneric'))
  }
}

/** 取消登录：通知 Rust 停轮询（失败也先收 UI） */
export async function cancelLogin(): Promise<void> {
  if (!sync.flow) return
  try {
    await phxAuth.deviceCancel()
  } catch {
    /* 取消失败也先收 UI，Rust 轮询自会结束 */
  }
  stopCountdown()
  sync.flow = null
}

/** 退出登录（Rust 清凭据 + 广播清场事件） */
export async function logout(): Promise<void> {
  try {
    await phxAuth.logout()
  } catch {
    toast.error(t('sync.logoutFailed'))
  }
}

/** device-error 码 → i18n 键（Rust message 是技术串，前端按码映射） */
function deviceErrorKey(code: string): MessageKey {
  switch (code) {
    case 'expired':
      return 'sync.errExpired'
    case 'denied':
      return 'sync.errDenied'
    case 'network':
      return 'sync.errNetwork'
    case 'profile':
      return 'sync.errProfile'
    case 'store':
      return 'sync.errStore'
    default:
      return 'sync.errGeneric'
  }
}

// —— 初始化与事件接线（方案 §6.1）——

/** 注册四个模块钩子：本地变更 → 标脏 + 上推（闸门内回调忽略，镜像同值忽略） */
function registerHooks(): void {
  onSoundChange((v) => {
    if (remoteApplying || v === mirror.soundEnabled) return
    mirror.soundEnabled = v
    DIRTY.mark('soundEnabled')
    schedulePush()
  })
  onMotionChange((v) => {
    if (remoteApplying || v === mirror.motionEnabled) return
    mirror.motionEnabled = v
    DIRTY.mark('motionEnabled')
    schedulePush()
  })
  onLocaleChange((l) => {
    if (remoteApplying || l === mirror.locale) return
    mirror.locale = l
    DIRTY.mark('locale')
    schedulePush()
  })
  onReadIdsChange(() => {
    if (remoteApplying) return
    DIRTY.mark('readAnnouncements')
    schedulePush()
  })
}

/** 主窗初始化（+layout onMount 非薄窗分支调用）：镜像初始化 → 钩子 → 事件 → 会话首拉 */
export async function initSync(): Promise<void> {
  if (initialized) return
  initialized = true
  mirror.soundEnabled = isSoundEnabled()
  mirror.motionEnabled = isReducedMotion()
  mirror.locale = i18n.locale
  registerHooks()

  void listen<PhxAuthStatus>(PHX_AUTH_DEVICE_SUCCESS, (e) => {
    const s = e.payload
    sync.configured = true
    sync.login = s.login
    sync.avatarUrl = s.avatarUrl
    stopCountdown()
    sync.flow = null
    void doPull()
  })
  void listen<{ code: string }>(PHX_AUTH_DEVICE_ERROR, (e) => {
    stopCountdown()
    sync.flow = null
    toast.error(t(deviceErrorKey(e.payload.code)))
  })
  void listen<{ configured: boolean }>(PHX_AUTH_SESSION_CHANGED, (e) => {
    if (e.payload.configured) return
    // 登出清场：状态归零、待推数据丢弃（登出不推只清，方案 §6.2）
    sync.configured = false
    sync.login = null
    sync.avatarUrl = null
    sync.flow = null
    sync.lastSyncMs = null
    sync.lastError = false
    DIRTY.clear()
    stopPushTimers()
  })

  try {
    const s = await phxAuth.status()
    sync.configured = s.configured
    sync.login = s.login
    sync.avatarUrl = s.avatarUrl
  } catch {
    /* 读不到按未登录 */
  }
  sync.sessionLoaded = true
  if (sync.configured) void doPull()
}
