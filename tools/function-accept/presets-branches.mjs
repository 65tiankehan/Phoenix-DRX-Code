// 隔离档专用：--profile 6b2251434dd54816a8b923e1 --allow-write。
// 经真实 ipc 函数覆盖预设漏项核对中新增的边界：重复加入/删除不存在项不留空备份、
// 混合导入部分失败、名称清洗与大小写冲突时的全部导出、单项移除与清空、最后回档。
// 真实文件选择窗、按钮与焦点不在本套函数验收范围内。
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'

const WEAPON_ID = '6b22521c4dd54816a8b9430a'
const ROOT = resolve('src-tauri/target/function-accept-presets').replaceAll('\\', '/')
rmSync(ROOT, { recursive: true, force: true })
mkdirSync(`${ROOT}/exports`, { recursive: true })
const base = JSON.parse(readFileSync('src-tauri/target/original-evidence/exports/export-M4A1.json', 'utf8'))
const valid = [
  ['valid-normal.json', '夹具主预设'],
  ['valid-a.json', '边缘/名称'],
  ['valid-b.json', '边缘:名称'],
  ['valid-case-upper.json', 'CaseMix'],
  ['valid-case-lower.json', 'casemix']
]
for (const [file, name] of valid) {
  writeFileSync(`${ROOT}/${file}`, JSON.stringify({ ...base, name }), 'utf8')
}
writeFileSync(`${ROOT}/invalid-json.json`, '{ not json', 'utf8')
writeFileSync(`${ROOT}/invalid-shape.json`, JSON.stringify({ id: 'x', name: '非武器', root: 'x', items: [] }), 'utf8')
const importPaths = [...valid.map(([file]) => `${ROOT}/${file}`), `${ROOT}/invalid-json.json`, `${ROOT}/invalid-shape.json`]
const exportDir = `${ROOT}/exports`
const singlePath = `${ROOT}/single-export.json`

