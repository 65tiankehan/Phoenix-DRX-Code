// 原版图鉴/检视页的只读目录、全部标为已检视、重复执行幂等与回档。
export default {
  name: 'encyclopedia-examine-all',
  write: true,
  cases: [
    {
      name: '读取图鉴目录和检视进度，记录当前档与写前备份位置',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const status = await api.phxExamine.status()
        const catalog = await api.phxEncyclopedia.catalog()
        assert(catalog && catalog.items.length > 0 && catalog.categories.length > 0, '图鉴应可读取分类和物品目录')
        assert(status.total > 0 && status.examined >= 0 && status.remaining === Math.max(0, status.total - status.examined), '检视统计口径应自洽')
        assert(status.remaining > 0, '此写回夹具需要隔离档仍有未检视物品')
        state.examineInitial = status
        state.examineCatalog = { items: catalog.items.length, categories: catalog.categories.length, orphans: catalog.orphans }
        state.examineBackups = await api.phxBackup.list(id)
        return { status, catalog: state.examineCatalog, backups: state.examineBackups.length }
      },
    },
    {
      name: '全部标为已检视：返回本次写前快照，进度清零且原版角色公开数据保持',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = state.examineInitial
        const charBefore = await api.phxChar.load(id)
        const backupPath = await api.phxExamine.all()
        assert(typeof backupPath === 'string' && backupPath.length > 0, '存在未检视项时应写入并返回备份路径')
        const bid = backupPath.split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(rows[0]?.id === bid && rows.length <= 10, '应保留最新写前快照且总数不超过上限')
        const after = await api.phxExamine.status()
        assert(after.remaining === 0 && after.examined >= before.total && after.examined > before.examined, '全部检视后不应有剩余项')
        const charAfter = await api.phxChar.load(id)
        assert(JSON.stringify(charAfter) === JSON.stringify(charBefore), '整书补标不应改动角色公开字段')
        state.examineBackup = bid
        state.examineDone = after
        return { backupId: bid, before, after, backups: rows.length }
      },
    },
    {
      name: '再次全部标为已检视是幂等空操作：不写盘、不产生新快照',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const rowsBefore = await api.phxBackup.list(id)
        const again = await api.phxExamine.all()
        assert(again === null, '已无剩余项时原版命令应返回空备份路径')
        const rowsAfter = await api.phxBackup.list(id)
        assert(JSON.stringify(rowsAfter) === JSON.stringify(rowsBefore), '幂等空操作不应轮换或增加备份')
        const status = await api.phxExamine.status()
        assert(JSON.stringify(status) === JSON.stringify(state.examineDone), '检视进度应保持不变')
        return { secondSaveBackup: again, status, unchangedBackups: rowsAfter.length }
      },
    },
    {
      name: '回档全部检视前的写前快照：进度与图鉴目录回到初始，快照被消费',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        await api.phxBackup.restore(id, state.examineBackup)
        const status = await api.phxExamine.status()
        const catalog = await api.phxEncyclopedia.catalog()
        assert(JSON.stringify(status) === JSON.stringify(state.examineInitial), '回档后检视统计应恢复初始')
        assert(catalog.items.length === state.examineCatalog.items && catalog.categories.length === state.examineCatalog.categories, '回档后图鉴目录仍一致')
        const rows = await api.phxBackup.list(id)
        assert(!rows.some((x) => x.id === state.examineBackup) && rows.length <= 10, '选中的写前快照应被消费，列表不超上限')
        return { restoredFrom: state.examineBackup, status, backups: rows.length }
      },
    },
  ],
}
