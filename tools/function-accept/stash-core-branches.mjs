// 仓库页原版常用写回：货币、加物品、删除、失败批次不落半截；每组独立回档。
export default {
  name: 'stash-core-write-branches',
  write: true,
  cases: [
    {
      name: '读取隔离仓库基线：货币、顶层物品、可添加目录及备份',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const stash = await api.phxStash.load(id)
        assert(stash && stash.items.length > 0 && stash.addable.length > 0, '仓库应返回物品与可添加模板')
        const backups = await api.phxBackup.list(id)
        state.stashInitial = stash
        state.stashRows = backups
        state.stashItem = stash.addable.find((x) => x.w === 1 && x.h === 1) || stash.addable[0]
        state.stashVictim = stash.items.find((x) => !x.isContainer) || stash.items[0]
        return { rubles: stash.rubles, dollars: stash.dollars, euros: stash.euros, bonusRows: stash.bonusRows, items: stash.items.length, addable: stash.addable.length, backups: backups.length, chosenAdd: { tpl: state.stashItem.tpl, name: state.stashItem.name, w: state.stashItem.w, h: state.stashItem.h, stack: state.stashItem.stack }, chosenRemove: { id: state.stashVictim.id, name: state.stashVictim.name } }
      },
    },
    {
      name: '加卢布 1000：精确增加、其他币种和仓库物品保持，快照在变更前且可回档',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.stashInitial
        const rub = '5449016a4bdc2d6f028b456f'
        const result = await api.phxStash.save(id, { ops: [{ op: 'addMoney', tpl: rub, amount: 1000 }] })
        const bid = String(result?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        try {
          assert(bid && (await api.phxBackup.list(id))[0]?.id === bid, '加钱应返回最新写前快照标识')
          const after = await api.phxStash.load(id)
          assert(after.rubles === initial.rubles + 1000, '卢布应精确增加 1000')
          assert(after.dollars === initial.dollars && after.euros === initial.euros, '其他币种不应变化')
          assert(JSON.stringify(after.items.filter((x) => x.tpl !== rub)) === JSON.stringify(initial.items.filter((x) => x.tpl !== rub)), '非货币物品不应变化')
          return { before: initial.rubles, after: after.rubles, backupId: bid }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后仓库应逐字段恢复基线')
        }
      },
    },
    {
      name: '添加两件一乘一物品：实际总数量增加、生成新快照，回档复原',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.stashInitial
        const item = state.stashItem
        const units = (s) => s.items.filter((x) => x.tpl === item.tpl).reduce((n, x) => n + x.count, 0)
        const beforeUnits = units(initial)
        const result = await api.phxStash.save(id, { ops: [{ op: 'addItem', tpl: item.tpl, count: 2 }] })
        const bid = String(result?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        let afterUnits = 0
        try {
          assert(bid && (await api.phxBackup.list(id))[0]?.id === bid, '加物品应返回最新写前快照标识')
          const after = await api.phxStash.load(id)
          afterUnits = units(after)
          assert(afterUnits === beforeUnits + 2, '目标物品总件数应精确增加 2')
          assert(after.rubles === initial.rubles, '加物品不应扣钱')
          return { tpl: item.tpl, name: item.name, beforeUnits, afterUnits, backupId: bid }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后仓库应逐字段恢复基线')
        }
      },
    },
    {
      name: '删除一件仓库物品：目标消失、其他公开物品保持，回档恢复',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.stashInitial
        const victim = state.stashVictim
        const result = await api.phxStash.save(id, { ops: [{ op: 'removeItems', ids: [victim.id] }] })
        const bid = String(result?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        try {
          assert(bid && (await api.phxBackup.list(id))[0]?.id === bid, '删除应返回最新写前快照标识')
          const after = await api.phxStash.load(id)
          assert(!after.items.some((x) => x.id === victim.id), '被删物品不应出现在仓库公开行')
          assert(JSON.stringify(after.equipment) === JSON.stringify(initial.equipment) && JSON.stringify(after.pockets) === JSON.stringify(initial.pockets), '删除仓库物品不应改动装备或口袋')
          assert(after.rubles === initial.rubles, '删除仓库物品不应改动货币')
          return { removed: victim.id, name: victim.name, itemsBefore: initial.items.length, itemsAfter: after.items.length, backupId: bid }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后仓库应逐字段恢复基线')
        }
      },
    },
    {
      name: '多操作批次中途报错：不写盘、不产生虚假的写前备份，隔离档与基线逐字段相同',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.stashInitial
        let error = ''
        const rowsBefore = await api.phxBackup.list(id)
        try {
          await api.phxStash.save(id, { ops: [{ op: 'addMoney', tpl: '5449016a4bdc2d6f028b456f', amount: 1000 }, { op: 'addItem', tpl: '__unknown_item_tpl__', count: 1 }] })
        } catch (e) { error = String(e) }
        assert(error.includes('未知物品模板'), '批次应因未知物品模板报错')
        const rows = await api.phxBackup.list(id)
        const after = await api.phxStash.load(id)
        assert(JSON.stringify(after) === JSON.stringify(initial), '失败批次不应留下已加钱等半截状态')
        assert(JSON.stringify(rows) === JSON.stringify(rowsBefore), '失败批次不应生成或删除任何备份')
        return { error, profileUnchanged: true, backupRowsUnchanged: true }
      },
    },
  ],
}
