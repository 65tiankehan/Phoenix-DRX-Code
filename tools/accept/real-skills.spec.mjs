// B1 技能域纯迁移验收：只连 quiet-accept 刚物化的隔离档，经已注册的
// skills_load / skills_save 真实命令读→无改动→改→回读→同值再保存。
// 不点击页面、不 mock 后端、不触碰产品 AppData 或真实存档。
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'

const ROOT = path.resolve('src-tauri/target/quiet-accept/appdata')
const RUNTIME = path.join(ROOT, 'semantics', 'SPT_Runtime')
const ID = '6b238731e798324858b36026'
const PROFILE = path.join(RUNTIME, 'user', 'profiles', `${ID}.json`)
const GLOBALS = path.join(RUNTIME, 'SPT_Data', 'database', 'globals.json')
const BACKUPS = path.join(ROOT, 'backups')

const assert = (ok, message) => {
  if (!ok) throw new Error(`验收断言失败：${message}`)
}
const sha256 = (bytes) => crypto.createHash('sha256').update(bytes).digest('hex')
const readRaw = () => fs.readFileSync(PROFILE)
const parse = (bytes) => JSON.parse(bytes.toString('utf8'))
const plain = (v) => v !== null && typeof v === 'object' && !Array.isArray(v)

const backupFiles = () => {
  if (!fs.existsSync(BACKUPS)) return []
  const out = []
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name)
      if (entry.isDirectory()) walk(full)
      else if (entry.isFile()) {
        const bytes = fs.readFileSync(full)
        out.push({ name: path.relative(BACKUPS, full).replaceAll('\\', '/'), size: bytes.length, sha256: sha256(bytes) })
      }
    }
  }
  walk(BACKUPS)
  return out.sort((a, b) => a.name.localeCompare(b.name))
}

// 有效写入前后逐路径语义比较：整数/字符串/结构严格，非整数浮点容忍末位表示差。
// 只允许显式列出的两个 Progress 路径变化，其余任何增删或值变化都记入 diff。
const compareSemantic = (before, after, at = '', diffs = [], floatText = []) => {
  const add = (beforeValue, afterValue) => diffs.push({ path: at || '$', before: beforeValue, after: afterValue })
  if (typeof before === 'number' && typeof after === 'number') {
    if (String(before) !== String(after)) floatText.push({ path: at, before, after })
    if (Number.isInteger(before) && Number.isInteger(after)) {
      if (before !== after) add(before, after)
    } else {
      const tolerance = 1e-12 * Math.max(1, Math.abs(before), Math.abs(after))
      if (Math.abs(before - after) > tolerance) add(before, after)
    }
    return diffs
  }
  if (Array.isArray(before) && Array.isArray(after)) {
    if (before.length !== after.length) {
      add({ length: before.length }, { length: after.length })
      return diffs
    }
    for (let i = 0; i < before.length; i += 1) compareSemantic(before[i], after[i], `${at}[${i}]`, diffs, floatText)
    return diffs
  }
  if (plain(before) && plain(after)) {
    const keys = new Set([...Object.keys(before), ...Object.keys(after)])
    for (const key of keys) {
      const p = at ? `${at}.${key}` : key
      if (!(key in before) || !(key in after)) add(before[key], after[key])
      else compareSemantic(before[key], after[key], p, diffs, floatText)
    }
    return diffs
  }
  if (!Object.is(before, after)) add(before, after)
  return diffs
}

