// 隔离档专用：--profile 6b2251434dd54816a8b923e1 --allow-write。
// 经 /src/lib/ipc.ts 的 phxTraders 调真实后端。按原版商人页的批量与手工操作组装/归一载荷，
// 断言经后端复读；前端事件绑定、HTML 输入与按钮可见性不在本套函数验收范围内。
export default {
  name: 'traders-original-branches',
  write: true,
  cases: [
    {
      name: '全部拉满：只有已解锁商人步进到各自上限并联动门槛/解锁标记；保留 SPT 5 新商人与未解锁行',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxTraders.load(id)
        assert(before.traders.length === 18, '基线应有 18 个商人')
        assert(before.traders.some((r) => r.maxLevel === 1), '应包含 SPT 5 新商人')
        const changed = []
        const expected = before.traders.map((original) => {
          const row = structuredClone(original)
          if (!row.unlocked) return row
          const start = { level: row.loyaltyLevel, sales: row.salesSum, standing: row.standing, unlocked: row.unlocked }
          const next = Math.min(row.maxLevel, Math.max(1, row.loyaltyLevel + (row.maxLevel - row.loyaltyLevel)))
          if (next === row.loyaltyLevel) return row
          row.loyaltyLevel = next
          const seg = row.levels[next - 1]
          if (seg) {
            const up = next >= start.level
            row.salesSum = Math.round(up ? Math.max(seg.minSalesSum, start.sales) : Math.min(seg.minSalesSum, start.sales))
            row.standing = up ? Math.max(seg.minStanding, start.standing) : Math.min(seg.minStanding, start.standing)
          }
          row.unlocked = next > 1 || start.unlocked
          changed.push(row.id)
          return row
        })
        assert(changed.length === 3, `基线应正好有 3 个已解锁且可升级的商人，实际 ${changed.length}`)
        const payload = {
          traders: expected.map((r) => ({ id: r.id, loyaltyLevel: Math.min(r.maxLevel, Math.max(1, r.loyaltyLevel)), salesSum: Math.max(0, Math.trunc(r.salesSum)), standing: r.standing, unlocked: r.unlocked })),
          ragfair: before.ragfair.rating
        }
        const result = await api.phxTraders.save(id, payload)
        assert(result && result.backupPath, 'traders_save 应返回写前备份路径')
        const after = await api.phxTraders.load(id)
        assert(after.traders.length === before.traders.length, '保存不应增删商人')
        for (const want of expected) {
          const got = after.traders.find((r) => r.id === want.id)
          assert(got, `商人 ${want.id} 应仍在`)
          assert(got.loyaltyLevel === want.loyaltyLevel && got.salesSum === want.salesSum && got.standing === want.standing && got.unlocked === want.unlocked, `${want.id} 应等于原版联动结果 ${JSON.stringify({ level: want.loyaltyLevel, sales: want.salesSum, standing: want.standing, unlocked: want.unlocked })}，实际 ${JSON.stringify({ level: got.loyaltyLevel, sales: got.salesSum, standing: got.standing, unlocked: got.unlocked })}`)
        }
        assert(after.ragfair.rating === before.ragfair.rating, '跳蚤评分应保持')
        return { changed: after.traders.filter((r) => { const o = before.traders.find((x) => x.id === r.id); return o.unlocked !== r.unlocked || o.loyaltyLevel !== r.loyaltyLevel || o.standing !== r.standing || o.salesSum !== r.salesSum }).map((r) => `${r.nickname || r.englishName}:L${r.loyaltyLevel}:${r.standing}:unlocked=${r.unlocked}`), keptLocked: after.traders.filter((r) => !before.traders.find((x) => x.id === r.id).unlocked).length, backupPath: result.backupPath }
      }
    },
    {
      name: '手工声望与跳蚤评分：声望降到二级门槛后等级反推为 2，评分下限 −20；其它商人保持上一态',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxTraders.load(id)
        const target = before.traders.find((r) => r.nickname === 'Therapist' || r.englishName === 'Therapist')
        assert(target && target.loyaltyLevel === 4, '上一用例应已将治疗师拉到 4 级')
        target.standing = 0.65
        let matched = 0
        for (let i = 0; i < target.levels.length; i++) {
          if (target.standing >= target.levels[i].minStanding && target.salesSum >= target.levels[i].minSalesSum) matched = i + 1
        }
        assert(matched === 2, '0.65 声望、原销售额应命中第二级')
        if (matched > 0) target.loyaltyLevel = matched
        const rating = Math.max(-20, -30)
        const payload = { traders: before.traders.map((r) => ({ id: r.id, loyaltyLevel: r.loyaltyLevel, salesSum: r.salesSum, standing: r.standing, unlocked: r.unlocked })), ragfair: rating }
        const result = await api.phxTraders.save(id, payload)
        assert(result && result.backupPath, '手工保存应返回写前备份')
        const after = await api.phxTraders.load(id)
        const got = after.traders.find((r) => r.id === target.id)
        assert(got.loyaltyLevel === 2 && got.standing === 0.65 && got.salesSum === target.salesSum && got.unlocked === true, '治疗师应为二级、声望 0.65，销售额/解锁不变')
        assert(after.ragfair.rating === -20, '评分下限 −20 应生效')
        for (const old of before.traders.filter((r) => r.id !== target.id)) {
          const other = after.traders.find((r) => r.id === old.id)
          assert(other.loyaltyLevel === old.loyaltyLevel && other.salesSum === old.salesSum && other.standing === old.standing && other.unlocked === old.unlocked, `其它商人 ${old.id} 应保持上一态`)
        }
        return { therapist: { level: got.loyaltyLevel, standing: got.standing, sales: got.salesSum, unlocked: got.unlocked }, ragfair: after.ragfair.rating, backupPath: result.backupPath }
      }
    }
  ]
}