export default {
  name: 'presets-original-edge-branches',
  write: true,
  cases: [
    {
      name: '加入预设：写入成功、保存写前基线备份、返回真实检视视图',
      run: async ({ api, assert, profileId, state }) => {
        const WEAPON_ID = '6b22521c4dd54816a8b9430a'
        const id = profileId || await api.phxProfile.current()
        const before = await api.phxPresets.load(id)
        assert(before && before.weapons.length === 0 && before.equipment.length === 0, '本套需从无预设的隔离基线开始')
        const backups0 = await api.phxBackup.list(id)
        await api.phxInspect.presetAdd(id, WEAPON_ID)
        const after = await api.phxPresets.load(id)
        assert(after.weapons.length === 1 && after.weapons[0].id === WEAPON_ID, '应新增一把源自库存 M4A1 的预设')
        assert(after.weapons[0].parts.length > 0, '新增预设应可展开真实零件')
        const backups1 = await api.phxBackup.list(id)
        assert(backups1.length === backups0.length + 1, '成功写盘应新增一份写前备份')
        assert(!backups0.some((r) => r.id === backups1[0].id), '最新备份应来自本次写入')
        state.baselineBackup = backups1[0].id
        return { presetId: WEAPON_ID, parts: after.weapons[0].parts.length, baselineBackup: state.baselineBackup }
      }
    },
    {
      name: '重复加入与检视预设：复查拒绝、磁盘与备份均不增；合法/不存在目标返回对应结果',
      run: async ({ api, assert, profileId }) => {
        const WEAPON_ID = '6b22521c4dd54816a8b9430a'
        const id = profileId || await api.phxProfile.current()
        const backups0 = await api.phxBackup.list(id)
        let rejected = ''
        try { await api.phxInspect.presetAdd(id, WEAPON_ID) } catch (e) { rejected = String(e?.message ?? e) }
        assert(rejected.includes('已在用户预设'), `重复加入应给出原版拒绝原因，实际：${rejected}`)
        const backups1 = await api.phxBackup.list(id)
        assert(backups1.length === backups0.length, '验证失败不得留下新的自动备份')
        const presets = await api.phxPresets.load(id)
        assert(presets.weapons.length === 1, '拒绝后预设数量应保持 1')
        const fromPreset = await api.phxInspect.inspectPreset(id, WEAPON_ID, WEAPON_ID)
        const fromStash = await api.phxInspect.inspect(id, WEAPON_ID)
        assert(fromPreset && fromStash && JSON.stringify(fromPreset) === JSON.stringify(fromStash), '同一子树从预设/库存检视应得到相同视图')
        assert(await api.phxInspect.inspectPreset(id, WEAPON_ID, 'missing-item') === null, '预设内不存在物品应无可检视结果')
        assert(await api.phxInspect.inspectPreset(id, 'missing-preset', WEAPON_ID) === null, '不存在预设应无可检视结果')
        return { rejected, parts: fromPreset.parts.length, backups: backups1.length }
      }
    },
    {
      name: '单项导出与缺失目标：真实导出文件，查无目标不留备份且不改变预设',
      run: new Function('ctx', `return (async () => {
        const { api, assert, profileId } = ctx
        const id = profileId || await api.phxProfile.current()
        const path = ${JSON.stringify(singlePath)}
        await api.phxPresets.export(id, 'weapon', ${JSON.stringify(WEAPON_ID)}, path)
        const backups0 = await api.phxBackup.list(id)
        let rejected = ''
        try { await api.phxPresets.remove(id, 'weapon', 'missing-preset') } catch (e) { rejected = String(e?.message ?? e) }
        assert(rejected.includes('查无该预设'), '移除不存在项应返回查无该预设，实际：' + rejected)
        const backups1 = await api.phxBackup.list(id)
        assert(backups1.length === backups0.length, '移除不存在项不得留下新的自动备份')
        const after = await api.phxPresets.load(id)
        assert(after.weapons.length === 1 && after.weapons[0].id === ${JSON.stringify(WEAPON_ID)}, '失败的移除不得改变已有预设')
        return { exportedTo: path, rejected, backups: backups1.length }
      })()`)
    },
    {
      name: '混合批量导入：五个有效件逐项改名避重并落盘，两个无效件按文件名回报，仅一次备份',
      run: new Function('ctx', `return (async () => {
        const { api, assert, profileId, state } = ctx
        const id = profileId || await api.phxProfile.current()
        const paths = ${JSON.stringify(importPaths)}
        const backups0 = await api.phxBackup.list(id)
        const result = await api.phxPresets.import(id, 'weapon', paths)
        assert(result.imported === 5 && result.failed.length === 2, '应导入 5 项并回报 2 项失败，实际：' + JSON.stringify(result))
        assert(result.failed.includes('invalid-json.json') && result.failed.includes('invalid-shape.json'), '失败项应保留对应文件名')
        assert(result.backupPath && result.backupPath.length > 0, '成功导入应返回写前备份路径')
        const backups1 = await api.phxBackup.list(id)
        assert(backups1.length === Math.min(10, backups0.length + 1), '一批混合导入应只新增一份写前备份（达到十份后轮换最旧一份）')
        assert(backups1[0].id !== backups0[0].id && !backups0.some((r) => r.id === backups1[0].id), '最新备份应来自本次导入')
        assert(result.backupPath.includes(backups1[0].id), '导入返回的备份路径应指向本次写前备份')
        const after = await api.phxPresets.load(id)
        assert(after.weapons.length === 6, '原有一项加五项有效导入应共 6 项')
        const imported = after.weapons.filter((b) => b.id !== ${JSON.stringify(WEAPON_ID)})
        assert(new Set(imported.map((b) => b.id)).size === 5 && !imported.some((b) => b.id === ${JSON.stringify(WEAPON_ID)}), '每项导入应获得不冲突的新 id')
        const names = imported.map((b) => b.name)
        for (const expected of ['夹具主预设', '边缘/名称', '边缘:名称', 'CaseMix', 'casemix']) assert(names.includes(expected), '导入应保留名称：' + expected)
        assert(imported.every((b) => b.parts.length > 0), '导入的每项均应可展开零件')
        state.importedIds = imported.map((b) => b.id)
        return { imported: result.imported, failed: result.failed, names, backupPath: result.backupPath }
      })()`)
    },
    {
      name: '全部导出：六项含斜杠/冒号与大小写冲突，后端返回六且逐一写出',
      run: new Function('ctx', `return (async () => {
        const { api, assert, profileId } = ctx
        const id = profileId || await api.phxProfile.current()
        const backups0 = await api.phxBackup.list(id)
        const n = await api.phxPresets.exportAll(id, 'weapon', ${JSON.stringify(exportDir)})
        assert(n === 6, '全部导出应返回 6，实际：' + n)
        const backups1 = await api.phxBackup.list(id)
        assert(backups1.length === backups0.length, '只读导出不得产生存档备份')
        const after = await api.phxPresets.load(id)
        assert(after.weapons.length === 6, '导出不得改变档案内预设')
        return { exported: n, directory: ${JSON.stringify(exportDir)} }
      })()`)
    },
    {
      name: '单项移除、清空与基线回档：每次成功写前有备份，清空武器回到无预设，最后从基线恢复',
      run: async ({ api, assert, profileId, state }) => {
        const WEAPON_ID = '6b22521c4dd54816a8b9430a'
        const id = profileId || await api.phxProfile.current()
        const target = state.importedIds[0]
        const backups0 = await api.phxBackup.list(id)
        const removed = await api.phxPresets.remove(id, 'weapon', target)
        assert(removed && removed.backupPath, '单项移除应返回写前备份')
        const mid = await api.phxPresets.load(id)
        assert(mid.weapons.length === 5 && !mid.weapons.some((b) => b.id === target), '应只移除指定预设')
        assert(mid.weapons.some((b) => b.id === WEAPON_ID), '其它预设应保留')
        const backups1 = await api.phxBackup.list(id)
        assert(backups1.length === Math.min(10, backups0.length + 1), '单项移除应新增一份写前备份（达到十份后轮换最旧一份）')
        assert(backups1[0].id !== backups0[0].id && !backups0.some((r) => r.id === backups1[0].id), '最新备份应来自本次单项移除')
        assert(removed.backupPath.includes(backups1[0].id), '单项移除返回的备份路径应来自本次写入')
        const cleared = await api.phxPresets.removeAll(id, 'weapon')
        assert(cleared && cleared.backupPath, '清空应返回写前备份')
        const empty = await api.phxPresets.load(id)
        assert(empty.weapons.length === 0 && empty.equipment.length === 0, '清空后武器预设和原有的空装备列表均应保持为空')
        const backups2 = await api.phxBackup.list(id)
        assert(backups2.length === Math.min(10, backups1.length + 1), '清空应新增一份写前备份（达到十份后轮换最旧一份）')
        assert(backups2[0].id !== backups1[0].id && !backups1.some((r) => r.id === backups2[0].id), '最新备份应来自本次清空')
        assert(cleared.backupPath.includes(backups2[0].id), '清空返回的备份路径应来自本次写入')
        assert(backups2.some((r) => r.id === state.baselineBackup), '首笔写入前基线备份应仍在清单')
        await api.phxBackup.restore(id, state.baselineBackup)
        const restored = await api.phxPresets.load(id)
        assert(restored.weapons.length === 0 && restored.equipment.length === 0, '回档后应恢复无预设基线')
        const backups3 = await api.phxBackup.list(id)
        assert(!backups3.some((r) => r.id === state.baselineBackup), '回档应消耗所选写前备份')
        return { removed: target, cleared: 5, restoredFrom: state.baselineBackup, remainingBackups: backups3.length }
      }
    }
  ]
}
