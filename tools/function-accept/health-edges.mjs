// 只在哈希核对过的隔离档用 --profile <隔离档id> --allow-write 运行。
// 原版健康页允许先单独调低上限而不反向修改当前值；这里从前端 phxHealth 函数到真实
// Rust 写盘验证该顺序。每组写盘都从本次写前备份回档，不点击页面。
export default {
  name: 'health-independent-limits',
  write: true,
  cases: [
    {
      name: '部位与水分上限单独降到当前值以下：两项各自保真，其他指标与 Scav 不被连带修改，回档恢复',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const metrics = ['head', 'chest', 'stomach', 'leftArm', 'rightArm', 'leftLeg', 'rightLeg', 'hydration', 'energy']
        const before = await api.phxHealth.load(id)
        const beforeBackups = await api.phxBackup.list(id)
        assert(before && before.pmc && before.scav, '应读到隔离档双侧健康数据')
        assert(before.pmc.chest.current === before.pmc.chest.maximum, '夹具前置：胸部当前值应等于上限')
        assert(before.pmc.hydration.current === before.pmc.hydration.maximum, '夹具前置：水分当前值应等于上限')
        const data = structuredClone(before)
        // 与界面操作同序：先将当前值抬高（界面同步抬上限），再单独下调上限，不动当前值。
        data.pmc.chest.current = before.pmc.chest.maximum + 15
        data.pmc.chest.maximum = data.pmc.chest.current
        data.pmc.chest.maximum = 40
        data.pmc.hydration.maximum = 60
        const expectedChest = { current: before.pmc.chest.maximum + 15, maximum: 40 }
        const result = await api.phxHealth.save(id, data)
        assert(result && result.backupPath, '保存上限调整应返回写前备份')
        const bid = String(result.backupPath).split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid && beforeBackups.every((entry) => entry.id !== bid), '应产生新的写前快照')
        state.healthEdgesBackup = result.backupPath
        let after
        try {
          after = await api.phxHealth.load(id)
          assert(after.pmc.chest.current === expectedChest.current, `胸部当前值应保持 ${expectedChest.current}`)
          assert(after.pmc.chest.maximum === 40, '胸部上限应保留被单独调低后的 40，不能自动抬回当前值')
          assert(after.pmc.hydration.current === before.pmc.hydration.current, '水分当前值应保持不变')
          assert(after.pmc.hydration.maximum === 60, '水分上限应保留被单独调低后的 60')
          for (const key of metrics.filter((k) => k !== 'chest' && k !== 'hydration')) {
            assert(after.pmc[key].current === before.pmc[key].current && after.pmc[key].maximum === before.pmc[key].maximum, `PMC ${key} 应保持原值`)
          }
          assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), 'Scav 九项应完全不变')
        } finally {
          await api.phxBackup.restore(id, bid)
        }
        const restored = await api.phxHealth.load(id)
        assert(JSON.stringify(restored) === JSON.stringify(before), '回档后双侧九项数值应与写前一致')
        return { chest: after.pmc.chest, hydration: after.pmc.hydration, backupPath: result.backupPath }
      }
    }
  ]
}
