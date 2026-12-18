// 隔离档专用：--profile 6b2251434dd54816a8b923e1 --allow-write。
// 经 /src/lib/ipc.ts 的 phxHideout 调真实后端；按原版「全部拉满 / 添加全部配方 / 单项取消配方」
// 组装载荷并复读。基线没有进行中的生产，本次不凭空造生产条目；父子联动和按钮接线由页面测试覆盖。
export default {
  name: 'hideout-original-branches',
  write: true,
  cases: [
    {
      name: '全部拉满：所有已知区域逐项升到各自上限（旧版 type 21 上限 0），不误删数据库外旧区域',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxHideout.load(id)
        assert(before.areas.length === 27, '基线应返回 27 个可管理区域')
        const legacy = before.areas.find((a) => a.type === 21)
        assert(legacy && legacy.maxLevel === 0, '旧版区域 21 应保留且上限为 0')
        const payloadAreas = before.areas.map((a) => ({ type: a.type, level: a.maxLevel }))
        const result = await api.phxHideout.save(id, { areas: payloadAreas, unlocked: before.recipes.filter((r) => r.added).map((r) => r.id), crafts: [] })
        assert(result && result.backupPath, '全部拉满应返回写前备份')
        const after = await api.phxHideout.load(id)
        assert(after.areas.length === 27, '保存不应增删可管理区域')
        for (const old of before.areas) {
          const got = after.areas.find((a) => a.type === old.type)
          assert(got && got.level === old.maxLevel, `区域 ${old.type}(${old.name}) 应到自身上限 ${old.maxLevel}，实际 ${got?.level}`)
        }
        return { maxed: after.areas.length, areaSample: after.areas.slice(0, 5).map((a) => `${a.type}:${a.level}/${a.maxLevel}`), backupPath: result.backupPath }
      }
    },
    {
      name: '添加全部配方：254 个生产配方全部写入解锁清单并复读，区域等级保持上一态',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxHideout.load(id)
        assert(before.recipes.length === 254 && before.recipes.every((r) => !r.added), '基线应有 254 个未解锁配方')
        const want = new Set(before.recipes.map((r) => r.id))
        const result = await api.phxHideout.save(id, { areas: before.areas.map((a) => ({ type: a.type, level: a.level })), unlocked: before.recipes.map((r) => r.id), crafts: [] })
        assert(result && result.backupPath, '添加全部配方应返回写前备份')
        const after = await api.phxHideout.load(id)
        assert(after.recipes.length === 254 && after.recipes.every((r) => r.added && want.has(r.id)), '254 个配方应全部标记已解锁')
        for (const old of before.areas) assert(after.areas.find((a) => a.type === old.type).level === old.level, `区域 ${old.type} 应保持上一态等级`)
        return { unlocked: after.recipes.filter((r) => r.added).length, backupPath: result.backupPath }
      }
    },
    {
      name: '单项取消已解锁配方：只移除指定一项，其余 253 项保持解锁',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxHideout.load(id)
        assert(before.recipes.length === 254 && before.recipes.every((r) => r.added), '上一用例应已全部解锁')
        const first = before.recipes[0]
        first.added = false
        const kept = before.recipes.filter((r) => r.added).map((r) => r.id)
        assert(kept.length === 253 && !kept.includes(first.id), '取消后应仅保留其余 253 项')
        const result = await api.phxHideout.save(id, { areas: before.areas.map((a) => ({ type: a.type, level: a.level })), unlocked: kept, crafts: [] })
        assert(result && result.backupPath, '单项取消应返回写前备份')
        const after = await api.phxHideout.load(id)
        assert(after.recipes.find((r) => r.id === first.id).added === false, '指定配方应已取消')
        assert(after.recipes.filter((r) => r.added).length === 253, '应保持其余 253 项解锁')
        assert(after.recipes.filter((r) => r.added).every((r) => r.id !== first.id && kept.includes(r.id)), '其余解锁集合应完全一致')
        return { removed: `${first.id} ${first.name}`, stillUnlocked: 253, backupPath: result.backupPath }
      }
    }
  ]
}
