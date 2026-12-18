import { afterEach, describe, expect, it, vi } from 'vitest'

const ipc = vi.hoisted(() => ({
  status: vi.fn(),
  pull: vi.fn(),
  push: vi.fn()
}))

vi.mock('../src/lib/ipc', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/ipc')>()
  return {
    ...actual,
    phxAuth: {
      ...actual.phxAuth,
      status: ipc.status,
      deviceStart: vi.fn(),
      deviceCancel: vi.fn(),
      logout: vi.fn()
    },
    phxSync: { pull: ipc.pull, push: ipc.push }
  }
})

vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }))
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: vi.fn(async () => {}) }))

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

afterEach(() => {
  vi.clearAllTimers()
  vi.useRealTimers()
  vi.clearAllMocks()
})

describe('云同步推送回归：在途修订与已读并集回推', () => {
  it('推送在途再次修改同一设置，旧请求成功不清新脏键，并在节流窗口后自动补推最新值', async () => {
    vi.useFakeTimers()
    ipc.status.mockResolvedValue({ configured: true, login: 'tester', avatarUrl: null })
    ipc.pull.mockResolvedValue({ settings: null, updatedAt: null })
    const first = deferred<void>()
    ipc.push.mockImplementationOnce(() => first.promise).mockResolvedValueOnce(undefined)

    const syncMod = await import('../src/lib/sync.svelte')
    const sound = await import('../src/lib/sound')
    await syncMod.initSync()
    await vi.advanceTimersByTimeAsync(0)
    expect(ipc.pull).toHaveBeenCalledTimes(1)

    sound.setSoundEnabled(false)
    await vi.advanceTimersByTimeAsync(1500)
    expect(ipc.push).toHaveBeenCalledTimes(1)
    expect(ipc.push.mock.calls[0][0]).toMatchObject({ soundEnabled: false })

    // 第一次 push 尚未返回时又改回 true：这次修改属于更新的修订，不得被在途成功回执清掉。
    sound.setSoundEnabled(true)
    await vi.advanceTimersByTimeAsync(1500)
    expect(ipc.push).toHaveBeenCalledTimes(1)
    first.resolve()
    await vi.advanceTimersByTimeAsync(0)
    expect(ipc.push).toHaveBeenCalledTimes(1)

    // 自动 trailing 应尊重 15s 节流，窗口一到必须自己补推，无需用户再操作。
    await vi.advanceTimersByTimeAsync(14999)
    expect(ipc.push).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(ipc.push).toHaveBeenCalledTimes(2)
    expect(ipc.push.mock.calls[1][0]).toMatchObject({ soundEnabled: true })
    await vi.advanceTimersByTimeAsync(20000)
    expect(ipc.push).toHaveBeenCalledTimes(2)
  })

  it('远端只带已读子集时，手动同步会把本地并集完整回推', async () => {
    vi.useFakeTimers()
    const { announcements } = await import('../src/lib/announcements.svelte')
    announcements.readIds.clear()
    announcements.readIds.add('read-local-a')
    announcements.readIds.add('read-local-b')
    ipc.pull.mockResolvedValueOnce({
      settings: { readAnnouncements: ['read-local-a'] },
      updatedAt: '2026-12-18T00:00:00Z'
    })
    ipc.push.mockResolvedValueOnce(undefined)

    const syncMod = await import('../src/lib/sync.svelte')
    await syncMod.confirmSync()
    expect(ipc.push).toHaveBeenCalledTimes(1)
    const pushed = ipc.push.mock.calls[0][0]
    expect([...pushed.readAnnouncements].sort()).toEqual(['read-local-a', 'read-local-b'])
  })
})
