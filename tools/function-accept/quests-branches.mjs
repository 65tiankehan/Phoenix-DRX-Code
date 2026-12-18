// 隔离档专用：--profile 6b2251434dd54816a8b923e1 --allow-write。
// 经 /src/lib/ipc.ts 的 phxQuests 调真实后端，按原版任务页「补齐缺失」「标记全部完成」「单项改状态」
// 组装全量行。只验证数据链与规则，不把经函数调用记作菜单/弹窗/防抖计时器已点击验收。
export default {
  name: 'quests-original-branches',
  write: true,
  cases: [
    {
      name: '补齐缺失：把后端清点的全部缺失任务以返回状态追加保存，原任务不丢、重复保存不重复追加',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxQuests.load(id)
        assert(before.rows.length === 23 && before.missing.length === 782, '基线应为已有 23、缺失 782')
        const expected = new Map(before.rows.map((r) => [r.qid, r.status]))
        for (const r of before.missing) expected.set(r.qid, r.status)
        const payload = [...before.rows, ...before.missing].map((r) => ({ qid: r.qid, status: r.status }))
        const result = await api.phxQuests.save(id, { rows: payload })
        assert(result && result.backupPath, '补齐保存应返回写前备份')
        const after = await api.phxQuests.load(id)
        assert(after.rows.length === expected.size, `补齐后应有 ${expected.size} 条，实际 ${after.rows.length}`)
        assert(new Set(after.rows.map((r) => r.qid)).size === after.rows.length, '补齐后不得有重复 qid')
        assert(after.missing.length === 0, '补齐后缺失清单应为空')
        for (const r of after.rows) assert(expected.get(r.qid) === r.status, `补齐后 ${r.qid} 应为 ${expected.get(r.qid)}，实际 ${r.status}`)
        const second = await api.phxQuests.save(id, { rows: after.rows.map((r) => ({ qid: r.qid, status: r.status })) })
        assert(second && second.backupPath, '原样重复保存也应返回写前备份')
        const again = await api.phxQuests.load(id)
        assert(again.rows.length === expected.size && new Set(again.rows.map((r) => r.qid)).size === again.rows.length, '重复保存不得重复追加')
        return { before: before.rows.length, added: expected.size - before.rows.length, after: again.rows.length, idempotentWriteBackup: second.backupPath, backupPath: result.backupPath }
      }
    },
    {
      name: '标记全部完成：含补入行的全部任务改为 Success 并复读，行数不增不减',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxQuests.load(id)
        assert(before.rows.length === 805, '上一用例应已补齐到 805 条')
        const needChange = before.rows.filter((r) => r.status !== 'Success').length
        assert(needChange > 0, '应存在非成功任务可改')
        const result = await api.phxQuests.save(id, { rows: before.rows.map((r) => ({ qid: r.qid, status: 'Success' })) })
        assert(result && result.backupPath, '全部完成应返回写前备份')
        const after = await api.phxQuests.load(id)
        assert(after.rows.length === before.rows.length && after.rows.length === 805, '全完成不应增删行')
        const remaining = after.rows.filter((r) => r.status !== 'Success')
        assert(remaining.length === 0, `全部完成后仍非成功 ${remaining.length} 条`)
        assert(after.rows.every((r, i) => r.qid === before.rows[i].qid), '全完成不应改变原顺序/qid')
        return { changed: needChange, allSuccess: after.rows.length, backupPath: result.backupPath }
      }
    },
    {
      name: '单项改为失败：只变指定任务，其余 804 条保持成功，备份路径可定位',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxQuests.load(id)
        assert(before.rows.every((r) => r.status === 'Success'), '上一用例应全部成功')
        const target = before.rows[0].qid
        const payload = before.rows.map((r) => ({ qid: r.qid, status: r.qid === target ? 'Fail' : r.status }))
        const result = await api.phxQuests.save(id, { rows: payload })
        assert(result && result.backupPath, '单项改状态应返回写前备份')
        const after = await api.phxQuests.load(id)
        const targetRow = after.rows.find((r) => r.qid === target)
        assert(targetRow && targetRow.status === 'Fail', '指定任务应变为失败')
        assert(after.rows.filter((r) => r.status !== 'Success').length === 1, '只应有 1 条非成功')
        assert(after.rows.length === 805, '行数应保持 805')
        return { target, status: targetRow.status, othersSuccess: 804, backupPath: result.backupPath }
      }
    }
  ]
}
