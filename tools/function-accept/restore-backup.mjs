// 把一次函数级验收的写前备份经真实 phxBackup.restore 回档到隔离档。
// 用法：设置 PHX_RESTORE_BACKUP_ID 为目标备份 id，并带 --profile 与 --allow-write。
const backupId = process.env.PHX_RESTORE_BACKUP_ID || ''
if (!/^\d{4}-\d\d-\d\dT\d\d-\d\d-\d\d-\d{3}Z$/.test(backupId)) {
  throw new Error('PHX_RESTORE_BACKUP_ID 应为备份文件名去掉 .json 的完整时间戳')
}

export default {
  name: 'restore-isolated-profile-backup',
  write: true,
  cases: [
    {
      name: `phxBackup.restore → ${backupId}`,
      // 函数会被 toString 后注入页面，因此把已校验的备份标识写成函数体内的字面量。
      run: new Function('ctx', `return (async () => {
        const selected = ${JSON.stringify(backupId)};
        const { api, assert, profileId } = ctx;
        const id = profileId || await api.phxProfile.current();
        const before = await api.phxBackup.list(id);
        assert(before.some((r) => r.id === selected), '所选备份必须仍在隔离档的备份清单中');
        await api.phxBackup.restore(id, selected);
        const after = await api.phxBackup.list(id);
        assert(!after.some((r) => r.id === selected), '回档消费所选备份');
        assert(after.length >= 1 && after[0].id > selected, '覆盖前的当前态应留在新的写前备份');
        const stash = await api.phxStash.load(id);
        assert(stash && stash.items.length === 231, '基线回档后库存应为 231 条');
        return { restoredFrom: selected, newestBackup: after[0].id, items: stash.items.length };
      })()`)
    }
  ]
}
