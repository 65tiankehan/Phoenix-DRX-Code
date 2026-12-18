import { describe, expect, it, vi } from 'vitest'
import { createSerialSaver, createSingleFlightLatest } from '../src/lib/serialSave'

describe('自动保存串行器', () => {
  it('写入期间的多次请求只排一轮补写，且不重叠', async () => {
    const pending: Array<(ok: boolean) => void> = []
    const attempt = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          pending.push(resolve)
        })
    )
    const save = createSerialSaver(attempt)

    const first = save()
    save()
    save()
    expect(attempt).toHaveBeenCalledTimes(1)

    pending[0](true)
    await vi.waitFor(() => expect(attempt).toHaveBeenCalledTimes(2))
    pending[1](true)
    await first
    expect(attempt).toHaveBeenCalledTimes(2)
  })

  it('补写完成后才释放，新请求会开启下一轮', async () => {
    let running = 0
    let peak = 0
    let releaseFirst: (() => void) | undefined
    const attempt = vi
      .fn<() => Promise<boolean>>()
      .mockImplementationOnce(
        () =>
          new Promise<boolean>((resolve) => {
            running += 1
            peak = Math.max(peak, running)
            releaseFirst = () => {
              running -= 1
              resolve(true)
            }
          })
      )
      .mockImplementation(async () => {
        running += 1
        peak = Math.max(peak, running)
        await Promise.resolve()
        running -= 1
        return true
      })
    const save = createSerialSaver(attempt)

    const first = save()
    save()
    releaseFirst?.()
    await first
    expect(peak).toBe(1)

    await save()
    expect(attempt).toHaveBeenCalledTimes(3)
    expect(peak).toBe(1)
  })

  it('失败后不自动重试；下一次显式请求可以重试', async () => {
    const attempt = vi
      .fn<() => Promise<boolean>>()
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true)
    const save = createSerialSaver(attempt)

    await save()
    expect(attempt).toHaveBeenCalledTimes(1)

    await save()
    expect(attempt).toHaveBeenCalledTimes(2)
  })

  it('等待空闲会覆盖当前写入与已排队的补写', async () => {
    const pending: Array<(ok: boolean) => void> = []
    const attempt = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          pending.push(resolve)
        })
    )
    const save = createSerialSaver(attempt)

    const first = save()
    save()
    let idle = false
    const waiting = save.whenIdle().then(() => {
      idle = true
    })
    await Promise.resolve()
    expect(idle).toBe(false)

    pending[0](true)
    await vi.waitFor(() => expect(attempt).toHaveBeenCalledTimes(2))
    expect(idle).toBe(false)

    pending[1](true)
    await first
    await waiting
    expect(idle).toBe(true)
  })
})

describe('可重入的单飞刷新', () => {
  it('读取期间的多次刷新合并为至多一次补跑，并让旧结果主动识别过期', async () => {
    const releases: Array<() => void> = []
    const stale: boolean[] = []
    const request = vi.fn(
      (isStale: () => boolean) =>
        new Promise<void>((done) => {
          releases.push(() => {
            stale.push(isStale())
            done()
          })
        })
    )
    const refresh = createSingleFlightLatest(request)
    const first = refresh()
    const second = refresh()
    refresh()
    expect(first).toBe(second)
    expect(request).toHaveBeenCalledTimes(1)

    releases[0]()
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(2))
    releases[1]()
    await first
    expect(stale).toEqual([true, false])
    expect(request).toHaveBeenCalledTimes(2)

    const third = refresh()
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(3))
    releases[2]()
    await third
    expect(stale.at(-1)).toBe(false)
  })

  it('任务抛错后释放单飞，下一次显式刷新仍可运行', async () => {
    const task = vi.fn(async () => {
      throw new Error('read failed')
    })
    const refresh = createSingleFlightLatest(task)
    await refresh()
    await refresh()
    expect(task).toHaveBeenCalledTimes(2)
  })

  it('任务失败期间到达的新刷新不会被吞掉，且不自动重跑失败本身', async () => {
    let fail!: (reason: Error) => void
    const task = vi
      .fn<(isStale: () => boolean) => Promise<void>>()
      .mockImplementationOnce(() => new Promise<void>((_done, reject) => {
        fail = reject
      }))
      .mockResolvedValueOnce(undefined)
    const refresh = createSingleFlightLatest(task)
    const first = refresh()
    refresh()
    fail(new Error('read failed'))
    await first
    expect(task).toHaveBeenCalledTimes(2)
  })
})
