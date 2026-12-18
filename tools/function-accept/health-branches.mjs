// 只在哈希核对过的隔离档用 --profile 6b2251434dd54816a8b923e1 --allow-write 运行。
// 经 /src/lib/ipc.ts 的 phxHealth 调用真实 Rust 后端；按原版健康页的三条正常操作组装载荷：
// 单项调低、当前值抬高时同步抬高上限、恢复全部。不点击、不 mock、不替代输入控件验收。
export default {
  name: 'health-original-branches',
  write: true,
  cases: [
    {
      name: '分别调低生命与水分/能量：只动 PMC 指定项，上限、其余项与 Scav 原样保留',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const metrics = ['head', 'chest', 'stomach', 'leftArm', 'rightArm', 'leftLeg', 'rightLeg', 'hydration', 'energy']
        const before = await api.phxHealth.load(id)
        const data = structuredClone(before)
        const lowered = { head: 20, leftLeg: 30, hydration: 60, energy: 40 }
        for (const [key, value] of Object.entries(lowered)) data.pmc[key].current = value
        const result = await api.phxHealth.save(id, data)
        assert(result && result.backupPath, 'health_save 应返回写前备份路径')
        const after = await api.phxHealth.load(id)
        for (const key of metrics) {
          const old = before.pmc[key]
          const expected = key in lowered ? lowered[key] : old.current
          assert(after.pmc[key].current === expected, `PMC ${key} 当前值应为 ${expected}`)
          assert(after.pmc[key].maximum === old.maximum, `PMC ${key} 上限应保持 ${old.maximum}`)
        }
        assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), 'Scav 九项应完全不变')
        return { lowered, backupPath: result.backupPath }
      }
    },
    {
      name: '当前值抬到上限以上：原版先抬高上限，保存后当前值与上限都为 200',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const metrics = ['head', 'chest', 'stomach', 'leftArm', 'rightArm', 'leftLeg', 'rightLeg', 'hydration', 'energy']
        const before = await api.phxHealth.load(id)
        const data = structuredClone(before)
        const metric = data.pmc.leftArm
        metric.current = 200
        if (metric.current > metric.maximum) metric.maximum = metric.current
        const result = await api.phxHealth.save(id, data)
        assert(result && result.backupPath, '抬高上限应返回写前备份')
        const after = await api.phxHealth.load(id)
        assert(after.pmc.leftArm.current === 200 && after.pmc.leftArm.maximum === 200, '左臂当前值与上限应一起到 200')
        for (const key of metrics.filter((k) => k !== 'leftArm')) {
          assert(after.pmc[key].current === before.pmc[key].current && after.pmc[key].maximum === before.pmc[key].maximum, `PMC ${key} 应保持上一态`)
        }
        assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), 'Scav 九项应完全不变')
        return { leftArm: after.pmc.leftArm, backupPath: result.backupPath }
      }
    },
    {
      name: '恢复全部：PMC 每个当前值回到各自上限（含刚抬高的上限），Scav 不变',
      run: async ({ api, assert, profileId }) => {
        const id = profileId || await api.phxProfile.current()
        const metrics = ['head', 'chest', 'stomach', 'leftArm', 'rightArm', 'leftLeg', 'rightLeg', 'hydration', 'energy']
        const before = await api.phxHealth.load(id)
        assert(before.pmc.head.current < before.pmc.head.maximum, '恢复前应有受伤项，避免空验证')
        assert(before.pmc.leftArm.maximum === 200, '恢复前应保留上一用例抬高的上限')
        const data = structuredClone(before)
        for (const key of metrics) data.pmc[key].current = data.pmc[key].maximum
        const result = await api.phxHealth.save(id, data)
        assert(result && result.backupPath, '恢复全部应返回写前备份')
        const after = await api.phxHealth.load(id)
        for (const key of metrics) {
          assert(after.pmc[key].current === before.pmc[key].maximum && after.pmc[key].maximum === before.pmc[key].maximum, `PMC ${key} 应恢复到 ${before.pmc[key].maximum}`)
        }
        assert(JSON.stringify(after.scav) === JSON.stringify(before.scav), 'Scav 九项应完全不变')
        return { restored: Object.fromEntries(metrics.map((k) => [k, after.pmc[k].current])), backupPath: result.backupPath }
      }
    }
  ]
}
