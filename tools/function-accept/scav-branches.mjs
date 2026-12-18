// Scav 装备/口袋的真实读取与删除写回；每笔写入都可从隔离档写前快照恢复。
// 不模拟点击；用于核对原版 Scav 页所调用的后端契约与备份链。
export default {
  name: 'scav-equipment-pockets',
  write: true,
  cases: [
    {
      name: '读取 Scav 装备槽与口袋目录，选定一个已装备的顶层物品作可逆删除夹具',
      run: async ({ api, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const data = await api.phxScav.load(id)
        if (!data) throw new Error('缺少 Scav 数据')
        const backups = await api.phxBackup.list(id)
        const target = data.equipment.find((x) => x.item && x.slot !== 'Pockets')
        if (!target) throw new Error('隔离档没有可测试的顶层 Scav 装备')
        state.scavInitial = structuredClone(data)
        state.scavTarget = { slot: target.slot, id: target.item.id, name: target.item.name }
        state.scavBackups = backups.length
        return {
          slots: data.equipment.length,
          occupied: data.equipment.filter((x) => x.item).length,
          pockets: data.pockets.length,
          pocketsName: data.pocketsName,
          target: state.scavTarget,
          backups: backups.length,
        }
      },
    },
    {
      name: '移除一件 Scav 装备：写前备份为当前态，目标槽清空而其他槽、口袋和 PMC 公开数据保持',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = state.scavInitial
        const target = state.scavTarget
        const pmcBefore = await api.phxChar.load(id)
        const saved = await api.phxScav.save(id, { ops: [{ op: 'removeItems', ids: [target.id] }] })
        const bid = String(saved?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(bid && rows[0].id === bid && rows.length <= Math.max(10, state.scavBackups + 1), ' Scav 删除应生成最新写前快照并保持轮换上限')
        assert(!rows.some((x, i) => i > 0 && x.id === bid), '最新写前快照应位于首行')
        const after = await api.phxScav.load(id)
        const expected = structuredClone(before)
        expected.equipment.find((x) => x.slot === target.slot).item = null
        assert(JSON.stringify(after) === JSON.stringify(expected), '仅目标装备槽应清空，其余 Scav 装备/口袋与名称应保持')
        const pmcAfter = await api.phxChar.load(id)
        assert(JSON.stringify(pmcAfter) === JSON.stringify(pmcBefore), 'Scav 删除不应改动 PMC')
        state.scavAfter = after
        state.scavBackup = bid
        return { backupId: bid, removedSlot: target.slot, removedId: target.id, occupiedBefore: before.equipment.filter((x) => x.item).length, occupiedAfter: after.equipment.filter((x) => x.item).length, pocketsKept: after.pockets.length }
      },
    },
    {
      name: '回档本次 Scav 删除的写前快照，装备槽与口袋逐字段回到初始，快照按原版语义被消费',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        await api.phxBackup.restore(id, state.scavBackup)
        const restored = await api.phxScav.load(id)
        assert(JSON.stringify(restored) === JSON.stringify(state.scavInitial), '回档后 Scav 公开数据应完全回到初始')
        const rows = await api.phxBackup.list(id)
        assert(!rows.some((x) => x.id === state.scavBackup) && rows.length <= 10, '选中的写前快照应被消费，且列表保持上限')
        return { restoredFrom: state.scavBackup, occupied: restored.equipment.filter((x) => x.item).length, pockets: restored.pockets.length, backups: rows.length }
      },
    },
  ],
}
