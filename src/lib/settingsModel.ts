import type { PhxIssueHandling, PhxSettings } from './ipc'
import { createSerialSaver } from './serialSave'

export interface SettingsSaveOptions {
  save: (settings: PhxSettings) => Promise<void>
  apply: (settings: PhxSettings) => void
  onSaved?: (settings: PhxSettings) => void
  onError?: (error: unknown) => void
}

export interface SettingsSaveController {
  /** 初始读取成功后建立“磁盘已确认”基线。 */
  reset(settings: PhxSettings): void
  /** 页面状态变化时提交最新草稿；同值不写，连续变化合并为串行保存。 */
  requestSave(draft: PhxSettings): void
  /** 等到包括补写在内的所有保存结束；保存失败也返回 false，不自动重试。 */
  flush(draft: PhxSettings | null): Promise<boolean>
  /** 仅等待当前保存链收尾（重置设置前使用）。 */
  whenIdle(): Promise<void>
}

export function normalizeIssueHandling(value: unknown): PhxIssueHandling {
  return value === 'fix' || value === 'ignore' ? value : 'ask'
}

/** 复制设置快照，避免待保存对象被后续输入原地改写。 */
export function cloneSettings(settings: PhxSettings): PhxSettings {
  return {
    checkUpdates: settings.checkUpdates,
    autoAddMasterings: settings.autoAddMasterings,
    autoAddScavSkills: settings.autoAddScavSkills,
    showSponsor: settings.showSponsor,
    itemIcons: settings.itemIcons,
    festiveAvatars: settings.festiveAvatars,
    issueHandling: normalizeIssueHandling(settings.issueHandling),
    ai: {
      enabled: settings.ai.enabled,
      provider: settings.ai.provider,
      baseUrl: settings.ai.baseUrl,
      model: settings.ai.model,
      pageEntries: settings.ai.pageEntries
    }
  }
}

export function settingsEqual(a: PhxSettings, b: PhxSettings): boolean {
  return (
    a.checkUpdates === b.checkUpdates &&
    a.autoAddMasterings === b.autoAddMasterings &&
    a.autoAddScavSkills === b.autoAddScavSkills &&
    a.showSponsor === b.showSponsor &&
    a.itemIcons === b.itemIcons &&
    a.festiveAvatars === b.festiveAvatars &&
    normalizeIssueHandling(a.issueHandling) === normalizeIssueHandling(b.issueHandling) &&
    a.ai.enabled === b.ai.enabled &&
    a.ai.provider === b.ai.provider &&
    a.ai.baseUrl === b.ai.baseUrl &&
    a.ai.model === b.ai.model &&
    a.ai.pageEntries === b.ai.pageEntries
  )
}

/** 与 Rust ai_set_key 的尾 4 位口径一致（按 Unicode 字符而非 UTF-16 单元）。 */
export function keyHintFromKey(key: string): string | null {
  const chars = Array.from(key.trim())
  return chars.length >= 4 ? chars.slice(-4).join('') : null
}

export function createSettingsSaveController(options: SettingsSaveOptions): SettingsSaveController {
  let confirmed: PhxSettings | null = null
  let target: PhxSettings | null = null
  let lastError: unknown = null

  const serial = createSerialSaver(async () => {
    const desired = target
    if (!confirmed || !desired) return false
    if (settingsEqual(desired, confirmed)) return false

    try {
      await options.save(cloneSettings(desired))
    } catch (error) {
      lastError = error
      target = cloneSettings(confirmed)
      options.apply(cloneSettings(confirmed))
      options.onError?.(error)
      return false
    }

    confirmed = cloneSettings(desired)
    lastError = null
    if (target && settingsEqual(target, confirmed)) {
      options.onSaved?.(cloneSettings(confirmed))
    }
    return true
  })

  function requestSave(draft: PhxSettings): void {
    if (!confirmed) return
    const next = cloneSettings(draft)
    target = next
    // 相同值且没有在途写入时不启动空保存；若在途，仍交给串行器合并，
    // 这样写入期间“改过去又改回来”的最终值不会被漏掉。
    if (serial.idle() && settingsEqual(next, confirmed)) return
    void serial()
  }

  return {
    reset(settings) {
      const snapshot = cloneSettings(settings)
      confirmed = snapshot
      target = cloneSettings(snapshot)
      lastError = null
    },
    requestSave,
    async flush(draft) {
      if (!confirmed) return false
      if (draft) requestSave(draft)
      await serial.whenIdle()
      return lastError === null && target !== null && settingsEqual(target, confirmed)
    },
    async whenIdle() {
      await serial.whenIdle()
    }
  }
}
