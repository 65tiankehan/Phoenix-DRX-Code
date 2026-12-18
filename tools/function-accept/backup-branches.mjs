// 只在哈希核对过的隔离档运行；经 ipc.ts 的 phxHealth/phxBackup 调真实后端。
// 用可逆的头部健康值变化产生已知快照，验证原版备份页的列表、单份删除、回档与保留上限。
// 不点击确认框；PhxDialog 的确认/取消和按钮接线仍需真实 DOM 验收。
export default {
  name: 'backup-original-branches',
  write: true,
  cases: [
    {
      name: '备份列表：标识合法、按时间倒序、同一毫秒准确换算，不超过保留上限 10',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const rows = await api.phxBackup.list(id)
        assert(Array.isArray(rows) && rows.length > 0, '隔离档应已有测试备份')
        assert(rows.length <= 10, `列表不应超过 10 份，实际 ${rows.length}`)
        for (let i = 0; i < rows.length; i++) {
          const row = rows[i]
          assert(/^\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z$/.test(row.id), `备份标识格式不符: ${row.id}`)
          const [y, mo, d, h, mi, s, ms] = row.id.slice(0, -1).split(/[-T]/)
          const expected = Date.UTC(+y, +mo - 1, +d, +h, +mi, +s, +ms)
          assert(row.timeMs === expected, `timeMs 应为 ${expected}，实际 ${row.timeMs}`)
          if (i > 0) assert(rows[i - 1].timeMs >= row.timeMs && rows[i - 1].id > row.id, '应按时间与标识倒序排列')
        }
        state.beforeIds = rows.map((r) => r.id)
        return { count: rows.length, newest: rows[0], oldest: rows[rows.length - 1] }
      }
    },
    {
      name: '三次保存轮换头部当前值 35→34→35→34：每笔写前快照准确，超 10 份后旧份被清理',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const values = [34, 35, 34]
        const created = []
        for (const value of values) {
          const before = await api.phxHealth.load(id)
          assert(before.pmc.head.current !== value, `保存前头部不应已是 ${value}`)
          const expected = structuredClone(before)
          expected.pmc.head.current = value
          const result = await api.phxHealth.save(id, expected)
          assert(result && result.backupPath, '健康保存应返回写前备份路径')
          const backupId = String(result.backupPath).split(/[\\/]/).pop().replace(/\.json$/, '')
          const rows = await api.phxBackup.list(id)
          assert(rows.length <= 10, `每笔保存后备份不应超过 10 份，实际 ${rows.length}`)
          assert(rows.some((r) => r.id === backupId), `刚返回的备份 ${backupId} 应出现在列表`)
          if (state.beforeIds.includes(backupId)) assert(!rows.some((r) => r.id === backupId), '同一毫秒标识意外碰撞')
          const after = await api.phxHealth.load(id)
          assert(after.pmc.head.current === value, `保存后头部当前值应为 ${value}`)
          created.push({ backupId, value })
        }
        // 三次保存后的最新两份：B2 是值为 35 的中间态，B1 是值为 34 的中间态。
        assert(created[0].value === 34 && created[2].value === 34, '应生成两次 34 与一次 35 的已知快照')
        state.created = created
        const rows = await api.phxBackup.list(id)
        const trimHappened = state.beforeIds.some((oldId) => !rows.some((r) => r.id === oldId))
        assert(rows.length === 10 || !trimHappened, '达到上限后旧备份应被清理')
        return { backupsCreated: created, count: rows.length, trimmed: state.beforeIds.filter((x) => !rows.some((r) => r.id === x)) }
      }
    },
    {
      name: '删除单份备份：只移除选中的最新中间态快照，列表其余项与当前档案值保持；非法标识被拒绝',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const target = state.created[2].backupId
        assert(!state.beforeIds.includes(target), '待删目标应是本轮新生成的备份')
        const beforeRows = await api.phxBackup.list(id)
        const before = await api.phxHealth.load(id)
        await api.phxBackup.delete(id, target)
        const afterRows = await api.phxBackup.list(id)
        assert(afterRows.length === beforeRows.length - 1, '删除后列表应正好少一份')
        assert(afterRows.every((r) => beforeRows.some((b) => b.id === r.id) && r.id !== target), '其余备份标识应原样保留')
        const after = await api.phxHealth.load(id)
        assert(JSON.stringify(after) === JSON.stringify(before), '删除备份不应改动当前档案')
        let rejected = false
        try { await api.phxBackup.delete(id, '../6b2251434dd54816a8b923e1') } catch (error) { rejected = /备份标识不合法/.test(String(error)) }
        assert(rejected, '路径穿越式备份标识应被后端拒绝')
        assert((await api.phxBackup.list(id)).length === afterRows.length, '非法删除后列表应不变')
        state.remainingRows = afterRows.map((r) => r.id)
        return { deleted: target, remaining: afterRows.length, rejectedInvalidId: true }
      }
    },
    {
      name: '回档到第一笔保存前快照：当前态先另存、选中份被消耗、健康值回到初始状态',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const target = state.created[0].backupId
        const before = await api.phxHealth.load(id)
        assert(before.pmc.head.current === 34, '回档前应处于最后一笔中间态 34')
        assert(state.remainingRows.includes(target), '目标快照不应在上一用例被误删')
        await api.phxBackup.restore(id, target)
        const after = await api.phxHealth.load(id)
        assert(after.pmc.head.current === 35, `回档后头部应恢复 35，实际 ${after.pmc.head.current}`)
        assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), '回档不应改变 Scav 基线')
        const rows = await api.phxBackup.list(id)
        assert(!rows.some((r) => r.id === target), '已消耗的选中快照应从列表移除')
        assert(rows.some((r) => !state.remainingRows.includes(r.id)), '回档前应把被覆盖态另存为新备份')
        assert(rows.length <= 10, '回档后备份仍不应超过保留上限')
        return { restoredFrom: target, pmcHead: after.pmc.head.current, remaining: rows.length, newest: rows[0] }
      }
    }
  ]
}
