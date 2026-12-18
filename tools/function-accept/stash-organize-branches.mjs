// 原版仓库整理与体检入口：只读体检、四种预览不落盘、实际整理只动位置且可撤回、单容器整理只在有移动时备份。
export default {
  name: 'stash-organize-branches',
  write: true,
  cases: [
    {
      name: '读取仓库基线并核对只读体检：不改档、不新增备份',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxStash.load(id)
        const rowsBefore = await api.phxBackup.list(id)
        assert(before?.items.length > 0, '仓库夹具应有顶层物品')
        const report = await api.phxStash.checkup(id)
        const after = await api.phxStash.load(id)
        const rowsAfter = await api.phxBackup.list(id)
        assert(Number.isInteger(report.totalItems) && Array.isArray(report.issues) && Array.isArray(report.counts), '体检应返回统计、问题与计数')
        assert(report.errors === report.issues.filter((x) => x.severity === 'error').length, '错误数与错误明细条数应一致')
        assert(report.warns === report.issues.filter((x) => x.severity === 'warn').length, '警告数与警告明细条数应一致')
        assert(report.counts.reduce((n, x) => n + x.n, 0) === report.issues.length, '分组计数之和应等于明细条数')
        assert(JSON.stringify(after) === JSON.stringify(before), '体检前后公开仓库应逐字段相同')
        assert(JSON.stringify(rowsAfter) === JSON.stringify(rowsBefore), '体检不应新增或移除备份')
        state.baseline = before
        state.backupIds = rowsBefore.map((x) => x.id)
        state.container = before.items.find((x) => x.isContainer) || null
        return { totalItems: report.totalItems, containers: report.containers, errors: report.errors, warns: report.warns, codes: report.counts }
      },
    },
    {
      name: '打开真实容器并核对盒子物品、朝向与尺寸；只读不写',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const fitsBox = (it, box) => {
          const [w, h] = it.rot ? [it.h, it.w] : [it.w, it.h]
          return it.x >= 0 && it.y >= 0 && it.x + w <= box.cols && it.y + h <= box.rows
        }
        assert(state.container, '隔离夹具应至少有一个容器')
        const view = await api.phxStash.box(id, state.container.id)
        assert(view.id === state.container.id && view.tpl === state.container.tpl, '盒子身份应对应当前容器')
        assert(view.cols > 0 && view.rows > 0 && Array.isArray(view.items), '盒子应返回有效格子与物品行')
        for (const it of view.items) {
          assert(it.id && it.tpl && fitsBox(it, view), '容器内物品应落在容器边界内')
        }
        assert(JSON.stringify(await api.phxStash.load(id)) === JSON.stringify(state.baseline), '打开盒子不应改动档案')
        assert((await api.phxBackup.list(id)).map((x) => x.id).join(',') === state.backupIds.join(','), '打开盒子不应新增备份')
        state.box = view
        return { id: view.id, name: view.name, cols: view.cols, rows: view.rows, children: view.items.length }
      },
    },
    {
      name: '四种策略的整理预览都只算不写：报告自洽、方案合法、档和备份完全不变',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const results = []
        for (const strategy of ['category', 'size', 'keep', 'name']) {
          const opts = {
            strategy, corner: 'tl', padTop: 0, padBottom: 0, keepRows: 0, collect: false,
            boxes: [], createBoxes: false, mergeStacks: false, repack: false,
            scopeSecure: false, scopePockets: false, scopeRig: false, shrinkRows: false,
          }
          const rep = await api.phxStash.organize(id, opts, true)
          assert(rep.backup === null, `${strategy} 预览不应返回写前备份`)
          assert(rep.moved === rep.plan.length, `${strategy} 报告移动件数应等于方案条数`)
          assert(new Set(rep.plan.map((x) => x.id)).size === rep.plan.length, `${strategy} 方案不应重复同一物品`)
          assert(rep.rowsBefore >= 0 && rep.rowsAfter >= 0 && rep.freeCells >= 0 && rep.overflow >= 0, `${strategy} 行数与空格统计应非负`)
          for (const p of rep.plan) {
            assert(p.x >= 0 && p.y >= 0 && Number.isFinite(p.fromX) && Number.isFinite(p.fromY), `${strategy} 方案坐标应合法`)
            assert(p.x !== p.fromX || p.y !== p.fromY || p.rot !== p.fromRot, `${strategy} 方案不应列未变化的物品`)
          }
          assert(JSON.stringify(await api.phxStash.load(id)) === JSON.stringify(state.baseline), `${strategy} 预览不应改动档案`)
          assert((await api.phxBackup.list(id)).map((x) => x.id).join(',') === state.backupIds.join(','), `${strategy} 预览不应新增或移除备份`)
          if (strategy === 'category') state.preview = rep
          results.push({ strategy, moved: rep.moved, rowsBefore: rep.rowsBefore, rowsAfter: rep.rowsAfter, overflow: rep.overflow, largestFreeAfter: rep.largestFreeAfter })
        }
        return results
      },
    },
    {
      name: '按品类默认方案真实整理：先备份再写、布局与预览方案一致、非位置字段保持、暂停备份能回档',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = state.baseline
        const opts = {
          strategy: 'category', corner: 'tl', padTop: 0, padBottom: 0, keepRows: 0, collect: false,
          boxes: [], createBoxes: false, mergeStacks: false, repack: false,
          scopeSecure: false, scopePockets: false, scopeRig: false, shrinkRows: false,
        }
        const rep = await api.phxStash.organize(id, opts, false)
        const bid = String(rep?.backup || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(bid, '实际整理应返回写前备份')
        try {
          assert((await api.phxBackup.list(id))[0]?.id === bid, '整理返回的备份应是本轮最新快照')
          assert(rep.moved === state.preview.moved && rep.plan.length === state.preview.plan.length, '实际与预览的移动件数应一致')
          const after = await api.phxStash.load(id)
          assert(after.items.length === before.items.length && after.rubles === before.rubles, '整理不应增减物品或改动货币')
          const plan = new Map(rep.plan.map((p) => [p.id, p]))
          const out = new Map(after.items.map((x) => [x.id, x]))
          for (const old of before.items) {
            const now = out.get(old.id)
            assert(now, '整理后原顶层物品不应消失')
            const expected = plan.get(old.id)
            if (expected) {
              assert(now.x === expected.x && now.y === expected.y && now.rot === expected.rot, '方案内物品应按报告位置与朝向落位')
              assert(now.x !== old.x || now.y !== old.y || now.rot !== old.rot, '被报告移动的物品应确实改变位置或朝向')
            } else {
              assert(now.x === old.x && now.y === old.y && now.rot === old.rot, '方案外物品应留在原位')
            }
            const keep = (r) => JSON.stringify({ tpl: r.tpl, count: r.count, name: r.name, modded: r.modded, isWeapon: r.isWeapon, isContainer: r.isContainer, w: r.w, h: r.h, limit: r.limit })
            assert(keep(now) === keep(old), '整理不应改动物品身份、数量与模板属性')
          }
          assert(JSON.stringify(after.equipment) === JSON.stringify(before.equipment) && JSON.stringify(after.pockets) === JSON.stringify(before.pockets), '整理不应改动装备槽或口袋')
          return { moved: rep.moved, overflow: rep.overflow, rows: [rep.rowsBefore, rep.rowsAfter], largestFree: [rep.largestFreeBefore, rep.largestFreeAfter], backupId: bid }
        } finally {
          await api.phxBackup.restore(id, bid)
          assert(JSON.stringify(await api.phxStash.load(id)) === JSON.stringify(before), '撤回本次整理应逐字段恢复仓库基线')
        }
      },
    },
    {
      name: '空容器整理不移动、不写盘、不新增备份',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const box = await api.phxStash.box(id, state.container.id)
        assert(box.items.length === 0, '此分支选用的隔离夹具容器应为空')
        for (const strategy of ['size', 'category', 'name', 'keep']) {
          const rowsBefore = (await api.phxBackup.list(id)).map((x) => x.id)
          const res = await api.phxStash.tidyBox(id, box.id, strategy)
          const rowsAfter = (await api.phxBackup.list(id)).map((x) => x.id)
          assert(res.moved === 0 && res.overflow === 0, '空容器整理应报告零移动、零放不下')
          assert(JSON.stringify(await api.phxStash.box(id, box.id)) === JSON.stringify(box), '空容器布局应保持不变')
          assert(JSON.stringify(await api.phxStash.load(id)) === JSON.stringify(state.baseline), '空容器整理不应改动隔离档')
          assert(rowsAfter.join(',') === rowsBefore.join(','), '无移动时不应新增或移除备份')
        }
        return { container: box.name, strategies: 4, moved: 0, backupAdded: 0 }
      },
    },
    {
      name: '先归箱准备有物品的真实容器，再整理该容器：有移动才先备份，可按快照回档到归箱后状态',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const fitsBox = (it, box) => {
          const [w, h] = it.rot ? [it.h, it.w] : [it.w, it.h]
          return it.x >= 0 && it.y >= 0 && it.x + w <= box.cols && it.y + h <= box.rows
        }
        const opts = {
          strategy: 'category', corner: 'tl', padTop: 0, padBottom: 0, keepRows: 0, collect: true,
          boxes: ['weapon', 'ammo'], createBoxes: false, mergeStacks: false, repack: false,
          scopeSecure: false, scopePockets: false, scopeRig: false, shrinkRows: false,
        }
        const rep = await api.phxStash.organize(id, opts, false)
        const collectBid = String(rep?.backup || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        assert(collectBid && rep.collected > 0, '归箱准备应把散装物品放入已有的真实武器箱或弹药箱，并留下备份')
        try {
          assert((await api.phxBackup.list(id))[0]?.id === collectBid, '归箱返回的备份应是最新快照')
          const afterCollect = await api.phxStash.load(id)
          assert(JSON.stringify(afterCollect) !== JSON.stringify(state.baseline), '归箱准备后隔离档应与原始基线不同')
          const candidates = []
          for (const boxId of ['6b22521c4dd54816a8b94401', '6b22521c4dd54816a8b94402']) {
            const view = await api.phxStash.box(id, boxId)
            if (view.items.length > 0) {
              for (const it of view.items) {
                if (!fitsBox(it, view)) {
                  throw new Error(`归箱后整理前的子件已越界：${JSON.stringify({ container: view.name, cols: view.cols, rows: view.rows, item: it })}`)
                }
              }
              candidates.push(view)
            }
          }
          assert(candidates.length > 0, '归箱后应至少有一个装入了物品的真实容器可供整理')
          const checked = []
          for (const beforeView of candidates) {
            for (const strategy of ['name', 'category', 'keep', 'size']) {
              const rowsBefore = (await api.phxBackup.list(id)).map((x) => x.id)
              const res = await api.phxStash.tidyBox(id, beforeView.id, strategy)
              const rowsAfter = await api.phxBackup.list(id)
              assert(Number.isInteger(res.moved) && res.moved >= 0 && res.overflow >= 0, '容器整理应返回移动与放不下件数')
              const afterView = await api.phxStash.box(id, beforeView.id)
              assert(afterView.items.length === beforeView.items.length, '容器整理不应增删子件')
              for (const it of afterView.items) {
                if (!fitsBox(it, afterView)) {
                  throw new Error(`整理后子件越界：${JSON.stringify({ container: afterView.name, strategy, moved: res.moved, cols: afterView.cols, rows: afterView.rows, item: it })}`)
                }
              }
              if (res.moved === 0) {
                assert(rowsAfter.map((x) => x.id).join(',') === rowsBefore.join(','), '没有移动时不应新增或移除备份')
                assert(JSON.stringify(afterView) === JSON.stringify(beforeView), '没有移动时容器布局应保持')
                checked.push({ container: beforeView.name, strategy, moved: 0 })
                continue
              }
              const fresh = rowsAfter.find((x) => !rowsBefore.includes(x.id))
              assert(fresh && rowsAfter[0].id === fresh.id, `有移动时应产生新的最新写前备份：${JSON.stringify({ res, strategy, container: beforeView.name })}`)
              try {
                assert(JSON.stringify(afterView) !== JSON.stringify(beforeView), '报告有移动时容器布局应确实变化')
                return {
                  collected: rep.collected, containers: candidates.map((x) => `${x.name}:${x.items.length}`),
                  noChangeChecks: checked.length, container: beforeView.name, strategy,
                  moved: res.moved, overflow: res.overflow, backupId: fresh.id,
                }
              } finally {
                await api.phxBackup.restore(id, fresh.id)
                assert(JSON.stringify(await api.phxStash.box(id, beforeView.id)) === JSON.stringify(beforeView), '按本次整理备份回档应恢复容器整理前布局')
                assert(JSON.stringify(await api.phxStash.load(id)) === JSON.stringify(afterCollect), '回档后公开仓库应恢复归箱完成时的状态')
              }
            }
          }
          throw new Error(`归箱后的容器尝试各策略仍无移动，未覆盖有变更的整理写前备份分支：${JSON.stringify(checked)}`)
        } finally {
          await api.phxBackup.restore(id, collectBid)
          assert(JSON.stringify(await api.phxStash.load(id)) === JSON.stringify(state.baseline), '撤回归箱准备后应恢复原始仓库基线')
        }
      },
    },
  ],
}
