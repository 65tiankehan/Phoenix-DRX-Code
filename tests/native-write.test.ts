import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'

/**
 * S3 原生医疗包标量写入守卫。
 * 绑定真实 IPC 名称、事务顺序、所有权感知补偿、分槽撤回与迟到应答隔离；
 * 真实备份/冲突/回滚语义由 Rust 单元测试在隔离目录覆盖。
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

  it('应用顺序是核对预览哈希 → 备份并核验 → 最后复核 → 原子写 → 复验 → 分槽记撤回点', () => {
    const start = rust.indexOf('fn apply_at_impl<F, V, R>(')
    const end = rust.indexOf('pub fn apply_at(', start)
    expect(start).toBeGreaterThan(-1)
    expect(end).toBeGreaterThan(start)
    const body = rust.slice(start, end)
    const marks = [
      'before != expected_before_sha',
      'let backup = backup_original(data_dir, target, &raw)?',
      'if sha256_hex(&backup_bytes) != before || backup_bytes != raw',
      'if sha256_hex(&current) != before || current != raw',
      'if write_fn(target, &p.patched).is_err()',
      'if !verify_fn(',
      'if crate::atomic::write_atomic(&journal_path(data_dir, target), &jbytes).is_err()'
    ]
    let last = -1
    for (const mark of marks) {
      const at = body.indexOf(mark)
      expect(at, mark).toBeGreaterThan(last)
      last = at
    }
    // 补偿必须在同一份盘面字节仍等于本次 after 时才执行；外部新进度与撕裂字节只保留并报告。
    expect(rust).toContain('fn rollback_if_owned<R>(')
    expect(rust).toContain('if sha256_hex(&current) != after_sha')
    expect(rust).toContain('RollbackOutcome::Skipped => skipped.to_string()')
    expect(rust).toContain('RollbackOutcome::Failed => failed.to_string()')
    expect(rust).toContain('if sha256_hex(&current) != j.sha_after')
    expect(rust).toContain('if sha256_hex(&backup) != j.sha_before')
    expect(rust).toMatch(/match rollback_if_owned\(target,\s*&j\.sha_after,\s*&backup,/)
    expect(rust).toContain('return Err("native_write:undo_conflict".to_string())')
    expect(rust).toContain('return Err("native_write:restore_failed".to_string())')
    expect(rust).toContain('return Err("native_write:verify_after_restore_failed".to_string())')
  })

  it('写失败、复验失败、序列化/落盘失败都按拥有者结果分别报告且不丢严重失败', () => {
    for (const prefix of ['write_failed', 'verify_failed', 'journal_failed']) {
      for (const suffix of ['rolled_back', 'rollback_skipped', 'rollback_failed']) {
        expect(rust).toContain(`native_write:${prefix}_${suffix}`)
      }
    }
    const start = rust.indexOf('fn apply_at_impl<F, V, R>(')
    const end = rust.indexOf('pub fn apply_at(', start)
    const body = rust.slice(start, end)
    expect(body).toMatch(/match serde_json::to_vec\(&journal\)\s*\{[\s\S]*?Err\(_\)\s*=>\s*\{[\s\S]*?owned_restore/)
    expect(body.match(/owned_restore\(&mut restore_fn\)/g)?.length).toBeGreaterThanOrEqual(4)
  })

  it('journal 按目标路径分槽，list 从真实盘面和备份计算 undoAvailable', () => {
    expect(rust).toContain('const JOURNAL_PREFIX: &str = "native-scalar-journal-"')
    expect(rust).not.toContain('const JOURNAL_FILE')
    expect(rust).not.toContain('native-scalar-last.json')
    expect(rust).toContain('pub undo_available: bool')
    expect(rust).toMatch(/fn journal_path\(data_dir: &Path, target: &Path\) -> PathBuf/)
    expect(rust).toMatch(/format!\("\{JOURNAL_PREFIX\}\{:\w+\}\.json"/)
    expect(rust).toContain('fn undo_available_for(target: &Path, data_dir: &Path) -> bool')
    expect(rust).toContain('if sha256_hex(&current) != j.sha_after')
    expect(rust).toContain('sha256_hex(&backup) == j.sha_before')
    expect(rust).toContain('inventory.undo_available = app_data(&app)')
    expect(rust).toContain('is_some_and(|dir| undo_available_for(&path, &dir))')
    expect(rust).not.toContain('let mut can_undo')
  })

  it('四个 Tauri 命令保持同名兼容，ipc 声明后端计算的 undoAvailable', () => {
    for (const cmd of ['native_scalar_list', 'native_scalar_preview', 'native_scalar_apply', 'native_scalar_undo']) {
      expect(rust).toContain(`pub async fn ${cmd}(`)
      expect(lib).toContain(`native_write::${cmd}`)
      expect(ipc).toContain(`invoke('${cmd}'`)
    }
    expect(ipc).toContain('expectedBeforeSha256')
    expect(ipc).toMatch(/export interface PhxNativeScalarInventory \{[\s\S]*?undoAvailable: boolean[\s\S]*?\}/)
  })

  it('界面消费真实可撤回状态，先预览再确认，严重失败复用诚实警告并防止误报原档未动', () => {
    expect(medkit).toContain("t('native.write.testBadge')")
    expect(medkit).toContain('Number.isSafeInteger')
    expect(medkit).toContain("t('native.write.confirmApply')")
    expect(medkit).toContain('phxNative.scalarApply(id, p.role, p.itemId, p.newValue, p.beforeSha256)')
    expect(medkit).toContain('phxNative.scalarUndo(id)')
    expect(medkit).toContain('disabled={busy || !canUndo}')
    expect(medkit).toContain('const canUndo = $derived(inventory?.undoAvailable === true && !errorCritical)')
    expect(medkit).toContain('setUndoAvailable(value: boolean)')
    expect(medkit).not.toContain('let canUndo = $state(true)')
    for (const code of ['rollback_failed', 'rollback_skipped', 'restore_failed', 'verify_after_restore_failed']) {
      expect(medkit).toContain(`code.includes('${code}')`)
    }
    expect(medkit).toContain("t('native.stack.err.unsafeState')")
    expect(medkit).toContain('critical: true')
    expect(medkit).toContain('class:critical={errorCritical}')
    expect(medkit).toContain('.notice.err.critical')
    expect(medkit).toContain('if (code.includes(\'backup_corrupt\') || code.includes(\'backup_unavailable\') || code.includes(\'backup_verify_failed\'))')
    expect(medkit).toContain('background: var(--phx-surface-2)')
    expect(medkit).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgba?\(/)
  })

  it('切档/迟到/放弃的 IPC 结果不污染新档；确认框只在同步按钮入口打开并在执行前关闭', () => {
    expect(medkit).toContain('generation += 1')
    expect(medkit).toContain('opSeq += 1')
    expect(medkit).toContain('loadSeq += 1')
    expect(medkit).toContain('if (seq !== loadSeq || !isCurrent(id, gen)) return')
    expect(medkit).toContain('function isCurrent(id: string, gen: number): boolean')
    const effectStart = medkit.indexOf('$effect(() => {')
    const effectEnd = medkit.indexOf('function editStarted()', effectStart)
    const effect = medkit.slice(effectStart, effectEnd)
    expect(effect).toContain('inventory = null')
    expect(effect).toContain('drafts = {}')
    expect(effect).toContain('busy = false')
    expect(effect).toContain('confirmOpen = false')
    expect(effect).toContain('undoOpen = false')
    expect(effect).toContain('clearError()')
    const staleGuards = medkit.match(/gen !== generation \|\| op !== opSeq \|\| !isCurrent\(id, gen\)/g) ?? []
    expect(staleGuards.length).toBeGreaterThanOrEqual(6)
    expect((medkit.match(/if \(gen === generation && op === opSeq\) busy = false/g) ?? []).length).toBeGreaterThanOrEqual(3)
    // 只有用户点击按钮的同步处理会打开确认框；任何 await 的成功/失败分支都不弹框。
    expect(medkit.match(/confirmOpen = true/g)?.length).toBe(1)
    expect(medkit.match(/undoOpen = true/g)?.length).toBe(1)
    const applyStart = medkit.indexOf('async function doApply()')
    const applyEnd = medkit.indexOf('function askUndo()', applyStart)
    const applyBody = medkit.slice(applyStart, applyEnd)
    expect(applyBody.indexOf('confirmOpen = false')).toBeGreaterThan(-1)
    expect(applyBody.indexOf('confirmOpen = false')).toBeLessThan(applyBody.indexOf('await phxNative.scalarApply'))
    const undoStart = medkit.indexOf('async function doUndo()')
    const undoEnd = medkit.indexOf('const confirmHeading', undoStart)
    const undoBody = medkit.slice(undoStart, undoEnd)
    expect(undoBody.indexOf('undoOpen = false')).toBeGreaterThan(-1)
    expect(undoBody.indexOf('undoOpen = false')).toBeLessThan(undoBody.indexOf('await phxNative.scalarUndo'))
    expect(medkit).toContain('if (!preview || busy || errorCritical) return')
    expect(medkit).toContain('if (busy || !canUndo || errorCritical) return')
    expect(medkit).toContain('drafts[keyOf(c)]')
    expect(medkit).toContain('next[keyOf(c)]')
    expect(medkit).toContain('(keyOf(c))')
  })
})
