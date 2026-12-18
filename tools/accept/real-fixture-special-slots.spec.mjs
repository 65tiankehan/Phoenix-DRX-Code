// Real isolated editor -> real Rust PMC/Scav commands for SPT 5 special slots.
// No DOM clicks here: these are logic commands with exact typed payloads, against a
// disposable copy seeded with SPT5-valid surgical kits (normal MedKit.HpResource).
export default {
  name: 'real fixture PMC and Scav special-slot limits swap backup restore',
  backend: 'editor-real',
  route: '/stash',
  timeoutMs: 240000,
  async run(ctx) {
    const id = '6b2251434dd54816a8b923e1'
    const cmsPmc = '6b2251434dd54816a8b9aa01'
    const cmsScav = '6b2251434dd54816a8b9aa02'
    const recorder = '6b22521c4dd54816a8b944b9'
    const q = JSON.stringify
    const invoke = (name, args) => `window.__TAURI_INTERNALS__.invoke(${q(name)}, ${q(args)})`
    const call = (name, args) => ctx.evaluate(invoke(name, args))
    const callResult = (name, args) => ctx.evaluate(`(async () => { try { return { ok: true, value: await ${invoke(name, args)} }; } catch (e) { return { ok: false, error: String(e) }; } })()`)
    const stash = () => call('stash_load', { id })
    const scav = () => call('scav_load', { id })
    const backups = () => call('backup_list', { id })
    const slot = (view, name) => view?.specialSlots?.find(s => s.slot === name)?.item || null
    const key = list => new Set(list.map(b => b.id))
    const added = (before, after) => after.filter(b => !key(before).has(b.id))
    const project = view => ({
      stashId: view.stashId, pocketsId: view.pocketsId,
      specialSlots: (view.specialSlots || []).map(s => ({ slot: s.slot, item: s.item ? { id: s.item.id, tpl: s.item.tpl, name: s.item.name, limit: s.item.limit } : null }))
    })
    const same = (a, b) => q(a) === q(b)

    await ctx.waitFor(`location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`, { timeoutMs: 30000, description: '真实 Tauri 页面就绪' })
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 10000, description: '欢迎层' })
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* A direct relaunch can skip the welcome layer. */ }
    await ctx.waitFor(`!document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 15000, description: '欢迎层退出' })
    await ctx.sleep(1200)

    // ---- PMC ----
    const b0 = await backups()
    const pmc0 = await stash()
    const r0 = slot(pmc0, 'SpecialSlot1'), c0 = slot(pmc0, 'SpecialSlot2')
    ctx.check(r0?.id === recorder, 'PMC 初始 SpecialSlot1 应是原版录音机，实际 ' + q(r0?.id))
    ctx.check(c0?.id === cmsPmc && c0?.limit?.kind === 'medical' && c0.limit.current === 3 && c0.limit.maximum === 3 && c0.limit.editableMaximum === false, 'PMC 初始 SpecialSlot2 应读出隔离种植的 CMS 医疗余量 3/3（上限固定） ' + q(c0))
    const pmcSeed = project(pmc0)
    await ctx.snapshot('pmc-initial', pmcSeed)

    const saved1 = await call('stash_save', { id, data: { ops: [{ op: 'setItemLimits', id: cmsPmc, current: 2 }] } })
    const pmc1 = await stash(), b1 = await backups(), fresh1 = added(b0, b1)
    const c1 = slot(pmc1, 'SpecialSlot2')
    ctx.check(c1?.id === cmsPmc && c1?.limit?.current === 2 && c1?.limit?.maximum === 3, 'PMC 保存 2 后真实重读应为 2/3 ' + q(c1))
    ctx.check(slot(pmc1, 'SpecialSlot1')?.id === recorder && fresh1.length === 1 && b1.length === b0.length + 1, 'PMC 余量保存应只新增一份写前备份且不动录音机')

    const swapped = await call('stash_save', { id, data: { ops: [{ op: 'moveInSpecialSlot', id: cmsPmc, slot: 'SpecialSlot1' }] } })
    const pmc2 = await stash(), b2 = await backups(), fresh2 = added(b1, b2)
    const c2 = slot(pmc2, 'SpecialSlot1'), r2 = slot(pmc2, 'SpecialSlot2')
    ctx.check(c2?.id === cmsPmc && c2?.limit?.current === 2 && r2?.id === recorder, 'PMC 合法互换后 CMS 应在槽1（余量仍2/3）、录音机应在槽2 ' + q(project(pmc2)))
    ctx.check(fresh2.length === 1 && b2.length === b1.length + 1, 'PMC 互换应恰好新增一份写前备份')

    const invalidLimit = await callResult('stash_save', { id, data: { ops: [{ op: 'setItemLimits', id: recorder, current: 1 }] } })
    const pmcAfterBad = await stash(), bAfterBad = await backups()
    ctx.check(!invalidLimit.ok && !!invalidLimit.error, 'PMC 对无可编辑余量的录音机写入应被后端拒绝 ' + q(invalidLimit))
    ctx.check(same(project(pmcAfterBad), project(pmc2)) && bAfterBad.length === b2.length, 'PMC 被拒操作不得改档或新增备份')

    // First new backup is from before the medical edit; one restore must undo edit and swap.
    await call('backup_restore', { id, backupId: fresh1[0].id })
    const pmcRestored = await stash()
    ctx.check(same(project(pmcRestored), pmcSeed), 'PMC 用首份写前备份回档后应恢复录音机槽1、CMS槽2余量3/3 ' + q(project(pmcRestored)))
    const pmcEvidence = { save: saved1, swap: swapped, rejected: invalidLimit, initial: pmcSeed, afterLimit: project(pmc1), afterSwap: project(pmc2), restored: project(pmcRestored), backupsAdded: [fresh1[0].id, fresh2[0].id], restoreBackup: fresh1[0].id }
    await ctx.snapshot('pmc-limits-swap-restore', pmcEvidence)

    // ---- Scav ----
    const sBackups0 = await backups()
    const scav0 = await scav()
    const sc0 = slot(scav0, 'SpecialSlot1')
    ctx.check(sc0?.id === cmsScav && sc0?.limit?.kind === 'medical' && sc0.limit.current === 2 && sc0.limit.maximum === 3 && sc0.limit.editableMaximum === false, 'Scav 初始 SpecialSlot1 应读出 CMS 余量 2/3（上限固定） ' + q(sc0))
    const scavSeed = project(scav0)
    await ctx.snapshot('scav-initial', scavSeed)
    const scavSaved = await call('scav_save', { id, data: { ops: [{ op: 'setItemLimits', id: cmsScav, current: 1 }] } })
    const scav1 = await scav(), sb1 = await backups(), sf1 = added(sBackups0, sb1)
    const sc1 = slot(scav1, 'SpecialSlot1')
    ctx.check(sc1?.id === cmsScav && sc1?.limit?.current === 1 && sc1?.limit?.maximum === 3, 'Scav 保存 1 后真实重读应为 1/3 ' + q(sc1))
    ctx.check(sf1.length === 1 && sb1.length === sBackups0.length + 1, 'Scav 余量保存应恰好新增一份写前备份')

    const scavMoved = await call('scav_save', { id, data: { ops: [{ op: 'moveInSpecialSlot', id: cmsScav, slot: 'SpecialSlot3' }] } })
    const scav2 = await scav(), sb2 = await backups(), sf2 = added(sb1, sb2)
    const sc3 = slot(scav2, 'SpecialSlot3')
    ctx.check(sc3?.id === cmsScav && sc3?.limit?.current === 1 && slot(scav2, 'SpecialSlot1') === null, 'Scav 合法移动到空 SpecialSlot3 后槽1应为空且物品余量仍1/3 ' + q(project(scav2)))
    ctx.check(sf2.length === 1 && sb2.length === sb1.length + 1, 'Scav 移动应恰好新增一份写前备份')

    const invalidMax = await callResult('scav_save', { id, data: { ops: [{ op: 'setItemLimits', id: cmsScav, maximum: 2 }] } })
    const scavAfterBad = await scav(), sbAfterBad = await backups()
    ctx.check(!invalidMax.ok && !!invalidMax.error, 'Scav 修改 CMS 固定上限应被后端拒绝 ' + q(invalidMax))
    ctx.check(same(project(scavAfterBad), project(scav2)) && sbAfterBad.length === sb2.length, 'Scav 被拒操作不得改档或新增备份')

    await call('backup_restore', { id, backupId: sf1[0].id })
    const scavRestored = await scav(), pmcFinal = await stash()
    ctx.check(same(project(scavRestored), scavSeed), 'Scav 用首份写前备份回档后应恢复 CMS 到槽1且余量2/3 ' + q(project(scavRestored)))
    ctx.check(same(project(pmcFinal), pmcSeed), 'Scav 往返完成后 PMC 仍应保持独立原状')
    const scavEvidence = { save: scavSaved, move: scavMoved, rejected: invalidMax, initial: scavSeed, afterLimit: project(scav1), afterMove: project(scav2), restored: project(scavRestored), backupsAdded: [sf1[0].id, sf2[0].id], restoreBackup: sf1[0].id }
    await ctx.snapshot('scav-limits-move-restore', scavEvidence)
    return { pmc: pmcEvidence, scav: scavEvidence, pmcUnaffected: same(project(pmcFinal), pmcSeed) }
  }
}
