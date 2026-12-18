// 在已核对过的隔离编辑器页里直接导入原版健康页使用的规则模块，并走真实 Tauri 命令。
// 这里验前端状态规则及「前端保存 → Rust 写盘 → 回档」，不替代数字框/防抖/按钮的 DOM 验收。
export default {
  name: 'health-page-model-to-backend',
  write: true,
  cases: [
    {
      name: '页内健康规则：联动仅抬上限、独立下调、步进、九项回满，以及无效/同值输入不排保存',
      run: async ({ assert }) => {
        const model = await import('/src/lib/healthModel.ts')
        assert(model.HEALTH_FIELDS.length === 9 && new Set(model.HEALTH_FIELDS).size === 9, '健康页应消费九个不重复字段')

        const chest = { current: 80, maximum: 100 }
        assert(model.setHealthMetric(chest, 'current', 120.9) === true, '提高当前值应判定为变更')
        assert(chest.current === 120 && chest.maximum === 120, '当前值取整并联动抬高上限')
        assert(model.setHealthMetric(chest, 'current', 120) === false, '同值当前值不再触发保存')
        assert(model.setHealthMetric(chest, 'maximum', 40.9) === true, '单独下调上限应判定为变更')
        assert(chest.current === 120 && chest.maximum === 40, '下调上限不反改当前值')
        assert(model.setHealthMetric(chest, 'maximum', 40) === false, '同值上限不再触发保存')
        assert(model.stepHealthMetric(chest, 'maximum', 5) === true && chest.maximum === 45, '步进上限只改上限')
        assert(model.stepHealthMetric(chest, 'current', -200) === true && chest.current === 0, '当前值下探在地板归零')
        assert(model.stepHealthMetric(chest, 'current', -1) === false && chest.current === 0, '零值继续下探不算变更')
        assert(model.setHealthMetric(chest, 'current', -0.5) === false && chest.current === 0, '小数负数取整后落在零，不误判变更')

        const side = { head: { current: 35, maximum: 35 }, chest: { current: 120, maximum: 40 }, stomach: { current: 0, maximum: 70 }, leftArm: { current: 59, maximum: 60 }, rightArm: { current: 60, maximum: 60 }, leftLeg: { current: 40, maximum: 65 }, rightLeg: { current: 65, maximum: 65 }, hydration: { current: 60, maximum: 100 }, energy: { current: 100, maximum: 100 } }
        const frozen = structuredClone(side)
        for (const raw of [NaN, Infinity, -Infinity]) {
          assert(model.setHealthMetric(side.chest, 'current', raw) === false, `非有限${raw}不得进入当前值或排保存`)
          assert(model.setHealthMetric(side.chest, 'maximum', raw) === false, `非有限${raw}不得进入上限或排保存`)
        }
        assert(JSON.stringify(side) === JSON.stringify(frozen), '无效输入不得改动任何指标')
        model.restoreHealthSide(side)
        assert(model.HEALTH_FIELDS.every((k) => side[k].current === side[k].maximum && side[k].maximum === frozen[k].maximum), '全部九项只把当前值回满，各自上限不被改写')
        return { chest, restored: Object.fromEntries(model.HEALTH_FIELDS.map((k) => [k, `${side[k].current}/${side[k].maximum}`])) }
      }
    },
    {
      name: '从页面规则模块改状态再调 phxHealth.save：隔离档读到真实结果；备份为新建，回档双侧一致',
      run: async ({ api, assert, profileId, state }) => {
        const model = await import('/src/lib/healthModel.ts')
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxHealth.load(id)
        const beforeBackups = await api.phxBackup.list(id)
        assert(before?.pmc?.chest && before?.scav?.hydration, '应读到隔离档双侧健康数据')
        const data = structuredClone(before)
        const originalMax = data.pmc.chest.maximum
        const raised = originalMax + 37
        assert(model.setHealthMetric(data.pmc.chest, 'current', raised) === true, '提高胸部当前值应产生变更')
        assert(model.setHealthMetric(data.pmc.chest, 'maximum', originalMax + 12) === true, '降低胸部上限应产生变更')
        const energyBefore = data.scav.energy.current
        const loweredEnergy = Math.max(0, energyBefore - 5)
        assert(model.stepHealthMetric(data.scav.energy, 'current', -5) === energyBefore > 0, 'Scav 能量扣减是否变更应与原值一致')
        const result = await api.phxHealth.save(id, data)
        assert(result?.backupPath, '真实变更保存应返回写前备份')
        const bid = String(result.backupPath).split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid && beforeBackups.every((row) => row.id !== bid), '保存应产生新的写前快照')
        state.healthModelBackup = { id, bid }
        let after
        try {
          after = await api.phxHealth.load(id)
          assert(after.pmc.chest.current === raised && after.pmc.chest.maximum === originalMax + 12, '页面规则产生的当前值/上限应原样落盘，不再被后端联动改掉')
          assert(after.scav.energy.current === loweredEnergy, 'Scav 能量扣减应落盘')
          assert(JSON.stringify(after.pmc) === JSON.stringify(data.pmc) && JSON.stringify(after.scav) === JSON.stringify(data.scav), '其余指标应由后端原样写回')
        } finally {
          await api.phxBackup.restore(id, bid)
        }
        const restored = await api.phxHealth.load(id)
        assert(JSON.stringify(restored) === JSON.stringify(before), '回档后双侧应与写前逐项一致')
        return { id, backupId: bid, savedChest: after.pmc.chest, restoredScavEnergy: restored.scav.energy }
      }
    }
  ]
}
