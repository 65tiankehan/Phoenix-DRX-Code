// 只读检查：看当前隔离档的角色转生状态，不写入。
export default {
  name: 'isolated-profile-state',
  cases: [{
    name: '读取角色与转生元数据',
    run: async ({ api }) => {
      const id = await api.phxProfile.current()
      const char = await api.phxChar.load(id)
      return {
        id,
        hasChar: !!char,
        prestigeMax: char?.prestigeMax,
        prestigeRecords: char?.prestigeRecords,
        prestigePending: char?.prestigePending,
        pmcPrestige: char?.pmc?.prestige,
        pmcLevel: char?.pmc?.level,
        scavLevel: char?.scav?.level,
        options: char ? Object.fromEntries(Object.entries(await api.phxChar.options()).map(([k, v]) => [k, Array.isArray(v) ? v.length : 0])) : null
      }
    }
  }]
}
