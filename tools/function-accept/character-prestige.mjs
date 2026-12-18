// 在核对过 SHA-256 的隔离档运行；经 ipc.ts 的 phxChar / phxBackup 调真实后端。
// 验证转生准备/取消的规则、备份、幂等性与到顶边界；不触发服务器转生，也不点击确认框。
export default {
  name: 'character-prestige-functions',
  write: true,
  cases: [
    {
      name: '准备前的只读事实与非法档位：不写入、不新增备份',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxChar.load(id)
        assert(before && Number.isInteger(before.prestigeMax) && before.prestigeMax > 0, '该隔离服应读到转生档位表')
        assert(before.prestigePending === null, '用例起点应为没有待执行转生')
        assert(Number.isInteger(before.pmc.prestige) && before.pmc.prestige < before.prestigeMax, '用例起点应在可准备范围')
        const rows = await api.phxBackup.list(id)
        assert(rows.length > 0, '应有可回档的原始备份')
        for (const level of [0, before.pmc.prestige + 2, before.prestigeMax + 1, -1]) {
          let message = ''
          try { await api.phxChar.prestigePrepare(id, level) } catch (error) { message = String(error?.message ?? error) }
          assert(message.includes('只能准备下一档') && message.includes(`目标必须是 ${before.pmc.prestige + 1} 级`), `档位 ${level} 应被拒绝并说明下一档，实际：${message}`)
        }
        const after = await api.phxChar.load(id)
        assert(JSON.stringify(after) === JSON.stringify(before), '被拒绝的准备不应改动角色数据')
        const afterRows = await api.phxBackup.list(id)
        assert(JSON.stringify(afterRows) === JSON.stringify(rows), '被拒绝的准备不应生成或清理备份')
        state.initial = before
        state.initialRows = rows.map((r) => r.id)
        return { max: before.prestigeMax, current: before.pmc.prestige, records: before.prestigeRecords, rejectedLevels: 4, backups: rows.length }
      }
    },
    {
      name: '准备下一档：只写待执行标记，返回写前备份，当前等级与已完成记录不变',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const level = state.initial.pmc.prestige + 1
        const result = await api.phxChar.prestigePrepare(id, level)
        assert(result.level === level, `返回档位应为 ${level}`)
        const bid = String(result.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(/^\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z$/.test(bid), '应返回写前备份路径')
        const afterRows = await api.phxBackup.list(id)
        assert(afterRows.some((r) => r.id === bid), '返回的写前备份应出现在列表')
        assert(afterRows.length <= 10, '写后备份不应超过保留上限')
        const after = await api.phxChar.load(id)
        assert(after.prestigePending === level, `待执行档位应为 ${level}`)
        assert(after.pmc.prestige === state.initial.pmc.prestige, '准备转生不应直接改当前等级')
        assert(after.prestigeRecords === state.initial.prestigeRecords, '准备转生不应伪造已完成记录')
        const withoutPending = (value) => {
          const copy = structuredClone(value)
          delete copy.prestigePending
          return copy
        }
        assert(JSON.stringify(withoutPending(after)) === JSON.stringify(withoutPending(state.initial)), '除待执行档位外，角色公开返回应保持一致')
        state.prepareBackupId = bid
        return { preparedLevel: result.level, backupId: bid, pending: after.prestigePending, currentStill: after.pmc.prestige, rows: afterRows.length }
      }
    },
    {
      name: '取消待执行转生：先备份再将标记清空，角色回到准备前；再次取消无写入',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxChar.load(id)
        assert(before.prestigePending === state.initial.pmc.prestige + 1, '取消前应存在上一用例的待执行标记')
        const backupPath = await api.phxChar.prestigeCancel(id)
        const bid = String(backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid && /^\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z$/.test(bid), '取消应返回写前备份路径')
        const rows = await api.phxBackup.list(id)
        assert(rows.some((r) => r.id === bid), '取消前快照应出现在列表')
        assert(rows.length <= 10, '取消后备份不应超过保留上限')
        const after = await api.phxChar.load(id)
        assert(after.prestigePending === null, '取消后待执行档位应为空')
        assert(JSON.stringify(after) === JSON.stringify(state.initial), '取消后角色公开数据应回到准备前')
        const again = await api.phxChar.prestigeCancel(id)
        assert(again === null, '没有待执行标记时应返回空路径')
        const afterAgain = await api.phxBackup.list(id)
        assert(afterAgain.length === rows.length && afterAgain.every((r, i) => r.id === rows[i].id), '幂等取消不应改动备份')
        assert(JSON.stringify(await api.phxChar.load(id)) === JSON.stringify(after), '幂等取消不应改动角色')
        state.cancelBackupId = bid
        return { cancelBackupId: bid, previousPending: before.prestigePending, pendingNow: after.prestigePending, secondCancelNoWrite: true }
      }
    },
    {
      name: '到顶边界：保存到满级后拒绝再准备，失败不改档；回档恢复原始字节',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const max = state.initial.prestigeMax
        const atTop = structuredClone(state.initial.pmc)
        atTop.prestige = max
        const saved = await api.phxChar.save(id, { pmc: atTop, scav: structuredClone(state.initial.scav) })
        assert(saved && saved.backupPath, '满级夹具保存应返回写前备份')
        const top = await api.phxChar.load(id)
        assert(top.pmc.prestige === max && top.prestigePending === null, '夹具应已保存为无待执行标记的满级角色')
        const rows = await api.phxBackup.list(id)
        let message = ''
        try { await api.phxChar.prestigePrepare(id, max + 1) } catch (error) { message = String(error?.message ?? error) }
        assert(message.includes('已经到顶') && message.includes(`上限 ${max} 档`), `满级再准备应被拒绝，实际：${message}`)
        assert(JSON.stringify(await api.phxChar.load(id)) === JSON.stringify(top), '已到顶的拒绝不应改动角色')
        assert(JSON.stringify(await api.phxBackup.list(id)) === JSON.stringify(rows), '已到顶的拒绝不应生成或清理备份')
        await api.phxBackup.restore(id, state.prepareBackupId)
        const restored = await api.phxChar.load(id)
        assert(JSON.stringify(restored) === JSON.stringify(state.initial), '回档后角色应回到初始状态')
        assert((await api.phxBackup.list(id)).length <= 10, '回档后备份不应超过保留上限')
        return { savedAtTop: saved.backupPath, rejectedTarget: max + 1, message, restoredFrom: state.prepareBackupId, pending: restored.prestigePending, current: restored.pmc.prestige }
      }
    }
  ]
}
