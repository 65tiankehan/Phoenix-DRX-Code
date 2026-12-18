// 只针对已核对哈希的隔离档显式运行：--profile 6b2251434dd54816a8b923e1 --allow-write。
// 由页内真实 ipc.ts + skillsPatch.ts 驱动到 Rust；不点击、不 mock，不替代按钮/键盘交互验收。
export default {
  name: 'skills-original-branches',
  write: true,
  cases: [
    {
      name: '全部拉满：只改当前 PMC 的非 bot 行，并保持组、数量、Scav 不变',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const patch = await import('/src/lib/skillsPatch.ts')
        const before = await api.phxSkills.load(id)
        const saved = patch.snapshotSkillProgress(before.pmc, before.scav)
        const scavBefore = JSON.stringify(before.scav)
        const botsBefore = structuredClone([...before.pmc.common, ...before.pmc.mastering].filter((r) => r.bot))
        for (const r of [...before.pmc.common, ...before.pmc.mastering]) if (!r.bot) r.progress = r.cap
        const rows = patch.changedSkillRows(before.pmc, before.scav, saved)
        assert(rows.length > 0, '应有变更行')
        assert(rows.every((r) => r.side === 'pmc' && !r.id.toLowerCase().startsWith('bot')), '拉满载荷应排除 bot 与 Scav')
        assert(rows.some((r) => r.group === 'Mastering'), '应含武器熟练的变更行')
        const result = await api.phxSkills.save(id, { rows })
        assert(result && result.backupPath, 'skills_save 应返回写前备份路径')
        const after = await api.phxSkills.load(id)
        for (const g of ['common', 'mastering']) {
          assert(after.pmc[g].length === before.pmc[g].length, `PMC ${g} 行数应不变`)
          for (const r of after.pmc[g].filter((r) => !r.bot)) assert(r.progress === r.cap, `${r.id} 应到自己的上限 ${r.cap}`)
        }
        const botsAfter = [...after.pmc.common, ...after.pmc.mastering].filter((r) => r.bot)
        assert(JSON.stringify(botsAfter) === JSON.stringify(botsBefore), 'bot 行应保持原进度与上限')
        assert(JSON.stringify(after.scav) === scavBefore, 'Scav 技能应原样保留')
        patch.markSkillRowsSaved(rows, saved)
        assert(patch.changedSkillRows(after.pmc, after.scav, saved).length === 0, '写后快照应无伪变更')
        return { changed: rows.length, mastery: rows.filter((r) => r.group === 'Mastering').length, backupPath: result.backupPath }
      }
    },
    {
      name: '统一设置 1000：当前 PMC 含 bot 按既定点数取整/上限夹取，小组熟练保上限、大组熟练到 1000 且未动行不写回',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const patch = await import('/src/lib/skillsPatch.ts')
        const before = await api.phxSkills.load(id)
        const saved = patch.snapshotSkillProgress(before.pmc, before.scav)
        const clampVal = (v, cap) => Math.max(0, Math.min(cap, Math.round(v / 100) * 100))
        for (const g of ['common', 'mastering']) for (const r of before.pmc[g]) r.progress = clampVal(1000, r.cap)
        const rows = patch.changedSkillRows(before.pmc, before.scav, saved)
        assert(rows.length > 0 && rows.every((r) => r.side === 'pmc'), '统一设置应生成 PMC 载荷')
        assert(rows.some((r) => r.id.toLowerCase().startsWith('bot')), '原版统一设置应覆盖 bot 行')
        const expectedMasteryIds = before.pmc.mastering
          .filter((r) => clampVal(1000, r.cap) !== saved.get(JSON.stringify(['pmc', 'Mastering', r.id])))
          .map((r) => r.id).sort()
        const actualMasteryIds = rows.filter((r) => r.group === 'Mastering').map((r) => r.id).sort()
        assert(JSON.stringify(actualMasteryIds) === JSON.stringify(expectedMasteryIds), '武器熟练只写回实际变化行')
        assert(actualMasteryIds.length > 0 && actualMasteryIds.length < before.pmc.mastering.length, '应同时覆盖变化与保持不变的武器熟练')
        assert(rows.every((r) => r.progress === clampVal(1000, before.pmc[r.group === 'Common' ? 'common' : 'mastering'].find((x) => x.id === r.id).cap)), '载荷点数应按原版取整和钳制')
        const result = await api.phxSkills.save(id, { rows })
        assert(result && result.backupPath, '统一设置应返回写前备份')
        const after = await api.phxSkills.load(id)
        for (const g of ['common', 'mastering']) for (const r of after.pmc[g]) {
          const expected = clampVal(1000, r.cap)
          assert(r.progress === expected, `${r.id} 应为 ${expected}，实际 ${r.progress}`)
        }
        assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), 'Scav 保持空')
        return { changed: rows.length, bots: rows.filter((r) => r.id.toLowerCase().startsWith('bot')).length, keptMastery: after.pmc.mastering.map((r) => `${r.id}:${r.progress}/${r.cap}`), backupPath: result.backupPath }
      }
    },
    {
      name: '手工/滑杆写值：普通技能下界 0、上界 5100，未知行与非法 side/group 不新建',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxSkills.load(id)
        const rows = [
          { side: 'pmc', group: 'Common', id: 'Endurance', progress: -1 },
          { side: 'pmc', group: 'Common', id: 'Strength', progress: 999999 },
          { side: 'pmc', group: 'Mastering', id: 'M4', progress: 1234 },
          { side: 'pmc', group: 'Common', id: 'NotARealSkill', progress: 500 },
          { side: 'not-a-side', group: 'Common', id: 'Endurance', progress: 100 },
          { side: 'pmc', group: 'NotAGroup', id: 'Endurance', progress: 200 }
        ]
        const result = await api.phxSkills.save(id, { rows })
        assert(result && result.backupPath, '应返回写前备份')
        const after = await api.phxSkills.load(id)
        assert(after.pmc.common.find((r) => r.id === 'Endurance').progress === 0, '负值应夹为 0')
        assert(after.pmc.common.find((r) => r.id === 'Strength').progress === 5100, '超上限应夹为 5100')
        const m4Cap = before.pmc.mastering.find((r) => r.id === 'M4').cap
        assert(after.pmc.mastering.find((r) => r.id === 'M4').progress === Math.min(1234, m4Cap), '武器熟练应使用自身 cap')
        assert(after.pmc.common.length === before.pmc.common.length && after.pmc.mastering.length === before.pmc.mastering.length, '非法/未知行不得新建')
        assert(!after.pmc.common.some((r) => r.id === 'NotARealSkill'), '未知技能未新建')
        for (const g of ['common', 'mastering']) for (const row of after.pmc[g]) {
          if (!['Endurance', 'Strength', 'M4'].includes(row.id)) {
            const old = before.pmc[g].find((r) => r.id === row.id)
            assert(row.progress === old.progress, `${row.id} 未出现在定点保存中应保持 ${old.progress}`)
          }
        }
        assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), 'Scav 未改动')
        return { endurance: 0, strength: 5100, m4: after.pmc.mastering.find((r) => r.id === 'M4').progress, m4Cap, backupPath: result.backupPath }
      }
    }
  ]
}