export default {
  name: 'B1 技能编辑：真实命令双组写回、写前备份、未知字段保真与无改动零写入',
  backend: 'editor-real',
  route: '/skills',
  timeoutMs: 120000,
  async run(ctx) {
    assert(fs.existsSync(PROFILE), `隔离档不存在：${PROFILE}`)
    assert(path.resolve(PROFILE).startsWith(ROOT + path.sep), '隔离档必须位于 quiet-accept/appdata')
    const invoke = (name, args) =>
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`
    await ctx.waitFor(
      `location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,
      { timeoutMs: 30000, description: '真实 Tauri 页面就绪' }
    )

    const pass = []
    const record = (name, detail = true) => { pass.push({ name, detail }); return detail }
    const originalBytes = readRaw()
    const originalSha = sha256(originalBytes)
    const beforeRaw = parse(originalBytes)
    const backupsBefore = backupFiles()
    assert(backupsBefore.length === 0, '新物化的隔离档写前不应已有备份')
    const pmcSkillsBefore = beforeRaw.characters.pmc.Skills
    const scavSkillsBefore = beforeRaw.characters.scav.Skills
    const rawCommon = (id) => pmcSkillsBefore.Common.find((r) => r.Id === id)
    const rawMastering = (id) => pmcSkillsBefore.Mastering.find((r) => r.Id === id)
    assert(rawCommon('Endurance') && rawCommon('Pistol') && rawMastering('M4'), '隔离夹具应含 Endurance、Pistol、M4')
    record('隔离副本与写前基线', { profile: PROFILE, bytes: originalBytes.length, sha256: originalSha, backups: 0 })

    // 真实 Rust 读命令：输出形状必须仍为旧前端的 SkillsData 契约。
    const before = await ctx.evaluate(invoke('skills_load', { id: ID }))
    assert(JSON.stringify(Object.keys(before)) === JSON.stringify(['pmc', 'scav']), 'skills_load 顶层键应仅为 pmc/scav')
    for (const side of ['pmc', 'scav']) {
      assert(JSON.stringify(Object.keys(before[side])) === JSON.stringify(['common', 'mastering']), `${side} 应含 common/mastering`)
      for (const group of ['common', 'mastering']) {
        assert(Array.isArray(before[side][group]), `${side}.${group} 应为数组`)
        for (const row of before[side][group]) {
          assert(JSON.stringify(Object.keys(row).sort()) === JSON.stringify(['bot', 'cap', 'id', 'name', 'progress']), '每个技能行键集合应保持旧契约')
          assert(typeof row.id === 'string' && typeof row.name === 'string' && typeof row.bot === 'boolean' &&
            Number.isSafeInteger(row.progress) && Number.isSafeInteger(row.cap), '技能行字段类型应保持旧契约')
        }
      }
    }
    const pmcBefore = before.pmc
    const rowOf = (group, id) => pmcBefore[group].find((r) => r.id === id)
    const enduranceBefore = rowOf('common', 'Endurance')
    const pistolBefore = rowOf('common', 'Pistol')
    const m4Before = rowOf('mastering', 'M4')
    assert(enduranceBefore && pistolBefore && m4Before, '真实读应返回三行目标技能')
    const globals = parse(fs.readFileSync(GLOBALS))
    const m4Cfg = globals.config?.Mastering?.find?.((r) => r.Name === 'M4')
    assert(m4Cfg, '隔离库 globals 应含大写 config.Mastering 的 M4')
    const m4Cap = Math.trunc(m4Cfg.Level2) + Math.trunc(m4Cfg.Level3)
    assert(m4Before.cap === m4Cap && m4Cap !== 5100, `M4 上限应由领域规则得出 ${m4Cap}，实际 ${m4Before.cap}`)
    assert(pmcBefore.common.every((r) => r.cap === 5100) && pmcBefore.mastering.every((r) => Number.isSafeInteger(r.cap)), '普通技能固定 5100，熟练度各用自身上限')
    const rawPistolProgress = rawCommon('Pistol').Progress
    assert(Number.isInteger(rawPistolProgress) && rawPistolProgress === pistolBefore.progress, 'Pistol 原始整数进度应与真实读一致，才可验证同值零写入')
    await ctx.snapshot('skills-before', before)
    record('真实读输出形状与上限', { pmcCommon: pmcBefore.common.length, pmcMastering: pmcBefore.mastering.length, m4Cap, counts: [before.scav.common.length, before.scav.mastering.length] })

    // 1) 同值、空载荷、未知 Id、非法 side/group：都应无备份、无写入、磁盘字节不变。
    const same = { rows: [
      { side: 'pmc', group: 'Common', id: 'Pistol', progress: rawPistolProgress },
      { side: 'pmc', group: 'Common', id: 'NoSuchSkillB1', progress: 100 },
      { side: 'nope', group: 'Common', id: 'Endurance', progress: 100 },
      { side: 'pmc', group: 'Nope', id: 'Endurance', progress: 100 }
    ] }
    const sameResult = await ctx.evaluate(invoke('skills_save', { id: ID, data: same }))
    assert(sameResult && Object.keys(sameResult).sort().join(',') === 'backupPath' && sameResult.backupPath === null, '无实际变化应返回 backupPath:null')
    assert(sha256(readRaw()) === originalSha, '无实际变化后原档应逐字节不变')
    assert(JSON.stringify(backupFiles()) === JSON.stringify(backupsBefore), '无实际变化不应新增备份或改动备份目录')
    await ctx.snapshot('skills-noop-result', sameResult)
    record('无改动不写', { result: sameResult, diskSha: sha256(readRaw()), backups: backupFiles().length })

    // 2) 真实改动：PMC 普通 + 熟练各一项，保持输入都在自身上限内且不同于基线。
    const nextEndurance = 4099
    const nextM4 = 1234
    assert(nextEndurance !== enduranceBefore.progress && nextEndurance <= enduranceBefore.cap, 'Endurance 目标应为有效变更')
    assert(nextM4 !== m4Before.progress && nextM4 <= m4Before.cap, 'M4 目标应为有效变更')
    const changedResult = await ctx.evaluate(invoke('skills_save', { id: ID, data: { rows: [
      { side: 'pmc', group: 'Common', id: 'Endurance', progress: nextEndurance },
      { side: 'pmc', group: 'Mastering', id: 'M4', progress: nextM4 }
    ] } }))
    assert(changedResult?.backupPath && typeof changedResult.backupPath === 'string', '有效保存应返回写前备份路径')
    const resolvedBackup = path.resolve(changedResult.backupPath)
    assert(resolvedBackup.startsWith(BACKUPS + path.sep) && fs.existsSync(resolvedBackup), `写前备份应位于专用备份池：${resolvedBackup}`)
    assert(sha256(fs.readFileSync(resolvedBackup)) === originalSha, '写前备份应与原始档逐字节相同')
    const backupsAfter = backupFiles()
    assert(backupsAfter.length === 1 && backupsAfter[0].sha256 === originalSha, '备份池应恰好新增一份原档快照')
    const afterBytes = readRaw()
    const afterSha = sha256(afterBytes)
    assert(afterSha !== originalSha, '有效保存后原档应已变化')
    const afterRaw = parse(afterBytes)
    const commonIndex = afterRaw.characters.pmc.Skills.Common.findIndex((r) => r.Id === 'Endurance')
    const masteringIndex = afterRaw.characters.pmc.Skills.Mastering.findIndex((r) => r.Id === 'M4')
    const allowed = new Set([
      `characters.pmc.Skills.Common[${commonIndex}].Progress`,
      `characters.pmc.Skills.Mastering[${masteringIndex}].Progress`
    ])
    const rawDiffs = compareSemantic(beforeRaw, afterRaw)
    assert(rawDiffs.length === 2 && rawDiffs.every((d) => allowed.has(d.path)), '写后只有两个目标 Progress 允许变化，未知字段/其余技能/Scav 应保持：' + JSON.stringify(rawDiffs.slice(0, 8)))
    assert(rawDiffs.some((d) => d.path === `characters.pmc.Skills.Common[${commonIndex}].Progress` && d.after === nextEndurance), '磁盘 Endurance 应写入目标值')
    assert(rawDiffs.some((d) => d.path === `characters.pmc.Skills.Mastering[${masteringIndex}].Progress` && d.after === nextM4), '磁盘 M4 应写入目标值')
    assert(JSON.stringify(afterRaw.characters.scav.Skills) === JSON.stringify(scavSkillsBefore), 'Scav 两组及附属未知字段应原样保留')
    assert(afterRaw.characters.pmc.Skills.Points === pmcSkillsBefore.Points, 'Skills.Points 未知/附属字段应保留')
    await ctx.snapshot('skills-disk-after', { afterSha, rawDiffs, backups: backupsAfter })
    record('真实写回、写前备份、未知字段保真', { backupPath: resolvedBackup, beforeSha: originalSha, afterSha, rawDiffs, backups: backupsAfter })

    // 3) 再经真实读命令回读；除两个目标进度外，旧前端可见行应完全一致。
    const after = await ctx.evaluate(invoke('skills_load', { id: ID }))
    const expectedVisible = structuredClone(before)
    expectedVisible.pmc.common.find((r) => r.id === 'Endurance').progress = nextEndurance
    expectedVisible.pmc.mastering.find((r) => r.id === 'M4').progress = nextM4
    assert(JSON.stringify(after) === JSON.stringify(expectedVisible), '回读的整份可见数据应只有 Endurance/M4 的目标进度变化')
    await ctx.snapshot('skills-after', after)
    record('真实回读', { endurance: after.pmc.common.find((r) => r.id === 'Endurance').progress, m4: after.pmc.mastering.find((r) => r.id === 'M4').progress, visibleUnchangedExceptTargets: true })

    // 4) 再次用同一目标值保存：无改动必须零备份零写入。
    const repeatResult = await ctx.evaluate(invoke('skills_save', { id: ID, data: { rows: [
      { side: 'pmc', group: 'Common', id: 'Endurance', progress: nextEndurance },
      { side: 'pmc', group: 'Mastering', id: 'M4', progress: nextM4 }
    ] } }))
    assert(repeatResult?.backupPath === null, '同值重存应返回 backupPath:null')
    assert(sha256(readRaw()) === afterSha, '同值重存不应改写原档字节')
    assert(JSON.stringify(backupFiles()) === JSON.stringify(backupsAfter), '同值重存不应新增备份')
    await ctx.snapshot('skills-repeat-noop-result', repeatResult)
    record('写后再存幂等', { result: repeatResult, diskSha: sha256(readRaw()), backups: backupFiles().length })

    const summary = { passed: true, checks: pass, hashes: { original: originalSha, afterWrite: afterSha, final: sha256(readRaw()) }, backups: backupFiles(), rawDiffs }
    await ctx.snapshot('skills-summary', summary)
    return summary
  }
}
