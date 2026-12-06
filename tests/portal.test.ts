import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'

/**
 * 弹层节点必须自己回收（2026-12-06 事故守卫）
 *
 * 事故：`PhxDialog` 用 portal 把节点搬到 document.body，组件销毁时 Svelte 按自己的
 * 锚点找不到它 —— DOM 与遮罩留在地上，按钮处理器却已随组件一起死掉。玩家看到的是
 * 「弹窗关不掉」，实际是整个窗口被一层僵尸遮罩锁死，只能强杀进程。
 *
 * 这条守卫卡的是：portal 必须返回 destroy 并且真的把节点移除。
 */
describe('弹层 portal 必须回收节点', () => {
  const src = readFileSync('src/lib/components/PhxDialog.svelte', 'utf8')

  it('PhxDialog 的 portal 搬完节点要登记 destroy', () => {
    expect(src).toContain('document.body.appendChild(node)')
    expect(src).toMatch(/return\s*\{[\s\S]*?destroy\s*\(\s*\)/)
  })

  it('destroy 里真的把节点摘掉，不能只留一句注释', () => {
    expect(src).toMatch(/destroy\s*\(\s*\)\s*\{\s*node\.remove\(\)/)
  })
})
