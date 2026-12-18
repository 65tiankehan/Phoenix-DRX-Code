// 只读冒烟：直接调用 src/lib/ipc.ts 导出的真实前端函数，经 Tauri invoke 到 Rust。
// run 必须写成箭头函数或普通函数表达式；函数体会注入页面，不能闭包引用 Node 侧变量。
// 断言只读取返回值和对象形状，不点击、不修改存档、不生成业务备份。
export default {
  name: 'readonly-ipc-function-smoke',
  write: false,
  cases: [
    {
      name: 'phxProfile.current → profile_current',
      run: async ({ api, assert }) => {
        const id = await api.phxProfile.current()
        assert(typeof id === 'string' && id.length > 0, 'profile_current 应返回当前隔离档 id')
        return { profileId: id }
      }
    },
    {
      name: 'phxProfile.load → profile_load',
      run: async ({ api, assert }) => {
        const id = await api.phxProfile.current()
        const hero = await api.phxProfile.load(id)
        assert(hero && hero.id === id, 'profile_load 应返回同一档案的概览')
        assert(typeof hero.nickname === 'string', '概览 nickname 应为字符串')
        assert(typeof hero.gameVersion === 'string', '概览 gameVersion 应为字符串')
        return { nickname: hero.nickname, level: hero.level, gameVersion: hero.gameVersion }
      }
    },
    {
      name: 'phxChar.load → char_load',
      run: async ({ api, assert }) => {
        const id = await api.phxProfile.current()
        const data = await api.phxChar.load(id)
        assert(data && typeof data.gameVersion === 'string', 'char_load 应返回带 gameVersion 的档案')
        assert(data.pmc && data.scav && typeof data.pmc.nickname === 'string' && typeof data.scav.nickname === 'string', 'char_load 应同时含 pmc/scav 两侧摘要')
        return { gameVersion: data.gameVersion, pmcLevel: data.pmc.level, scavLevel: data.scav.level, head: data.pmc.head, voice: data.pmc.voice }
      }
    },
    {
      name: 'phxHealth.load → health_load',
      run: async ({ api, assert }) => {
        const id = await api.phxProfile.current()
        const data = await api.phxHealth.load(id)
        assert(data && data.pmc && data.scav, 'health_load 应返回 pmc/scav 两侧状态')
        const pmcKeys = Object.keys(data.pmc)
        const scavKeys = Object.keys(data.scav)
        assert(pmcKeys.length > 0 && scavKeys.length > 0, '两侧健康状态都不应为空')
        return { pmcKeys, scavKeys }
      }
    },
    {
      name: 'phxStash.load → stash_load',
      run: async ({ api, assert }) => {
        const id = await api.phxProfile.current()
        const data = await api.phxStash.load(id)
        assert(data && Array.isArray(data.items) && Array.isArray(data.categories) && Array.isArray(data.addable), 'stash_load 应返回物品、分类、可添加清单')
        assert(data.gridCols > 0 && data.gridRows > 0, 'stash_load 应返回有效网格行列')
        return { items: data.items.length, gridCols: data.gridCols, gridRows: data.gridRows, hasModded: data.hasModded }
      }
    }
  ]
}
