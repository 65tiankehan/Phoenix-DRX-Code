/**
 * 自动保存串行器：同一时刻只允许一轮写盘。
 * 写盘期间到达的新请求合并成至多一轮补写，避免旧快照晚到覆盖新值，
 * 也避免连续两次备份/原子替换同时操作同一份存档。
 * 一次写盘失败后不自动重试；调用方的页面保留未保存状态，等下一次编辑或离开页面再试。
 */
export interface SerialSaver {
  /** 请求一轮保存；已有写入时合并为补写并复用当前 Promise。true 表示这一轮没有失败。 */
  (): Promise<boolean>
  /** 等待当前写入及其合并补写全部结束；返回最后一次写入是否成功。 */
  whenIdle(): Promise<boolean>
  /** 当前是否没有在途写入（供显式刷新/测试判断，不等待）。 */
  idle(): boolean
}

export function createSerialSaver(attempt: () => Promise<boolean>): SerialSaver {
  let active: Promise<boolean> | undefined
  let rerun = false
  let lastOk = true

  const run: SerialSaver = Object.assign(
    () => {
      if (active) {
        rerun = true
        return active
      }

      active = (async () => {
        let ok = false
        do {
          rerun = false
          try {
            ok = await attempt()
          } catch {
            ok = false
          }
          lastOk = ok
          // 失败本身不自动重试。但若失败期间已有新的显式请求到达，那个请求
          // 仍须得到一轮补写；只有没有新请求时才在这里停下。
          if (!ok && !rerun) break
        } while (rerun)
        return ok
      })().finally(() => {
        active = undefined
      })

      return active
    },
    {
      async whenIdle(): Promise<boolean> {
        while (active) await active
        return lastOk
      },
      idle(): boolean {
        return !active
      }
    }
  )
  return run
}

/**
 * 可重入的单飞刷新：运行期间再次 request 不会另起一份读取，也不会丢掉最新一次
 * 请求；当前任务返回后会继续跑一轮。任务用 isStale() 丢弃已经过期的异步结果，
 * 不把旧档案写回界面。
 */
export function createSingleFlightLatest(
  task: (isStale: () => boolean) => Promise<void>
): () => Promise<void> {
  let active: Promise<void> | undefined
  let pending = false
  let generation = 0

  return () => {
    pending = true
    if (active) return active
    active = (async () => {
      while (pending) {
        pending = false
        const mine = ++generation
        try {
          await task(() => pending || mine !== generation)
        } catch {
          // 本次读取失败不自行重跑；但失败期间到达的新请求已把 pending 置真，
          // 不能把它连同异常一起吞掉，下一轮只对那次显式请求生效。
        }
      }
    })().finally(() => {
      active = undefined
    })
    return active
  }
}
