// 预设页「套装军械库」：读真实库解析、只入武器、整套入库、错误入参不改档、每笔回档。
export default {
  name: 'arsenal-sets',
  write: true,
  cases: [
    {
      name: '读取 12 套军械库并解析真实数据库，记录仓库与备份基线',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const sets = await api.phxArsenal.load()
        assert(sets.length === 12, '原版配置应有 12 套军械库')
        assert(sets.every((s) => s.resolvable && s.weapon?.name), '12 套均应可解析且带武器名称')
        const stash = await api.phxStash.load(id)
        const rows = await api.phxBackup.list(id)
        state.arsenalInitial = stash
        state.arsenalRows = rows
        state.arsenalSet = sets.at(-1)
        return { sets: sets.length, names: sets.map((s) => `${s.id}:${s.weapon.name}+${s.pieces.length}件`) , items: stash.items.length, backups: rows.length }
      },
    },
    {
      name: '未知套装在写盘前被拒绝：报错、仓库不变、备份列表不变',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        let error = ''
        try { await api.phxArsenal.apply('__missing_arsenal_set__', true) } catch (e) { error = String(e) }
        assert(error.includes('查无该套装'), '未知套装应返回明确错误')
        const stash = await api.phxStash.load(id)
        const rows = await api.phxBackup.list(id)
        assert(JSON.stringify(stash) === JSON.stringify(state.arsenalInitial), '拒绝未知套装不应改动仓库')
        assert(JSON.stringify(rows) === JSON.stringify(state.arsenalRows), '拒绝未知套装不应产生备份')
        return { error, untouched: true }
      },
    },
    {
      name: '只入武器：新增顶层物品、写前快照指向变更前，回档恢复仓库全貌',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const set = state.arsenalSet
        const before = state.arsenalInitial.items.length
        const backupPath = await api.phxArsenal.apply(set.id, true)
        assert(typeof backupPath === 'string' && backupPath.length > 0, '武器入库应返回写前备份')
        const bid = backupPath.split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(rows[0]?.id === bid && rows.length <= 10, '最新写前备份应在首行')
        const after = await api.phxStash.load(id)
        const delta = after.items.length - before
        assert(delta > 0, '只入武器后顶层物品数应增加')
        assert(after.rubles === state.arsenalInitial.rubles && after.equipment.length === state.arsenalInitial.equipment.length, '军械库只入仓库，不改钱或装备槽')
        await api.phxBackup.restore(id, bid)
        const restored = await api.phxStash.load(id)
        assert(JSON.stringify(restored) === JSON.stringify(state.arsenalInitial), '回档后仓库全量应逐字段复原')
        state.arsenalWeaponDelta = delta
        return { set: set.id, weapon: set.weapon.name, backupId: bid, topLevelDelta: delta, restored: restored.items.length }
      },
    },
    {
      name: '整套入库：同时添加武器与可解析防具，增量大于只入武器，写前快照可回档',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const set = state.arsenalSet
        const before = state.arsenalInitial.items.length
        const backupPath = await api.phxArsenal.apply(set.id, false)
        assert(typeof backupPath === 'string' && backupPath.length > 0, '整套入库应返回写前备份')
        const bid = backupPath.split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(rows[0]?.id === bid && rows.length <= 10, '整套入库的最新写前备份应在首行')
        const after = await api.phxStash.load(id)
        const delta = after.items.length - before
        assert(delta > state.arsenalWeaponDelta, '整套入库应比只入武器增加更多顶层件')
        assert(after.rubles === state.arsenalInitial.rubles, '入库不扣款')
        await api.phxBackup.restore(id, bid)
        const restored = await api.phxStash.load(id)
        assert(JSON.stringify(restored) === JSON.stringify(state.arsenalInitial), '整套回档后仓库全量应逐字段复原')
        const rowsAfter = await api.phxBackup.list(id)
        assert(!rowsAfter.some((x) => x.id === bid) && rowsAfter.length <= 10, '回档应消费选中快照且保持上限')
        return { set: set.id, backupId: bid, weaponDelta: state.arsenalWeaponDelta, fullDelta: delta, restored: restored.items.length, backups: rowsAfter.length }
      },
    },
  ],
}
