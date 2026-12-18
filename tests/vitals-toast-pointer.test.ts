import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

// 保存成功的提示位于页头保存按钮之上。普通提示若接指针，会在 3.2 秒内吞掉紧随其后的真实点击。
describe('提示层不拦截下方操作', () => {
  const source = readFileSync('src/lib/components/ToastHost.svelte', 'utf8')
  const rules = new Map(
    Array.from(source.matchAll(/(\.toast-region|\.toast|\.act)\s*\{([^}]+)\}/g), (m) => [m[1], m[2]])
  )
  const pointerEvents = (selector: string) =>
    /pointer-events\s*:\s*([\w-]+)\s*;/.exec(rules.get(selector) ?? '')?.[1]

  it('普通提示及容器穿透点击，动作按钮仍明确可点', () => {
    expect(pointerEvents('.toast-region')).toBe('none')
    expect(pointerEvents('.toast')).toBe('none')
    expect(pointerEvents('.act')).toBe('auto')
  })
})
