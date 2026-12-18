// 只在已核对哈希的隔离档运行：通过真实 ipc.ts → Tauri → Rust 验证技能保存边界。
export default {
  name: 'skills-noop-and-clamp-edges',
  write: true,
  cases: [
    {
      name: '同值、空行和纯非法行：不产生备份、不重写、技能返回保持',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxSkills.load(id)
        const beforeBackups = (await api.phxBackup.list(id)).map((r) => r.id)
        // 基线中 Pistol 原始 Progress 是整数 300；界面值同为 300，不是小数进度的近似值。
        const pistol = before.pmc.common.find((r) => r.id === 'Pistol')
        assert(pistol && pistol.progress === 300, '夹具要求基线 Pistol 为整数 300')

        const same = await api.phxSkills.save(id, {
          rows: [{ side: 'pmc', group: 'Common', id: 'Pistol', progress: 300 }],
        })
        assert(!same?.backupPath, '同值保存不应留下写前备份')
        const empty = await api.phxSkills.save(id, { rows: [] })
        assert(!empty?.backupPath, '空行保存不应留下写前备份')
        const invalid = await api.phxSkills.save(id, {
          rows: [
            { side: 'pmc', group: 'Common', id: 'NotARealSkill', progress: 500 },
            { side: 'not-a-side', group: 'Common', id: 'Endurance', progress: 900 },
            { side: 'pmc', group: 'NotAGroup', id: 'Strength', progress: 900 },
          ],
        })
        assert(!invalid?.backupPath, '全为未知或非法的行不应留下写前备份')
        const after = await api.phxSkills.load(id)
        assert(JSON.stringify(after) === JSON.stringify(before), '三次零扰动调用后技能返回应逐字段不变')
        const afterBackups = (await api.phxBackup.list(id)).map((r) => r.id)
        assert(JSON.stringify(afterBackups) === JSON.stringify(beforeBackups), '零扰动调用不应新增、删除或轮换备份')
        return { same: same?.backupPath ?? null, empty: empty?.backupPath ?? null, invalid: invalid?.backupPath ?? null, backups: afterBackups.length }
      },
    },
    {
      name: '有效定点保存：上下界夹取、未知/非法行跳过、仅写有效目标，回档恢复',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxSkills.load(id)
        const beforeIds = (await api.phxBackup.list(id)).map((r) => r.id)
        const m4 = before.pmc.mastering.find((r) => r.id === 'M4')
        assert(m4, '夹具要求 PMC 存在 M4 熟练行')
        let bid = ''
        try {
          const result = await api.phxSkills.save(id, {
            rows: [
              { side: 'pmc', group: 'Common', id: 'Endurance', progress: -1 },
              { side: 'pmc', group: 'Common', id: 'Strength', progress: 999999 },
              { side: 'pmc', group: 'Mastering', id: 'M4', progress: 1234 },
              { side: 'pmc', group: 'Common', id: 'NotARealSkill', progress: 500 },
              { side: 'not-a-side', group: 'Common', id: 'Endurance', progress: 100 },
              { side: 'pmc', group: 'NotAGroup', id: 'Strength', progress: 200 },
            ],
          })
          bid = String(result?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
          assert(bid && !beforeIds.includes(bid), '有效改动应产生新的写前快照')
          assert((await api.phxBackup.list(id))[0]?.id === bid, '新写前快照应位于列表最新')
          const after = await api.phxSkills.load(id)
          assert(after.pmc.common.find((r) => r.id === 'Endurance').progress === 0, '普通技能负值应夹为 0')
          assert(after.pmc.common.find((r) => r.id === 'Strength').progress === 5100, '普通技能超上限应夹为 5100')
          const m4Expected = Math.min(1234, m4.cap)
          assert(after.pmc.mastering.find((r) => r.id === 'M4').progress === m4Expected, `M4 应夹取到 ${m4Expected}`)
          assert(after.pmc.common.length === before.pmc.common.length && after.pmc.mastering.length === before.pmc.mastering.length, '未知技能不得新建，非法行不得增删行')
          assert(!after.pmc.common.some((r) => r.id === 'NotARealSkill'), '未知技能不得出现在返回中')
          for (const group of ['common', 'mastering']) {
            for (const row of after.pmc[group]) {
              if (!['Endurance', 'Strength', 'M4'].includes(row.id)) {
                const old = before.pmc[group].find((r) => r.id === row.id)
                assert(JSON.stringify(row) === JSON.stringify(old), `${row.id} 未出现在有效定点保存中，应逐字段保持`)
              }
            }
          }
          assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), 'Scav 技能应原样保留')
          return { changed: ['Endurance:0', 'Strength:5100', `M4:${m4Expected}/${m4.cap}`], backupId: bid }
        } finally {
          if (bid) {
            await api.phxBackup.restore(id, bid)
            const restored = await api.phxSkills.load(id)
            assert(JSON.stringify(restored) === JSON.stringify(before), '回档后技能返回应与初始逐字段一致')
          }
        }
      },
    },
  ],
}
