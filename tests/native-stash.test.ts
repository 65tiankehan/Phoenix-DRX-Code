import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'

/**
 * S4 第一笔原生物品写入守卫（2026-12-16）
 *
 * 只允许同角色仓库根下、同占地的普通保守候选互换位置：四个整数 token，
 * 不动数量/耐久/旋转/模板/父子关系。静态契约之外，真实字节事务由 Rust 测试覆盖。
 */
describe('原生仓库等占地换位只开放四个坐标整数', () => {
  const rust = readFileSync('src-tauri/src/native_stash.rs', 'utf8')
  const ipc = readFileSync('src/lib/ipc.ts', 'utf8')
  const lib = readFileSync('src-tauri/src/lib.rs', 'utf8')
  const ui = readFileSync('src/lib/components/PhxNativeStash.svelte', 'utf8')

  it('白名单、固定朝向与更新字段都被后端锁住', () => {
    expect(rust).toContain('pub const FIELD: &str = "location.x/y"')
    expect(rust).toContain('const JOURNAL_PREFIX: &str = "native-stash-journal-"')
    expect(rust).toContain('pub undo_available: bool')
    for (const family of ['item_meds_', 'item_food_', 'item_drink_', 'item_money_', 'patron_']) {
      expect(rust).toContain(`"${family}"`)
    }
    expect(rust).toContain('matches!(k.as_str(), "StackObjectsCount" | "SpawnedInSession")')
    expect(rust).toContain('return Err("native_stash:unsupported_rotation".to_string())')
    expect(rust).toContain('return Err("native_stash:has_children".to_string())')
    expect(rust).toContain('return Err("native_stash:footprint_mismatch".to_string())')
  })

  it('事务顺序是核对预览哈希 → 备份并核验 → 原子写 → 复验 → 分槽记撤回点，失败走所有权补偿', () => {
    const start = rust.indexOf('fn apply_at_impl')
    const end = rust.indexOf('pub fn apply_at(', start)
    expect(start).toBeGreaterThan(-1)
    expect(end).toBeGreaterThan(start)
    const body = rust.slice(start, end)
    const marks = [
      'before != expected_before_sha',
      'backup_original',
      'backup_bytes != raw',
      'sha256_hex(&current) != before',
      'write_fn(target, &p.patched)',
      'verify_fn(target, &p.preview.after_sha256, &p.preview)',
      'write_atomic(&journal_path(data_dir, target), &jbytes)',
    ]
    let last = -1
    for (const mark of marks) {
      const at = body.indexOf(mark)
      expect(at, mark).toBeGreaterThan(last)
      last = at
    }
    expect(rust).toContain('native_stash:write_failed_rollback_skipped')
    expect(rust).toContain('native_stash:verify_failed_rollback_failed')
    expect(rust).toContain('native_stash:journal_failed_rollback_skipped')
    expect(rust).toContain('undo_available_for')
    expect(rust).toContain('native_stash:undo_conflict')
    expect(rust).toContain('native_stash:backup_corrupt')
    expect(rust).toContain('verify_after_restore_failed')
  })

  it('四个 Tauri 命令与前端调用同名、参数一致，不把预检哈希漏掉', () => {
    for (const cmd of ['native_stash_list', 'native_stash_preview', 'native_stash_apply', 'native_stash_undo']) {
      expect(rust).toContain(`pub async fn ${cmd}(`)
      expect(lib).toContain(`native_stash::${cmd}`)
      expect(ipc).toContain(`invoke('${cmd}'`)
    }
    expect(ipc).toContain('expectedBeforeSha256: string')
    expect(ipc).toContain('restoredAX: number')
    expect(ipc).toContain('itemNameA: string')
  })

  it('界面先选两件再预览、确认写入与撤回，明确标为实验且没有硬编码色值', () => {
    expect(ui).toContain("t('native.write.testBadge')")
    expect(ui).toContain("t('native.stash.confirmApply')")
    expect(ui).toContain('phxNativeStash.preview(id, a.role, a.itemId, b.itemId)')
    expect(ui).toContain('phxNativeStash.apply(id, p.role, p.itemA, p.itemB, p.beforeSha256)')
    expect(ui).toContain('phxNativeStash.undo(id)')
    expect(ui).toContain("inventory?.undoAvailable === true && !errorCritical")
    expect(ui).toContain("t('native.stack.err.unsafeState')")
    expect(ui).toContain('if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return')
    expect(ui).toContain('disabled={busy || !canUndo}')
    expect(ui).toContain("c.width === a.width && c.height === a.height")
    expect(ui).toContain('background: var(--phx-surface-2)')
    expect(ui).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgba?\(/)
  })
})
