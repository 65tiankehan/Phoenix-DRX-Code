// B2 real isolated command acceptance: unchanged health/traders/scav saves must not back up or write;
// real single-field edits must back up and read back, and restore must return the probe.
export default {
  name: 'B2 health traders scav no-op and reversible edit',
  backend: 'editor-real',
  route: '/health',
  timeoutMs: 110000,
  async run(ctx) {
    const id = '6b238731e798324858b36026'
    const invoke = (name, args) =>
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`
    await ctx.waitFor(
      `location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,
      { timeoutMs: 30000, description: '真实 Tauri 页面就绪' }
    )
    const backups = () => ctx.evaluate(invoke('backup_list', { id }))
    const health = () => ctx.evaluate(invoke('health_load', { id }))
    const traders = () => ctx.evaluate(`(async () => {
      const d = await ${invoke('traders_load', { id })};
      return d && { traders: d.traders.map(({ id, loyaltyLevel, salesSum, standing, unlocked }) =>
        ({ id, loyaltyLevel, salesSum, standing, unlocked })), ragfair: d.ragfair };
    })()`)

    const h0 = await health()
    const t0 = await traders()
    const traderPayload = (t) => ({ traders: t.traders, ragfair: t.ragfair.rating })
    ctx.check(!!h0?.pmc && !!h0?.scav, '隔离档应可读取双侧健康数据')
    ctx.check(Array.isArray(t0?.traders) && t0.traders.length > 0, '隔离档应可读取商人行')
    const b0 = await backups()

    // 整对象回传三个真实领域载荷；没有任何字段改变时不得新增备份。
    const hs0 = await ctx.evaluate(invoke('health_save', { id, data: h0 }))
    const ts0 = await ctx.evaluate(invoke('traders_save', { id, data: traderPayload(t0) }))
    const ss0 = await ctx.evaluate(invoke('scav_save', { id, data: { ops: [] } }))
    ctx.check(hs0?.backupPath === null, '健康同值保存应返回 backupPath=null')
    ctx.check(ts0?.backupPath === null, '商人同值保存应返回 backupPath=null')
    ctx.check(ss0?.backupPath === null, 'Scav 空操作应返回 backupPath=null')
    const b1 = await backups()
    ctx.check(b1.length === b0.length, `三条 no-op 不得占备份：${b0.length} → ${b1.length}`)
    ctx.check(JSON.stringify(await health()) === JSON.stringify(h0), '健康 no-op 后读回应完全一致')
    ctx.check(JSON.stringify(await traders()) === JSON.stringify(t0), '商人 no-op 后读回应完全一致')

    // 健康真实变化：只把 PMC 能量当前值减一；应新增恰好一份备份，撤回后回到原值。
    const hChanged = structuredClone(h0)
    hChanged.pmc.energy.current = Math.max(0, hChanged.pmc.energy.current - 1)
    const hs1 = await ctx.evaluate(invoke('health_save', { id, data: hChanged }))
    ctx.check(typeof hs1?.backupPath === 'string' && hs1.backupPath.length > 0, '健康真实修改应落写前备份')
    const h1 = await health()
    ctx.check(h1.pmc.energy.current === hChanged.pmc.energy.current, '健康真实修改应读回新值')
    ctx.check(JSON.stringify(h1.scav) === JSON.stringify(h0.scav), '只改 PMC 健康不得改 Scav')
    ctx.check((await backups()).length === b1.length + 1, '健康真实修改应新增恰好一份备份')
    const hBackupId = (await backups())[0].id
    await ctx.evaluate(invoke('backup_restore', { id, backupId: hBackupId }))
    ctx.check(JSON.stringify(await health()) === JSON.stringify(h0), '健康回撤后读回应完全一致')

    // 商人真实变化：只把首行销售额加一；撤回后回到原行与跳蚤评分。
    const tChanged = structuredClone(t0)
    tChanged.traders[0].salesSum += 1
    const ts1 = await ctx.evaluate(invoke('traders_save', { id, data: traderPayload(tChanged) }))
    ctx.check(typeof ts1?.backupPath === 'string' && ts1.backupPath.length > 0, '商人真实修改应落写前备份')
    const t1 = await traders()
    ctx.check(t1.traders[0].salesSum === t0.traders[0].salesSum + 1, '商人真实修改应读回新销售额')
    const t1Others = t1.traders.slice(1)
    ctx.check(JSON.stringify(t1Others) === JSON.stringify(t0.traders.slice(1)), '未改商人行应保持原值')
    ctx.check(JSON.stringify(t1.ragfair) === JSON.stringify(t0.ragfair), '未改跳蚤评分应保持原值')
    const tBackupId = (await backups())[0].id
    await ctx.evaluate(invoke('backup_restore', { id, backupId: tBackupId }))
    ctx.check(JSON.stringify(await traders()) === JSON.stringify(t0), '商人回撤后读回应完全一致')

    const evidence = { b0Count: b0.length, b1Count: b1.length, hs0, ts0, ss0, hs1, ts1 }
    await ctx.snapshot('b2-real-noop-cycle', evidence)
    return evidence
  }
}
