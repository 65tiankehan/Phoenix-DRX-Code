import { describe, expect, it, vi } from 'vitest'
import type { PhxSettings } from '../src/lib/ipc'
import {
  cloneSettings,
  createSettingsSaveController,
  keyHintFromKey,
  normalizeIssueHandling,
  settingsEqual
} from '../src/lib/settingsModel'

function makeSettings(overrides: Partial<PhxSettings> = {}): PhxSettings {
  return {
    checkUpdates: true,
    autoAddMasterings: false,
    autoAddScavSkills: false,
    showSponsor: true,
    itemIcons: true,
    festiveAvatars: false,
    issueHandling: 'ask',
    ai: {
      enabled: false,
      provider: 'deepseek',
      baseUrl: 'https://api.deepseek.com/v1',
      model: 'deepseek-chat',
      pageEntries: true
    },
    ...overrides
  }
}

interface Deferred<T> {
  promise: Promise<T>
  resolve: (value: T) => void
  reject: (reason: unknown) => void
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

async function flushMicrotasks(): Promise<void> {
  for (let i = 0; i < 12; i += 1) await Promise.resolve()
}

function setup(initial: PhxSettings) {
  const applied: PhxSettings[] = []
  const saved: PhxSettings[] = []
  const onSaved = vi.fn()
  const onError = vi.fn()
  const save = vi.fn(async (next: PhxSettings) => {
    saved.push(next)
  })
  const controller = createSettingsSaveController({
    save,
    apply: (next) => applied.push(next),
    onSaved,
    onError
  })
  controller.reset(initial)
  return { controller, save, saved, applied, onSaved, onError }
}

describe('设置快照与键提示', () => {
  it('深复制 AI 配置，后续原地修改不会污染已请求的快照', async () => {
    const initial = makeSettings()
    const draft = makeSettings({ checkUpdates: false })
    draft.ai.model = 'next-model'
    let captured: PhxSettings | undefined
    const save = vi.fn(async (next: PhxSettings) => {
      captured = next
    })
    const controller = createSettingsSaveController({
      save,
      apply: () => {}
    })
    controller.reset(initial)
    controller.requestSave(draft)
    draft.checkUpdates = true
    draft.ai.model = 'mutated-after-request'
    await controller.whenIdle()

    expect(captured?.checkUpdates).toBe(false)
    expect(captured?.ai.model).toBe('next-model')
    expect(captured?.ai).not.toBe(draft.ai)
    expect(cloneSettings(initial)).not.toBe(initial)
    expect(cloneSettings(initial).ai).not.toBe(initial.ai)
  })

  it('问题处理三态非法值回落 ask，尾四位按 Unicode 字符计算', () => {
    expect(normalizeIssueHandling('fix')).toBe('fix')
    expect(normalizeIssueHandling('ignore')).toBe('ignore')
    expect(normalizeIssueHandling('future-mode')).toBe('ask')
    expect(settingsEqual(makeSettings({ issueHandling: 'ask' }), makeSettings())).toBe(true)
    expect(keyHintFromKey('  sk-12345678  ')).toBe('5678')
    expect(keyHintFromKey('密钥一二三四')).toBe('一二三四')
    expect(keyHintFromKey('abc')).toBeNull()
    expect(keyHintFromKey('   ')).toBeNull()
  })
})

describe('设置自动保存控制器', () => {
  it('无变化不写盘、不提示；相同值的重复请求也不重写', async () => {
    const initial = makeSettings()
    const { controller, save, onSaved, applied } = setup(initial)

    controller.requestSave(cloneSettings(initial))
    controller.requestSave(makeSettings({ issueHandling: 'ask' }))
    await controller.whenIdle()
    expect(save).not.toHaveBeenCalled()
    expect(onSaved).not.toHaveBeenCalled()
    expect(applied).toHaveLength(0)

    const next = makeSettings({ itemIcons: false })
    controller.requestSave(next)
    await controller.whenIdle()
    expect(save).toHaveBeenCalledTimes(1)
    expect(onSaved).toHaveBeenCalledTimes(1)

    controller.requestSave(cloneSettings(next))
    await controller.whenIdle()
    expect(save).toHaveBeenCalledTimes(1)
    expect(onSaved).toHaveBeenCalledTimes(1)
  })

  it('写入期间连续变化只串行补写最新值，旧请求晚完成不会覆盖新值', async () => {
    const initial = makeSettings()
    const applied: PhxSettings[] = []
    const onSaved = vi.fn()
    const pending: Deferred<void>[] = []
    const save = vi.fn((_next: PhxSettings) => {
      void _next
      const d = deferred<void>()
      pending.push(d)
      return d.promise
    })
    const controller = createSettingsSaveController({
      save,
      apply: (next) => applied.push(next),
      onSaved
    })
    controller.reset(initial)

    const a = makeSettings({ checkUpdates: false })
    const b = makeSettings({ showSponsor: false })
    const c = makeSettings({ ai: { ...initial.ai, enabled: true, model: 'latest' } })
    controller.requestSave(a)
    expect(save).toHaveBeenCalledTimes(1)
    expect(save.mock.calls[0][0]).toEqual(a)

    controller.requestSave(b)
    controller.requestSave(c)
    expect(save).toHaveBeenCalledTimes(1)

    pending[0].resolve()
    await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(2))
    expect(save.mock.calls[1][0]).toEqual(c)
    expect(onSaved).not.toHaveBeenCalled()

    pending[1].resolve()
    await controller.whenIdle()
    await flushMicrotasks()
    expect(save).toHaveBeenCalledTimes(2)
    expect(save.mock.calls[1][0]).toEqual(c)
    expect(onSaved).toHaveBeenCalledTimes(1)
    expect(onSaved).toHaveBeenCalledWith(c)
    expect(applied).toHaveLength(0)
  })

  it('保存失败回滚到已确认值、提示一次且不自动重试，下一次显式编辑可恢复保存', async () => {
    const initial = makeSettings()
    const { controller, save, saved, applied, onSaved, onError } = setup(initial)
    const failure = new Error('disk full')
    save.mockRejectedValueOnce(failure)
    const a = makeSettings({ festiveAvatars: true })

    controller.requestSave(a)
    await controller.whenIdle()
    await flushMicrotasks()
    expect(save).toHaveBeenCalledTimes(1)
    expect(applied.at(-1)).toEqual(initial)
    expect(applied.at(-1)).not.toBe(initial)
    expect(onError).toHaveBeenCalledTimes(1)
    expect(onError).toHaveBeenCalledWith(failure)
    expect(onSaved).not.toHaveBeenCalled()

    // 回滚后的页面状态再次进入 effect：与基线相等，不触发重写。
    controller.requestSave(cloneSettings(initial))
    await controller.whenIdle()
    await flushMicrotasks()
    expect(save).toHaveBeenCalledTimes(1)
    expect(saved).toHaveLength(0)
    expect(await controller.flush(cloneSettings(initial))).toBe(false)

    const b = makeSettings({ autoAddMasterings: true })
    controller.requestSave(b)
    await controller.whenIdle()
    await flushMicrotasks()
    expect(save).toHaveBeenCalledTimes(2)
    expect(saved.at(-1)).toEqual(b)
    expect(onSaved).toHaveBeenCalledTimes(1)
    expect(await controller.flush(cloneSettings(b))).toBe(true)
  })

  it('失败时丢弃等待期间的新草稿，不把未确认的新值继续补写', async () => {
    const initial = makeSettings()
    const applied: PhxSettings[] = []
    const onError = vi.fn()
    const pending: Deferred<void>[] = []
    const save = vi.fn((_next: PhxSettings) => {
      void _next
      const d = deferred<void>()
      pending.push(d)
      return d.promise
    })
    const controller = createSettingsSaveController({
      save,
      apply: (next) => applied.push(next),
      onError
    })
    controller.reset(initial)

    controller.requestSave(makeSettings({ checkUpdates: false }))
    controller.requestSave(makeSettings({ showSponsor: false }))
    pending[0].reject(new Error('write failed'))
    await controller.whenIdle()
    await flushMicrotasks()

    expect(save).toHaveBeenCalledTimes(1)
    expect(applied).toHaveLength(1)
    expect(applied[0]).toEqual(initial)
    expect(onError).toHaveBeenCalledTimes(1)
    // 页面已被回滚到已确认值；此时 flush 不能把刚失败的草稿再次写盘。
    expect(await controller.flush(cloneSettings(initial))).toBe(false)
    expect(save).toHaveBeenCalledTimes(1)
  })

  it('补写失败回滚到首笔成功值，而不是页面最初值', async () => {
    const initial = makeSettings()
    const applied: PhxSettings[] = []
    const onSaved = vi.fn()
    const onError = vi.fn()
    const pending: Deferred<void>[] = []
    const save = vi.fn((_next: PhxSettings) => {
      void _next
      const d = deferred<void>()
      pending.push(d)
      return d.promise
    })
    const controller = createSettingsSaveController({
      save,
      apply: (next) => applied.push(next),
      onSaved,
      onError
    })
    controller.reset(initial)
    const a = makeSettings({ checkUpdates: false })
    const b = makeSettings({ showSponsor: false })

    controller.requestSave(a)
    controller.requestSave(b)
    pending[0].resolve()
    await vi.waitFor(() => expect(pending).toHaveLength(2))
    expect(save.mock.calls[1][0]).toEqual(b)
    pending[1].reject(new Error('second write failed'))
    await controller.whenIdle()
    await flushMicrotasks()

    expect(save).toHaveBeenCalledTimes(2)
    expect(applied.at(-1)).toEqual(a)
    expect(onError).toHaveBeenCalledTimes(1)
    expect(onSaved).not.toHaveBeenCalled()
    expect(await controller.flush(cloneSettings(a))).toBe(false)
  })

  it('flush 立即提交尚未进入 effect 的草稿，并等到补写结束后才返回', async () => {
    const initial = makeSettings()
    const onSaved = vi.fn()
    const pending: Deferred<void>[] = []
    const save = vi.fn((_next: PhxSettings) => {
      void _next
      const d = deferred<void>()
      pending.push(d)
      return d.promise
    })
    const controller = createSettingsSaveController({
      save,
      apply: () => {},
      onSaved
    })
    controller.reset(initial)

    const a = makeSettings({ ai: { ...initial.ai, enabled: true, provider: 'glm' } })
    const b = makeSettings({ ai: { ...initial.ai, enabled: true, provider: 'custom', model: 'local' } })
    let finished = false
    const waiting = controller.flush(a).then((ok) => {
      finished = true
      return ok
    })
    expect(save).toHaveBeenCalledTimes(1)
    expect(save.mock.calls[0][0]).toEqual(a)
    expect(finished).toBe(false)

    controller.requestSave(b)
    pending[0].resolve()
    await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(2))
    expect(finished).toBe(false)
    pending[1].resolve()
    expect(await waiting).toBe(true)
    expect(finished).toBe(true)
    expect(save.mock.calls[1][0]).toEqual(b)
    expect(onSaved).toHaveBeenCalledTimes(1)
    expect(onSaved).toHaveBeenCalledWith(b)
  })
})
