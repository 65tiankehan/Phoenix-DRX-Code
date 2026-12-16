import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'

/**
 * S4 第二小步守卫：原地改仓库已有堆叠的 StackObjectsCount。
 * 不新增/删除物品、不拆叠合并或搬位置；精确字节与失败回滚由 Rust 测试覆盖。
 */
describe('原生仓库堆叠数量只开放一个受控整数', () => {
  const rust = readFileSync('src-tauri/src/native_stack.rs', 'utf8')
  const ipc = readFileSync('src/lib/ipc.ts', 'utf8')
  const lib = readFileSync('src-tauri/src/lib.rs', 'utf8')
  const ui = readFileSync('src/lib/components/PhxNativeStack.svelte', 'utf8')
  const locales = ['zh-CN', 'en-US', 'de', 'es', 'fr', 'pl', 'pt-BR', 'ru', 'tr']

  it('白名单、模板上限与保守对象约束均在后端锁住', () => {
    expect(rust).toContain('pub const FIELD: &str = "upd.StackObjectsCount"')
    expect(rust).toContain('const JOURNAL_PREFIX: &str = "native-stack-journal-"')
    expect(rust).not.toContain('JOURNAL_FILE')
    for (const family of ['item_meds_', 'item_food_', 'item_drink_', 'item_money_', 'patron_']) {
      expect(rust).toContain(`"${family}"`)
    }
    expect(rust).toContain('const COUNT_CAP: i64 = 1_000_000')
    expect(rust).toContain('filter(|n| *n >= 2)?')
    expect(rust).toContain('.get("QuestItem")')
    expect(rust).toContain('.get("UnlimitedCount")')
    expect(rust).toContain('return Err("native_stack:has_children".to_string())')
    expect(rust).toContain('return Err("native_stack:unsupported_item".to_string())')
    expect(rust).toContain('if !(1..=f.max_count).contains(&new_count)')
    expect(rust).toContain('return Err("native_stack:no_change".to_string())')
  })

  it('预览只替换一个十进制整数 token，并核对整棵 JSON 与未知字节保留', () => {
    expect(rust).toContain('fn token_span(raw: &[u8], role: &str, index: usize)')
    expect(rust).toContain('crate::native_write::Seg::Key("StackObjectsCount")')
    expect(rust).toContain('if raw.get(start..end) != Some(f.count.to_string().as_bytes())')
    expect(rust).toContain('patched.extend_from_slice(&raw[..start])')
    expect(rust).toContain('let token = new_count.to_string().into_bytes()')
    expect(rust).toContain('patched.extend_from_slice(&token)')
    expect(rust).toContain('if after != expected')
    expect(rust).toContain('return Err("native_stack:profile_span_lost".to_string())')
  })

  it('事务顺序是核对预览哈希 → 备份并核验 → 原子写 → 复验 → 条件回滚 → 记撤回点', () => {
    const start = rust.indexOf('fn apply_at_impl<')
    const end = rust.indexOf('pub fn apply_at(', start)
    expect(start).toBeGreaterThan(-1)
    expect(end).toBeGreaterThan(start)
    const body = rust.slice(start, end)
    const marks = [
      'before != expected_before_sha',
      'let backup = crate::native_write::backup_original(data_dir, target, &raw)',
      'backup_bytes != raw',
      'crate::native_write::sha256_hex(&current) != before',
      'current != raw',
      'write_fn(target, &p.patched).is_err()',
      'if !verify_fn(target, &p.preview)',
      'let outcome = rollback_if_owned(',
      'crate::atomic::write_atomic(journal_path(data_dir, target), &jbytes)',
    ]
    let last = -1
    for (const mark of marks) {
      const at = body.indexOf(mark)
      expect(at, mark).toBeGreaterThan(last)
      last = at
    }
    for (const code of [
      'verify_failed_rolled_back',
      'verify_failed_rollback_skipped',
      'verify_failed_rollback_failed',
      'journal_failed_rolled_back',
      'journal_failed_rollback_skipped',
      'journal_failed_rollback_failed'
    ])
      expect(rust).toContain(`native_stack:${code}`)
    expect(rust).toContain('fn rollback_if_owned<')
    expect(rust).toContain('let Ok(current) = fs::read(target) else {')
    expect(rust).toContain('if crate::native_write::sha256_hex(&current) != after_sha256')
    expect(rust).toContain('return RollbackOutcome::Skipped;')
    expect(rust).toContain('match rollback_if_owned(target, &j.sha_after, &backup,')
    expect(rust).toContain('return Err("native_stack:undo_conflict".to_string())')
    expect(rust).toContain('return Err("native_stack:backup_corrupt".to_string())')
    expect(rust).toContain('native_stack:verify_after_restore_failed')
    expect(rust).not.toContain('restored(')
    expect(rust).toContain('fn journal_path(data_dir: &Path, target: &Path) -> PathBuf')
    expect(rust).toContain('let jpath = journal_path(data_dir, target);')
    expect(rust).toContain('fn undo_available_for(target: &Path, data_dir: &Path) -> bool')
    expect(rust).toContain('pub undo_available: bool')
    expect(rust).toContain('inventory.undo_available = app_data(&app)')
    expect(rust).toContain('fn verify_failure_never_rolls_back_over_bytes_written_after_ours')
    expect(rust).toContain('fn journal_failure_rolls_back_only_when_target_is_still_ours')
    expect(rust).toContain('fn rollback_failure_is_reported_separately_and_never_claims_original_is_intact')
    expect(rust).toContain('fn undo_points_are_isolated_per_profile_target')
  })

  it('四个 Tauri 命令与前端同名，预览哈希、角色和物品 id 一并传给应用', () => {
    for (const cmd of ['native_stack_list', 'native_stack_preview', 'native_stack_apply', 'native_stack_undo']) {
      expect(rust).toContain(`pub async fn ${cmd}(`)
      expect(lib).toContain(`native_stack::${cmd}`)
      expect(ipc).toContain(`invoke('${cmd}'`)
    }
    expect(ipc).toContain('expectedBeforeSha256: string')
    expect(ipc).toContain('restoredCount: number')
    expect(ipc).toContain('undoAvailable: boolean')
    expect(ipc).toContain('role: string\n  itemId: string')
  })

  it('界面按角色与实例 id 显示、预览、确认、写后重读和撤回，实验标识与色值规范保持', () => {
    expect(ui).toContain("t('native.write.testBadge')")
    expect(ui).toContain("t('native.stack.confirmApply')")
    expect(ui).toContain('`${c.role}:${c.itemId}`')
    expect(ui).toContain('phxNativeStack.preview(id, c.role, c.itemId, n)')
    expect(ui).toContain('phxNativeStack.apply(id, p.role, p.itemId, p.countAfter, p.beforeSha256)')
    expect(ui).toContain('phxNativeStack.undo(id)')
    expect(ui).toContain('disabled={busy || !canUndo}')
    expect(ui).toContain('await reload(id, false)')
    expect(ui).toContain('const canUndo = $derived(inventory?.undoAvailable === true)')
    expect(ui).toContain('setUndoAvailable(true)')
    expect(ui).not.toContain('canUndo = true')
    expect(ui).toContain('if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return')
    expect(ui).toContain('generation += 1')
    expect(ui).toContain('confirmOpen = false')
    expect(ui).toContain('undoOpen = false')
    expect(ui).toContain('setUndoAvailable(false)')
    expect(ui).toContain("t('native.stack.err.unsafeState')")
    expect(ui).toContain('class:critical={errorCritical}')
    expect(ui).toContain('role="alert"')
    expect(ui).toContain('background: var(--phx-surface-2)')
    expect(ui).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgba?\(/)
  })

  it('九语对不确定写入给出诚实严重警告，并保留撤回点失效与切换档案的可见状态', () => {
    for (const locale of locales) {
      const messages = JSON.parse(readFileSync(`src/lib/i18n/${locale}.json`, 'utf8')) as Record<string, string>
      expect(messages['native.stack.err.unsafeState']?.length, locale).toBeGreaterThan(40)
      expect(messages['native.stack.err.generic']?.length, locale).toBeGreaterThan(10)
    }
    const zh = JSON.parse(readFileSync('src/lib/i18n/zh-CN.json', 'utf8'))
    expect(zh['native.stack.err.unsafeState']).toContain('严重警告')
    expect(zh['native.stack.err.unsafeState']).toContain('备份')
    expect(zh['native.stack.err.generic']).not.toContain('未被改动')
    const en = JSON.parse(readFileSync('src/lib/i18n/en-US.json', 'utf8'))
    expect(en['native.stack.err.unsafeState']).toContain('Severe warning')
    expect(en['native.stack.err.unsafeState']).toContain('backup')
    expect(en['native.stack.err.generic']).not.toContain('was not changed')
    for (const code of ['rollback_failed', 'rollback_skipped', 'restore_failed', 'verify_after_restore_failed']) {
      expect(ui).toContain(`code.includes('${code}')`)
    }
  })
})
