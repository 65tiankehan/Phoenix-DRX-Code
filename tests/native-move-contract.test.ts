import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'

/**
 * 原生整叠固定占地移动的前端契约守卫（纯静态，不挂载组件、不调用 Tauri）。
 * 精确字节事务与游戏外验证边界由 Rust 单测及发布门禁负责；这里锁住界面不绕过它们。
 */
describe('原生整叠固定占地移动：独立实验卡只提交可核验的预览', () => {
  const component = readFileSync('src/lib/components/PhxNativeMove.svelte', 'utf8')
  // 顶部集成旁注不是可执行代码；避免旁注里的接口签名让下面断言误通过。
  const code = component.replace(/\/\*[\s\S]*?\*\//g, '')
  const rust = readFileSync('src-tauri/src/native_move.rs', 'utf8')
  const lib = readFileSync('src-tauri/src/lib.rs', 'utf8')

  it('只经约定的 phxNativeMove 包装调用四个后端命令，不直接 invoke 或借用堆叠、换位入口', () => {
    for (const cmd of ['native_move_list', 'native_move_preview', 'native_move_apply', 'native_move_undo']) {
      expect(rust).toContain(`pub async fn ${cmd}(`)
      expect(lib).toContain(`native_move::${cmd}`)
      expect(component).toContain(`invoke('${cmd}'`)
    }
    expect(code).toContain('phxNativeMove.list(id)')
    expect(code).toContain('phxNativeMove.preview(id, c.role, c.itemId, x, y)')
    expect(code).toContain('phxNativeMove.apply(')
    expect(code).toContain('phxNativeMove.undo(id)')
    expect(code).not.toContain('invoke(')
    expect(code).not.toMatch(/phxNative(Stack|Stash)|native_(stack|stash)_|newCount|StackObjectsCount/)
    expect(code).not.toMatch(/splitStack|mergeStack|拆分|合并操作/)
  })

  it('加载/换档有代际归属，旧档应答、旧预览和撤回资格不会污染新档', () => {
    expect(code).toContain('let inventory = $state<PhxNativeMoveInventory | null>(null)')
    expect(code).toContain('let loading = $state(true)')
    expect(code).toContain('let failed = $state(false)')
    expect(code).toContain('if (seq !== loadSeq || !isCurrent(id, gen)) return')
    expect(code).toContain('failed = true')
    const effect = code.slice(code.indexOf('$effect(() => {'), code.indexOf('function retryLoad'))
    for (const mark of [
      'generation += 1',
      'opSeq += 1',
      'loadSeq += 1',
      'inventory = null',
      'selectedKey = \'\'',
      'preview = null',
      'applied = null',
      'undone = null',
      'failed = false',
      'busy = false',
      'confirmOpen = false',
      'undoOpen = false',
      'clearError()'
    ])
      expect(effect, mark).toContain(mark)
    expect(effect).toContain('if (!id)')
    expect(code).toContain('if (gen !== generation || op !== opSeq || !isCurrent(id, gen)) return')
  })

  it('只接受非负十进制整数坐标；四周按钮只是坐标候选，不宣称已证明空白', () => {
    const parser = code.slice(code.indexOf('function parseCoordinate'), code.indexOf('function nearby'))
    expect(parser).toContain("/^\\d{1,4}$/.test(text)")
    expect(parser).toContain('Number.isSafeInteger(n) && n >= 0 && n <= 1000')
    const near = code.slice(code.indexOf('function nearby'), code.indexOf('function nearLabel'))
    for (const edge of ['c.x - c.width', 'c.x + c.width', 'c.y - c.height', 'c.y + c.height'])
      expect(near).toContain(edge)
    expect(near).toContain('s.x >= 0 && s.y >= 0 && s.x <= 1000 && s.y <= 1000')
    expect(near).toContain('空白与否只能由 native_move_preview 判定')
    expect(code).toContain("t('native.move.nearTitle')")
    expect(component).toContain('native.move.nearTitle: 源位置四周邻位（快捷填入，尚未证明空白）')
    expect(code).toContain("error = t('native.move.err.invalidCoordinate')")
  })

  it('预览前清掉旧凭据、只显示后端返回的前后完整哈希；apply 原样绑定这一张预览的 beforeSha256', () => {
    const previewFn = code.slice(code.indexOf('async function previewMove'), code.indexOf('function askApply'))
    expect(previewFn).toContain('const x = parseCoordinate(targetX)')
    expect(previewFn).toContain('const y = parseCoordinate(targetY)')
    expect(previewFn).toContain('preview = null')
    expect(previewFn).toContain('const next = await phxNativeMove.preview(id, c.role, c.itemId, x, y)')
    expect(previewFn).toContain('preview = next')

    const applyFn = code.slice(code.indexOf('async function doApply'), code.indexOf('function askUndo'))
    const call = applyFn.slice(applyFn.indexOf('phxNativeMove.apply('), applyFn.indexOf('if (gen !== generation', applyFn.indexOf('phxNativeMove.apply(')))
    expect(call.replace(/\s+/g, ' ')).toContain(
      'phxNativeMove.apply( id, p.role, p.itemId, p.toX, p.toY, p.beforeSha256 )'
    )
    expect(applyFn).not.toContain('afterSha256')
    expect(applyFn).not.toContain('phxNativeMove.preview')
    expect(applyFn.indexOf('applied = result')).toBeLessThan(applyFn.indexOf('await reload(id, false)'))
    expect(applyFn).toContain('setUndoAvailable(true)')

    expect(code).toContain('<dd><code>{preview.beforeSha256}</code></dd>')
    expect(code).toContain('<dd><code>{preview.afterSha256}</code></dd>')
    expect(code).toContain('<code>{applied.backupPath}</code>')
    expect(code).toContain('role="status"')
    expect(code).not.toMatch(/preview\.(beforeSha256|afterSha256)\.(slice|substring|substr)\(/)
    expect(code).not.toMatch(/text-overflow:\s*ellipsis/)
  })

  it('确认前有独立危险弹窗，明确只动 location.x/y；文案诚实标注只验证了隔离副本', () => {
    expect(code).toContain('const confirmBody = $derived(')
    expect(code).toContain("let confirmOpen = $state(false)")
    expect(code).toContain('if (!preview || busy || errorCritical) return')
    expect(code).toContain('heading={t(\'native.move.confirmTitle\')}')
    expect(code).toContain('text={confirmBody}')
    expect(code).toContain('confirmText={t(\'native.move.confirmApply\')}')
    expect(code).toContain('danger')
    expect(code).toContain("t('native.write.testBadge')")
    expect(component).toContain('native.move.confirmBody: 将把「{name}」的整叠 {count} 件从（{fromX}, {fromY}）移到（{toX}, {toY}），模板固定占地 {width} × {height}。只改该叠的 location.x/y 两个整数坐标，不改物品编号、占地、旋转、堆叠数量、内容或其他物品。写入前自动备份原档，写入后重新读取核对。')
    expect(component).toContain('本版整叠迁移已在隔离编辑器与隔离目标 5.0.0BE 完成单样本验收；原正式真实档仍只读，请只在隔离副本上试用。')
    expect(component).toContain('native.move.note: 只移动同一角色仓库根内一叠未旋转、无子件且模板固定占地的普通整叠（也可只有一件），整叠原样迁移。')
    expect(code).toContain('count: preview.stackCount')
    expect(code).toContain('count: c.stackCount')
    expect(code).not.toContain('c.stackCount === 1')
    expect(rust).toContain('pub const FIELD: &str = "location.x/y";')
    expect(rust).toContain('pub const RULE: &str = "fixed_footprint_upright_top_level_whole_stack_to_proven_empty_v2";')
  })

  it('危险错误优先且不谎称回滚成功；写入/撤回失败后不会偷偷沿用旧预览或撤回资格', () => {
    const errFn = code.slice(code.indexOf('function errView'), code.indexOf('function showError'))
    const criticalAt = errFn.indexOf("t('native.move.err.unsafeState')")
    expect(criticalAt).toBeGreaterThan(-1)
    for (const mark of ['rollback_failed', 'rollback_skipped', 'restore_failed', 'verify_after_restore_failed']) {
      expect(errFn).toContain(`code.includes('${mark}')`)
      expect(errFn.indexOf(`code.includes('${mark}')`)).toBeLessThan(criticalAt)
    }
    for (const mark of ['_rolled_back', 'undo_conflict', 'target_out_of_bounds', 'target_overlaps_source', 'target_occupied', 'occupancy_unproven']) {
      expect(errFn).toContain(`code.includes('${mark}')`)
      expect(errFn.indexOf(`code.includes('${mark}')`)).toBeGreaterThan(criticalAt)
    }
    expect(errFn.indexOf("code.includes('undo_conflict')")).toBeLessThan(errFn.indexOf("code.includes('profile_changed')"))
    expect(errFn.indexOf("code.includes('target_overlaps_source')")).toBeLessThan(errFn.indexOf("code.includes('target_occupied')"))
    expect(errFn).toContain("t('native.move.err.undoConflict')")
    expect(errFn).not.toContain('原存档未被改动')
    expect(code).toContain('class:critical={errorCritical}')
    expect(code).toContain('role="alert"')
    const applyFn = code.slice(code.indexOf('async function doApply'), code.indexOf('function askUndo'))
    expect(applyFn).toContain('preview = null')
    expect(applyFn).toContain('showError(e)')
    expect(applyFn).toContain('if (errorCritical) setUndoAvailable(false)')
  })

  it('撤回只在后端可用且有真实撤回点时开放，冲突后收起资格并显示冲突错误', () => {
    expect(code).toContain("inventory?.undoAvailable === true && typeof phxNativeMove.undo === 'function' && !errorCritical")
    expect(code).toContain('disabled={busy || !canUndo}')
    expect(code.replace(/\s+/g, ' ')).toContain(
      "const canUndo = $derived( inventory?.undoAvailable === true && typeof phxNativeMove.undo === 'function' && !errorCritical )"
    )
    expect(code).not.toMatch(/undoAvailable\s*=\s*true\s*[,;$]/)
    const undoFn = code.slice(code.indexOf('async function doUndo'), code.indexOf('</script>'))
    expect(undoFn).toContain('if (busy || !canUndo) return')
    expect(undoFn).toContain("typeof phxNativeMove.undo !== 'function'")
    expect(undoFn).toContain('const result = await phxNativeMove.undo(id)')
    expect(undoFn).toContain('setUndoAvailable(false)')
    expect(undoFn.indexOf('setUndoAvailable(false)')).toBeLessThan(undoFn.indexOf('await phxNativeMove.undo(id)'))
    expect(undoFn).toContain('showError(e)')
    expect(code).toContain("heading={t('native.move.undoTitle')}")
    expect(code).toContain("text={t('native.move.undoBody')}")
    expect(code).toContain("confirmText={t('native.move.undoConfirm')}")
    expect(code).toContain("t('native.move.err.undoConflict')")
    expect(code).toContain("t('native.move.undone'")
  })

  it('不画假开关或无关写入口；只用现有原生实验卡 token/classes，无硬编码色值或 emoji', () => {
    expect(code.match(/<input\b/g)?.length).toBe(2)
    expect(code.match(/<select\b|<textarea\b/g)).toBeNull()
    expect(code).not.toContain('type="checkbox"')
    expect(code).not.toContain('canApply = true')
    expect(code).not.toContain('undoAvailable = true\n  }')
    expect(component).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgba?\(|\bhsla?\(/)
    expect(component).not.toMatch(/[\u{1F300}-\u{1FAFF}]/u)
    expect(code).toContain('background: var(--phx-surface-2)')
    expect(code).toContain('font-family: var(--phx-font-mono)')
    expect(code).toContain('<PhxDialog')
    expect(code).not.toContain('<style global')
  })

  it('组件使用的全部 native.move 键与已同步九语的集成旁注清单一一对应', () => {
    const expected = [
      'title', 'note', 'loading', 'loadFailed', 'retry', 'empty', 'pickSource', 'picked', 'sourceAt',
      'targetTitle', 'targetHint', 'targetX', 'targetY', 'targetXLabel', 'targetYLabel', 'nearTitle',
      'nearLeft', 'nearRight', 'nearUp', 'nearDown', 'preview', 'planTitle', 'planMove', 'planSize',
      'fieldLabel', 'beforeHash', 'afterHash', 'confirmTitle', 'confirmBody', 'confirmApply', 'applied',
      'undone', 'undo', 'undoTitle', 'undoBody', 'undoConfirm', 'err.unsafeState', 'err.nothingToUndo',
      'err.undoConflict', 'err.changed', 'err.backupUnreadable', 'err.noChange', 'err.invalidCoordinate',
      'err.outOfBounds', 'err.overlapsSource', 'err.occupied', 'err.occupancyUnproven', 'err.rolledBack',
      'err.writeFailed', 'err.unsupported', 'err.blocked', 'err.backupFailed', 'err.busy', 'err.generic'
    ].map((key) => `native.move.${key}`)
    const used = [...new Set([...code.matchAll(/\bt\('([^']+)'/g)].map((m) => m[1]))]
    const moveKeys = used.filter((key) => key.startsWith('native.move.')).sort()
    expect(moveKeys).toEqual([...expected].sort())
    for (const key of expected) {
      expect(rust, `unexpected UI key ${key}`).not.toContain(key)
      expect(component, `missing integration copy for ${key}`).toContain(`* ${key}: `)
    }
    for (const shared of [
      'native.write.testBadge', 'native.write.backupAt', 'native.write.previewTag',
      'native.write.notWritten', 'native.write.askApply', 'native.write.cancel', 'native.role.pmc', 'native.role.scav'
    ])
      expect(used, `missing shared key ${shared}`).toContain(shared)
    expect(used.filter((key) => key.startsWith('native.'))).toHaveLength(expected.length + 8)
  })
})
