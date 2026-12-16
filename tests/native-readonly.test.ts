import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'

/**
 * S2 真窗口复验守卫（2026-12-16）
 *
 * 事故：5.0 真档里同一模板有多叠（手雷、弹药），旧首页直接以 templateId 建列表 key，
 * 两条重复 key 让 Svelte 在渲染时抛错，页面永远卡在“正在确认存档版本…”。
 * 修复：后端按模板汇总预览并另记原始直属件数；前端用汇总后的 templateId 建 key。
 *
 * 另一个真窗口发现：旧 4.1 首页的商人派生行没有透传 id，以 nickname 建 key 同样重复。
 */
describe('原生存档只读概览的列表 key 来自唯一来源', () => {
  const home = readFileSync('src/routes/home/+page.svelte', 'utf8')
  const native = readFileSync('src-tauri/src/native.rs', 'utf8')

  it('仓库直属物品预览由后端按模板 id 汇总，并单独记录原始件数', () => {
    expect(native).toMatch(
      /if let Some\(&row\) = preview_rows\.get\(tpl\) \{[\s\S]*?saturating_add\(count\)/
    )
    expect(native).toContain('preview_rows.insert(tpl, stash_preview.len())')
    expect(native).toContain('stash_direct_items += 1')
    expect(native).toContain('stash_direct_items,')
  })

  it('前端只读预览以汇总后的模板 id 作 key', () => {
    expect(home).toContain('{#each role.stashPreview as item (item.templateId)}')
  })
})

describe('旧版首页商人行透传真实 id 作列表 key', () => {
  const home = readFileSync('src/routes/home/+page.svelte', 'utf8')

  it('派生行保留 trader id，不再用可能重名的 nickname 或 undefined 建 key', () => {
    expect(home).toMatch(/return traders\.traders\.slice\(0, 5\)\.map\(\(tr\) => \(\{[\s\S]{0,80}?id: tr\.id,/)
    expect(home).toContain('{#each traderRows as tr (tr.id)}')
  })
})
