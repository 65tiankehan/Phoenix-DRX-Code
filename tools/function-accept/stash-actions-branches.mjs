// 原版仓库其余可操作分支：附加行、口袋放入/换格/取出、顶层物品旋转落位。
// 全走导出前端函数 → Tauri → 真实 Rust；每组独立校验写前备份并回档。
export default {
  name: 'stash-action-branches',
  write: true,
  cases: [
    {
      name: '读取隔离仓库夹具：附加行、口袋物品和可移动的一格物品',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const stash = await api.phxStash.load(id)
        assert(stash && stash.bonusRows >= 0, '应返回仓库与附加行')
        const addable = stash.addable.find((x) => x.w === 1 && x.h === 1)
        assert(addable, '目录应有 1×1 物品')
        const movable = stash.items.find((x) => !x.isContainer && !x.isWeapon && x.w === 1 && x.h === 1 && x.x >= 0 && x.y >= 0)
        assert(movable, '仓库应有可旋转的一格非武器顶层物品')
        state.initial = stash
        state.addable = addable
        state.movable = movable
        return {
          bonusRows: stash.bonusRows,
          pockets: stash.pockets.length,
          movable: { id: movable.id, name: movable.name, x: movable.x, y: movable.y, rot: movable.rot },
          addable: { tpl: addable.tpl, name: addable.name },
        }
      },
    },
    {
      name: '附加行填奇数向上取偶数并真实落盘，清零移除奖励项，回档复原',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.initial
        const result = await api.phxStash.save(id, { ops: [{ op: 'setBonusRows', count: 1 }] })
        const bid = String(result?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid, '改附加行应返回写前备份')
        try {
          const added = await api.phxStash.load(id)
          assert(added.bonusRows === 2, '奇数附加行应进位到 2')
          assert(JSON.stringify(added.items) === JSON.stringify(initial.items), '改附加行不应动仓库物品')
          const reset = await api.phxStash.save(id, { ops: [{ op: 'setBonusRows', count: 0 }] })
          assert(reset?.backupPath, '清零附加行应返回写前备份')
          const zero = await api.phxStash.load(id)
          assert(zero.bonusRows === 0, '清零后附加行应为 0')
          return { requested: 1, stored: added.bonusRows, reset: zero.bonusRows }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后仓库应逐字段恢复基线')
        }
      },
    },
    {
      name: '一格物品放进口袋空位、移到另一空格并从仓库取出，其他口袋保持，整组回档',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.initial
        const item = state.addable
        const res = await api.phxStash.save(id, { ops: [{ op: 'addToPocket', tpl: item.tpl }] })
        const bid = String(res?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid, '放入口袋应返回写前备份')
        try {
          const added = await api.phxStash.load(id)
          const fresh = added.pockets.find((p) => !initial.pockets.some((q) => q.id === p.id))
          assert(fresh && fresh.tpl === item.tpl, '应能在口袋列表读到新增物品')
          assert(/^pocket[1-4]$/.test(fresh.slotId || ''), '新增物品应占用有效口袋格')
          const occupied = new Set(added.pockets.map((p) => p.slotId))
          const target = ['pocket1', 'pocket2', 'pocket3', 'pocket4'].find((s) => s !== fresh.slotId && !occupied.has(s))
          assert(target, '夹具应至少留有一个空口袋格供移动验证')
          const mv = await api.phxStash.save(id, { ops: [{ op: 'moveInPocket', id: fresh.id, slot: target }] })
          assert(mv?.backupPath, '口袋换格应返回写前备份')
          const moved = await api.phxStash.load(id)
          assert(moved.pockets.find((p) => p.id === fresh.id)?.slotId === target, '口袋物品应移动到目标格')
          const out = await api.phxStash.save(id, { ops: [{ op: 'pocketTakeOut', id: fresh.id }] })
          assert(out?.backupPath, '从口袋取出应返回写前备份')
          const taken = await api.phxStash.load(id)
          assert(!taken.pockets.some((p) => p.id === fresh.id), '取出的物品不应再列于口袋')
          const back = taken.items.find((x) => x.id === fresh.id)
          assert(back && back.tpl === item.tpl && back.x >= 0 && back.y >= 0, '取出物品应回到仓库顶层网格并可读到坐标')
          assert(JSON.stringify(taken.pockets) === JSON.stringify(initial.pockets), '其他口袋应保持基线不变')
          assert(JSON.stringify(taken.items.filter((x) => x.id !== fresh.id)) === JSON.stringify(initial.items), '原有顶层物品应保持不变')
          return { id: fresh.id, from: fresh.slotId, to: target, storedAt: { x: back.x, y: back.y } }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后口袋和仓库应逐字段恢复基线')
        }
      },
    },
    {
      name: '两件口袋物品换位：只互换所在口袋格，其他字段不动，回档复原',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.initial
        const item = state.addable
        const res = await api.phxStash.save(id, { ops: [{ op: 'addToPocket', tpl: item.tpl }, { op: 'addToPocket', tpl: item.tpl }] })
        const bid = String(res?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid, '连续放入两件口袋物品应返回写前备份')
        try {
          const added = await api.phxStash.load(id)
          const fresh = added.pockets.filter((p) => !initial.pockets.some((q) => q.id === p.id))
          assert(fresh.length === 2 && fresh[0].slotId !== fresh[1].slotId, '应得到两件占据不同口袋格的物品')
          const [a, b] = fresh
          const mv = await api.phxStash.save(id, { ops: [{ op: 'moveInPocket', id: a.id, slot: b.slotId }] })
          assert(mv?.backupPath, '换到已占用口袋格应返回写前备份')
          const moved = await api.phxStash.load(id)
          const afterA = moved.pockets.find((p) => p.id === a.id)
          const afterB = moved.pockets.find((p) => p.id === b.id)
          assert(afterA?.slotId === b.slotId && afterB?.slotId === a.slotId, '两件物品应互换口袋格')
          assert(JSON.stringify({ ...afterA, slotId: '' }) === JSON.stringify({ ...a, slotId: '' }) && JSON.stringify({ ...afterB, slotId: '' }) === JSON.stringify({ ...b, slotId: '' }), '换位不应改动物品内容和位置坐标')
          return { ids: [a.id, b.id], from: [a.slotId, b.slotId], to: [afterA.slotId, afterB.slotId] }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后口袋与仓库应恢复基线')
        }
      },
    },
    {
      name: '口袋满额与非法目标格：拒绝写入、不留备份，四件可正常放入，回档复原',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.initial
        const item = state.addable
        const res = await api.phxStash.save(id, { ops: Array.from({ length: 4 }, () => ({ op: 'addToPocket', tpl: item.tpl })) })
        const bid = String(res?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid, '填满四个口袋应返回写前备份')
        try {
          const full = await api.phxStash.load(id)
          const fresh = full.pockets.filter((p) => !initial.pockets.some((q) => q.id === p.id))
          assert(fresh.length === 4 && new Set(fresh.map((p) => p.slotId)).size === 4, '四件应占满四个不同口袋格')
          const rowsBefore = await api.phxBackup.list(id)
          let overflow = ''
          try {
            await api.phxStash.save(id, { ops: [{ op: 'addToPocket', tpl: item.tpl }] })
          } catch (e) { overflow = String(e) }
          assert(overflow.includes('四个口袋都装满了'), '第五件应被口袋容量拒绝')
          let badSlot = ''
          try {
            await api.phxStash.save(id, { ops: [{ op: 'moveInPocket', id: fresh[0].id, slot: 'pocket999' }] })
          } catch (e) { badSlot = String(e) }
          assert(badSlot.includes('没有这个口袋格'), '换到不存在的口袋格应被拒绝')
          const rowsAfter = await api.phxBackup.list(id)
          const unchanged = await api.phxStash.load(id)
          assert(JSON.stringify(unchanged) === JSON.stringify(full), '两次拒绝写入后口袋应保持满额状态')
          assert(JSON.stringify(rowsAfter) === JSON.stringify(rowsBefore), '被拒绝的保存不应新增或移除任何备份')
          return { filled: fresh.map((p) => p.slotId), overflow, badSlot, rejectedWithoutBackupChange: true }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后口袋与仓库应恢复基线')
        }
      },
    },
    {
      name: '顶层一格物品原地旋转：只切换朝向并持久化，坐标和其他物品保持，回档复原',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const initial = state.initial
        const item = state.movable
        const nextRot = !item.rot
        const result = await api.phxStash.save(id, { ops: [{ op: 'moveItem', id: item.id, x: item.x, y: item.y, rot: nextRot }] })
        const bid = String(result?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid, '移动物品应返回写前备份')
        try {
          const after = await api.phxStash.load(id)
          const changed = after.items.find((x) => x.id === item.id)
          assert(changed && changed.x === item.x && changed.y === item.y && changed.rot === nextRot, '旋转后应保留坐标并读回新朝向')
          assert(JSON.stringify(after.items.filter((x) => x.id !== item.id)) === JSON.stringify(initial.items.filter((x) => x.id !== item.id)), '其他物品不应变化')
          return { id: item.id, name: item.name, x: item.x, y: item.y, rot: [item.rot, changed.rot] }
        } finally {
          await api.phxBackup.restore(id, bid)
          const restored = await api.phxStash.load(id)
          assert(JSON.stringify(restored) === JSON.stringify(initial), '回档后朝向与仓库应恢复基线')
        }
      },
    },
  ],
}
