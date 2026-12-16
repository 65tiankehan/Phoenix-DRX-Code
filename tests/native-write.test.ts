import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'

/**
 * S3 第一笔原生写入守卫（2026-12-16）
 *
 * 只允许已有物品的 upd.MedKit.HpResource 单整数；预览不写，写入先备份并核对，
 * 撤回只走原备份。这里锁住静态契约；真实备份/冲突/回滚由 Rust 测试与隔离档验收覆盖。
 */
describe('原生单标量写入只开放医疗包剩余耐久', () => {
  const rust = readFileSync('src-tauri/src/native_write.rs', 'utf8')
  const ipc = readFileSync('src/lib/ipc.ts', 'utf8')
  const lib = readFileSync('src-tauri/src/lib.rs', 'utf8')
  const medkit = readFileSync('src/lib/components/PhxNativeMedkit.svelte', 'utf8')

  it('后端限定角色、字段与模板上限范围', () => {
    expect(rust).toContain('pub const FIELD: &str = "upd.MedKit.HpResource"')
    expect(rust).toContain('if !matches!(role, "pmc" | "scav")')
    expect(rust).toContain('return Err("native_write:value_out_of_range".to_string())')
    expect(rust).toContain('"MaxHpResource"')
  })

  it('应用顺序是核对预览哈希 → 备份并核验 → 原子写 → 复验 → 记撤回点', () => {
    const start = rust.indexOf('fn apply_at_impl<F>(')
    const end = rust.indexOf('pub fn apply_at(', start)
    expect(start).toBeGreaterThan(-1)
    expect(end).toBeGreaterThan(start)
    const body = rust.slice(start, end)
    const marks = [
      'before != expected_before_sha',
      'let backup = backup_original(data_dir, target, &raw)?',
      'if sha256_hex(&backup_bytes) != before || backup_bytes != raw',
      'if write_fn(target, &p.patched).is_err()',
      'if !verify_disk(target, &p.preview.after_sha256, new_value, &p.preview)',
      'crate::atomic::write_atomic(data_dir.join(JOURNAL_FILE), &jbytes)'
    ]
    let last = -1
    for (const mark of marks) {
      const at = body.indexOf(mark)
      expect(at, mark).toBeGreaterThan(last)
      last = at
    }
    expect(rust).toContain('if sha256_hex(&current) != j.sha_after')
    expect(rust).toContain('if sha256_hex(&backup) != j.sha_before')
  })

  it('四个 Tauri 命令与前端调用同名、参数一致，且只有这一组原生写入口', () => {
    for (const cmd of ['native_scalar_list', 'native_scalar_preview', 'native_scalar_apply', 'native_scalar_undo']) {
      expect(rust).toContain(`pub async fn ${cmd}(`)
      expect(lib).toContain(`native_write::${cmd}`)
      expect(ipc).toContain(`invoke('${cmd}'`)
    }
    expect(ipc).toContain('expectedBeforeSha256')
  })

  it('界面先预览再确认写入，明确标为仅隔离副本验证的实验能力', () => {
    expect(medkit).toContain("t('native.write.testBadge')")
    expect(medkit).toContain('Number.isSafeInteger')
    expect(medkit).toContain("t('native.write.confirmApply')")
    expect(medkit).toContain('phxNative.scalarApply(profileId, p.role, p.itemId, p.newValue, p.beforeSha256)')
    expect(medkit).toContain('phxNative.scalarUndo(profileId)')
    expect(medkit).toContain('disabled={busy || !canUndo}')
    expect(medkit).toContain('background: var(--phx-surface-2)')
    expect(medkit).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgba?\(/)
  })
})
