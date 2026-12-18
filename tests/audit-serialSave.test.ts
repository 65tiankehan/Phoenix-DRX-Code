import { expect, it, vi } from 'vitest'
import { createSerialSaver } from '../src/lib/serialSave'

// 独立对抗审查用例：失败本身不应重试，但失败发生前已经显式到达的新一轮请求
// 不能随失败分支一起被丢弃。回归保护 serialSave 对该分支的处理。
it('写盘失败时保留已经在途到达的补写请求', async () => {
  let releaseFirst!: (ok: boolean) => void
  const attempt = vi
    .fn<() => Promise<boolean>>()
    .mockImplementationOnce(
      () =>
        new Promise<boolean>((resolve) => {
          releaseFirst = resolve
        })
    )
    .mockResolvedValueOnce(true)
  const save = createSerialSaver(attempt)

  const first = save()
  // 对应：第一次写盘尚未返回，第二次编辑的防抖到期并调用 save()。
  const queued = save()
  expect(attempt).toHaveBeenCalledTimes(1)

  releaseFirst(false)
  await Promise.all([first, queued])

  // 只允许一轮针对新请求的补写，不是对失败自动重试。
  expect(attempt).toHaveBeenCalledTimes(2)
})
