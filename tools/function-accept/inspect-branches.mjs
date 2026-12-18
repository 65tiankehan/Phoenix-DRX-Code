// 只读清点原版整页可批量验收的数据面；不点击、不写盘、不产生备份。
export default {
  name: 'readonly-branch-inventory',
  write: false,
  cases: [
    {
      name: '技能双侧及武器熟练清点',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const d = await api.phxSkills.load(id)
        assert(d && d.pmc && d.scav, 'skills_load 返回双侧')
        const side = (s) => ({
          common: s.common.length,
          masteringCount: s.mastering.length,
          bots: [...s.common, ...s.mastering].filter((r) => r.bot).map((r) => `${r.id}:${r.progress}/${r.cap}`),
          fractional: [...s.common, ...s.mastering].filter((r) => !Number.isInteger(r.progress)).map((r) => `${r.id}:${r.progress}`),
          commonIds: s.common.map((r) => r.id),
          mastering: s.mastering.map((r) => `${r.id}:${r.name}:${r.progress}/${r.cap}`),
          caps: [...new Set([...s.common, ...s.mastering].filter((r) => !r.bot).map((r) => r.cap))],
          sample: [...s.common, ...s.mastering].filter((r) => !r.bot).slice(0, 4).map((r) => `${r.id}:${r.name}:${r.progress}/${r.cap}`)
        })
        return { pmc: side(d.pmc), scav: side(d.scav) }
      }
    },
    {
      name: '健康双侧九项清点',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const d = await api.phxHealth.load(id)
        assert(d && d.pmc && d.scav, 'health_load 返回双侧')
        return d
      }
    },
    {
      name: '商人、任务、藏身处清点',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const [t, q, h] = await Promise.all([api.phxTraders.load(id), api.phxQuests.load(id), api.phxHideout.load(id)])
        assert(t && q && h, '三页读接口有返回')
        return {
          traders: t.traders.map((r) => ({ id: r.id, name: r.nickname || r.englishName, level: r.loyaltyLevel, maxLevel: r.maxLevel, salesSum: r.salesSum, standing: r.standing, unlocked: r.unlocked, levels: r.levels })),
          ragfair: t.ragfair.rating,
          quests: { rows: q.rows.map((r) => ({ qid: r.qid, type: r.type, status: r.status, trader: r.trader, cond: `${r.condDone}/${r.condTotal}` })), missing: q.missing.map((r) => ({ qid: r.qid, type: r.type, trader: r.trader })) },
          hideout: { areas: h.areas, recipes: { total: h.recipes.length, added: h.recipes.filter((r) => r.added).length, sample: h.recipes.slice(0, 5) }, crafts: h.crafts }
        }
      }
    },
    {
      name: '当前备份清单',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const rows = await api.phxBackup.list(id)
        assert(Array.isArray(rows), 'backup_list 返回数组')
        return rows.map((r) => r.id)
      }
    }
  ]
}
