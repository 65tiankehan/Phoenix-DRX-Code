// 只在核对过 SHA-256 的隔离档运行；经 ipc.ts 的真实函数到 Rust，不点击、不 mock。
// 覆盖原版角色的显示字段保存、成长联动、服装解锁/外观保存及 PMC 阵营切换，并回档到基线。
export default {
  name: 'character-appearance-functions',
  write: true,
  cases: [
    {
      name: '基线只读：角色当前外观在候选目录中，服装已拥有数与套数一致，记录写前状态',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxChar.load(id)
        assert(before && before.pmc && before.scav, '应读到 PMC 与 Scav')
        assert(before.pmc.side === 'Usec' && before.scav.side === 'Savage', '基线应为 Usec PMC 与固定 Savage Scav')
        assert(before.prestigePending === null && before.pmc.prestige === 0, '基线不应有待执行转生或转生等级')
        const options = await api.phxChar.options()
        const cloth = await api.phxClothing.load()
        assert(options.expTable.length > 1, '应读到可换算等级的经验表')
        assert(options.heads.some((x) => x.id === before.pmc.head) && options.voices.some((x) => x.id === before.pmc.voice), '概览当前头型与语音应有显示名候选')
        assert(cloth.heads.some((x) => x.id === cloth.currentHead) && cloth.voices.some((x) => x.id === cloth.currentVoice), '服装当前头型与语音应在同阵营候选中')
        assert(cloth.currentHead === before.pmc.head && cloth.currentVoice === before.pmc.voice, '概览与服装应读到同一当前外观')
        const owned = cloth.suits.filter((x) => x.owned).length
        assert(cloth.suits.length > owned && owned > 0 && cloth.ownedCount === owned, '基线应有已拥有和未拥有套装且计数一致')
        const rows = await api.phxBackup.list(id)
        assert(rows.length > 0 && rows.length <= 10, '隔离档应有可回档的备份')
        state.initialChar = before
        state.initialCloth = cloth
        state.initialRows = rows.map((x) => x.id)
        return { side: before.pmc.side, level: before.pmc.level, experience: before.pmc.experience, expTable: options.expTable.length, suits: cloth.suits.length, owned, heads: cloth.heads.map((x) => x.name), voices: cloth.voices.map((x) => x.name), backups: rows.length }
      }
    },
    {
      name: '保存角色显示字段与成长：PMC/Scav 昵称、PMC 下一等级起点经验写入，其他公开字段与 Scav 外观体征保持',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxChar.load(id)
        assert(JSON.stringify(before) === JSON.stringify(state.initialChar), '本用例应从基线开始')
        const options = await api.phxChar.options()
        const nextLevel = before.pmc.level + 1
        const start = options.expTable.slice(0, nextLevel).reduce((a, b) => a + b, 0)
        const end = start + options.expTable[nextLevel]
        assert(nextLevel < options.expTable.length && start > before.pmc.experience, '夹具的下一等级起点应高于当前经验')
        const data = { pmc: structuredClone(before.pmc), scav: structuredClone(before.scav) }
        data.pmc.nickname = 'Function Tester'
        data.pmc.level = nextLevel
        data.pmc.experience = start
        data.scav.nickname = 'Scav Tester'
        let saved = null
        let failure = ''
        try { saved = await api.phxChar.save(id, data) } catch (e) { failure = String(e?.message ?? e) }
        assert(!failure && saved && saved.backupPath, `保存应成功并给出写前备份：${failure}`)
        const bid = String(saved.backupPath).split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(rows[0].id === bid && rows.length === Math.min(10, state.initialRows.length + 1), '最新备份应为本次写前快照并遵守10份上限')
        const expected = structuredClone(before)
        expected.pmc.nickname = 'Function Tester'
        expected.pmc.level = nextLevel
        expected.pmc.experience = start
        expected.scav.nickname = 'Scav Tester'
        const after = await api.phxChar.load(id)
        assert(JSON.stringify(after) === JSON.stringify(expected), '重读角色应只反映所改昵称、等级和经验')
        assert(after.scav.side === before.scav.side && after.scav.head === before.scav.head && after.scav.voice === before.scav.voice && JSON.stringify(after.scav.health) === JSON.stringify(before.scav.health), 'Scav 阵营、外观和体征应保持')
        assert(JSON.stringify(after.pmc.health) === JSON.stringify(before.pmc.health) && after.pmc.head === before.pmc.head && after.pmc.voice === before.pmc.voice && after.pmc.pocketsTpl === before.pmc.pocketsTpl, 'PMC 健康、外观与口袋应保持')
        assert(start >= 0 && start < end && after.pmc.experience >= start && after.pmc.experience < end, '保存后的经验应落在新等级区间')
        state.baselineBackup = bid
        state.savedChar = after
        return { backupId: bid, pmc: { nickname: after.pmc.nickname, level: after.pmc.level, experience: after.pmc.experience, range: [start, end] }, scavNickname: after.scav.nickname, backups: rows.length }
      }
    },
    {
      name: '服装保存：增减解锁并选择另一组头型/语音，只更新两项外观与解锁；角色其他已保存字段保持',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const cloth = await api.phxClothing.load()
        assert(JSON.stringify(cloth) === JSON.stringify(state.initialCloth), '写服装前应与基线目录一致')
        const charBefore = await api.phxChar.load(id)
        assert(JSON.stringify(charBefore) === JSON.stringify(state.savedChar), '写服装前应保留上一用例的角色保存')
        const owned = cloth.suits.filter((x) => x.owned)
        const unowned = cloth.suits.filter((x) => !x.owned)
        const targetHead = cloth.heads.find((x) => x.id !== cloth.currentHead)
        const targetVoice = cloth.voices.find((x) => x.id !== cloth.currentVoice)
        assert(targetHead && targetVoice && unowned.length > 0 && owned.length > 0, '夹具应提供另一组合法外观与增减套装')
        const removed = owned[0]
        const added = unowned[0]
        const nextOwned = owned.slice(1).map((x) => x.suiteId).concat(added.suiteId)
        const backupPath = await api.phxClothing.save(nextOwned, targetHead.id, targetVoice.id)
        const bid = String(backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(bid && rows[0].id === bid && rows.length <= 10, '服装保存应产生本次写前快照且不超上限')
        const after = await api.phxClothing.load()
        assert(after.currentHead === targetHead.id && after.currentVoice === targetVoice.id, '重读应选中新的头型与语音')
        assert(after.ownedCount === nextOwned.length, '已拥有数量应等于提交的唯一套件数')
        for (const suit of after.suits) {
          assert(suit.owned === nextOwned.includes(suit.suiteId), `套装 ${suit.suiteId} 的解锁状态应匹配提交集合`)
        }
        assert(after.heads.some((x) => x.id === targetHead.id) && after.voices.some((x) => x.id === targetVoice.id), '新外观仍应在当前阵营候选内')
        const expected = structuredClone(state.savedChar)
        expected.pmc.head = targetHead.id
        expected.pmc.voice = targetVoice.id
        const charAfter = await api.phxChar.load(id)
        assert(JSON.stringify(charAfter) === JSON.stringify(expected), '重读角色应只有 PMC 头型和语音变化')
        state.appearanceWritten = { backupId: bid, removed: removed.suiteId, removedName: removed.name, added: added.suiteId, addedName: added.name, head: targetHead, voice: targetVoice, nextOwned }
        return { backupId: bid, removed: removed.name, added: added.name, head: targetHead.name, voice: targetVoice.name, owned: after.ownedCount }
      }
    },
    {
      name: '服装还原：提交基线解锁集合与原头型/语音，服装目录完全回到基线；角色显示字段仍保留',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const baseOwned = state.initialCloth.suits.filter((x) => x.owned).map((x) => x.suiteId)
        const backupPath = await api.phxClothing.save(baseOwned, state.initialCloth.currentHead, state.initialCloth.currentVoice)
        const bid = String(backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(bid && rows[0].id === bid && rows.length <= 10, '还原服装应产生本次写前快照')
        const restoredCloth = await api.phxClothing.load()
        assert(JSON.stringify(restoredCloth) === JSON.stringify(state.initialCloth), '服装目录应与基线完全一致')
        const charNow = await api.phxChar.load(id)
        assert(JSON.stringify(charNow) === JSON.stringify(state.savedChar), '还原外观不应撤销角色昵称或成长保存')
        state.clothRestoredBackup = bid
        return { backupId: bid, owned: restoredCloth.ownedCount, head: restoredCloth.currentHead, voice: restoredCloth.currentVoice, charStillSaved: true }
      }
    },
    {
      name: 'PMC 切换阵营：USEC 专属头型和语音失效时改为 BEAR 白名单内的稳定候选，角色与服装立即一致，其他字段保留',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxChar.load(id)
        assert(JSON.stringify(before) === JSON.stringify(state.savedChar), '切换阵营前应为已还原外观的角色保存态')
        const data = { pmc: structuredClone(before.pmc), scav: structuredClone(before.scav) }
        data.pmc.side = 'Bear'
        const saved = await api.phxChar.save(id, data)
        const bid = String(saved?.backupPath || '').split(/[\\/]/).pop().replace(/\.json$/, '')
        const rows = await api.phxBackup.list(id)
        assert(bid && rows[0].id === bid && rows.length <= 10, '切换阵营应产生本次写前快照')
        const after = await api.phxChar.load(id)
        const cloth = await api.phxClothing.load()
        const options = await api.phxChar.options()
        assert(!cloth.heads.some((x) => x.id === before.pmc.head), '测试前旧头型应属于 USEC 专属而不是 BEAR 候选')
        assert(!cloth.voices.some((x) => x.id === before.pmc.voice), '测试前旧语音应属于 USEC 专属而不是 BEAR 候选')
        assert(after.pmc.head !== before.pmc.head && cloth.heads.some((x) => x.id === after.pmc.head), 'BEAR 头型应失效并落到新阵营候选中')
        assert(after.pmc.voice !== before.pmc.voice && cloth.voices.some((x) => x.id === after.pmc.voice), 'BEAR 语音应失效并落到新阵营候选中')
        assert(after.pmc.head === cloth.currentHead && after.pmc.voice === cloth.currentVoice, '角色概览与服装页的当前外观应一致')
        assert(options.heads.some((x) => x.id === after.pmc.head) && options.voices.some((x) => x.id === after.pmc.voice), '角色选项与新阵营外观一致')
        const bearHeads = cloth.heads.map((x) => x.id).sort()
        const bearVoices = cloth.voices.map((x) => x.id).sort()
        assert(after.pmc.head === bearHeads[0] && after.pmc.voice === bearVoices[0], '失效外观应稳定落到候选编号最小项，不依赖界面语言排序')
        const expected = structuredClone(before)
        expected.side = 'Bear'
        expected.pmc.side = 'Bear'
        expected.pmc.head = after.pmc.head
        expected.pmc.voice = after.pmc.voice
        assert(JSON.stringify(after) === JSON.stringify(expected), '切换只应改变 PMC 阵营、失效外观与只读汇总字段，其他角色字段原样保留')
        assert(after.scav.side === before.scav.side, 'Scav 阵营应保持固定值')
        const optionsAlsoValid = options.heads.some((x) => x.id === after.pmc.head) && options.voices.some((x) => x.id === after.pmc.voice)
        state.switchBackup = bid
        return { backupId: bid, sideBefore: before.pmc.side, sideAfter: after.pmc.side, scavSide: after.scav.side, previousHead: before.pmc.head, repairedHead: after.pmc.head, previousVoice: before.pmc.voice, repairedVoice: after.pmc.voice, optionsAlsoValid, clothingHeads: cloth.heads.map((x) => x.name), clothingVoices: cloth.voices.map((x) => x.name), retainedOtherFields: true }
      }
    },
    {
      name: '回档到本次首笔写前基线：角色与服装公开数据恢复初始，首笔快照被消费且当前态留作写前快照',
      run: async ({ api, assert, profileId, state }) => {
        const id = profileId || await api.phxProfile.current()
        const baseline = state.baselineBackup
        const rowsBefore = await api.phxBackup.list(id)
        assert(rowsBefore.some((x) => x.id === baseline), '首笔写前快照应仍在10份窗口内')
        await api.phxBackup.restore(id, baseline)
        const rowsAfter = await api.phxBackup.list(id)
        assert(!rowsAfter.some((x) => x.id === baseline) && rowsAfter.length <= 10, '回档应消费所选快照且不超上限')
        const charNow = await api.phxChar.load(id)
        const clothNow = await api.phxClothing.load()
        assert(JSON.stringify(charNow) === JSON.stringify(state.initialChar), '回档后角色应恢复初始公开数据')
        assert(JSON.stringify(clothNow) === JSON.stringify(state.initialCloth), '回档后服装目录应恢复初始')
        return { restoredFrom: baseline, side: charNow.pmc.side, nickname: charNow.pmc.nickname, level: charNow.pmc.level, head: clothNow.currentHead, voice: clothNow.currentVoice, owned: clothNow.ownedCount, backups: rowsAfter.length, newestBackup: rowsAfter[0].id }
      }
    }
  ]
}
