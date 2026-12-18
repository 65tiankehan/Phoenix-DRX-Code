import { describe, expect, it } from 'vitest'
import {
  changedSkillRows,
  markSkillRowsSaved,
  normalizeSkillProgress,
  skillPoints,
  snapshotSkillProgress,
  stepSkillProgress
} from '../src/lib/skillsPatch'
import type { PhxSkillSideData, PhxSkillRow } from '../src/lib/ipc'

function row(id: string, progress: number, bot = false): PhxSkillRow {
  return { id, name: id, progress, cap: 5100, bot }
}

function side(common: PhxSkillRow[], mastering: PhxSkillRow[] = []): PhxSkillSideData {
  return { common, mastering }
}

describe('原版技能自动保存只提交改动行', () => {
  it('未操作时，即使普通技能和武器熟练带小数也不生成写盘载荷', () => {
    const pmc = side([row('Endurance', 109.970825), row('Health', 57.8457832)], [row('M4A1', 14.8499985)])
    const scav = side([row('Endurance', 0.5)])
    const saved = snapshotSkillProgress(pmc, scav)
    expect(changedSkillRows(pmc, scav, saved)).toEqual([])
  })

  it('点一次耐力只提交耐力，其他带小数或整数的行不进入载荷', () => {
    const pmc = side([row('Endurance', 109.970825), row('Strength', 37.1249962), row('BotReload', 0, true)])
    const scav = side([row('Endurance', 0.5)], [row('M4A1', 14.8499985)])
    const saved = snapshotSkillProgress(pmc, scav)
    pmc.common[0].progress = 200
    expect(changedSkillRows(pmc, scav, saved)).toEqual([
      { side: 'pmc', group: 'Common', id: 'Endurance', progress: 200 }
    ])
  })

  it('保存成功更新基线；再次编辑只发新改动，改回基线不发送', () => {
    const pmc = side([row('Endurance', 100), row('Strength', 37.1249962)])
    const scav = side([], [row('M4A1', 14.8499985)])
    const saved = snapshotSkillProgress(pmc, scav)
    pmc.common[0].progress = 200
    const first = changedSkillRows(pmc, scav, saved)
    markSkillRowsSaved(first, saved)
    expect(changedSkillRows(pmc, scav, saved)).toEqual([])
    pmc.common[0].progress = 300
    scav.mastering[0].progress = 100
    expect(changedSkillRows(pmc, scav, saved)).toEqual([
      { side: 'pmc', group: 'Common', id: 'Endurance', progress: 300 },
      { side: 'scav', group: 'Mastering', id: 'M4A1', progress: 100 }
    ])
    pmc.common[0].progress = 200
    expect(changedSkillRows(pmc, scav, saved)).toEqual([
      { side: 'scav', group: 'Mastering', id: 'M4A1', progress: 100 }
    ])
  })
})

describe('技能点数的展示、夹取与步进', () => {
  it('展示取最近整数，坏数值不显示 NaN', () => {
    expect(skillPoints(109.970825)).toBe(110)
    expect(skillPoints(0.4)).toBe(0)
    expect(skillPoints(NaN)).toBe(0)
    expect(skillPoints(Infinity)).toBe(0)
  })

  it('编辑点数为非负整数并夹到行上限，坏上限按 0', () => {
    expect(normalizeSkillProgress(37.6, 5100)).toBe(38)
    expect(normalizeSkillProgress(-3, 100)).toBe(0)
    expect(normalizeSkillProgress(130, 100)).toBe(100)
    expect(normalizeSkillProgress(NaN, 100)).toBe(0)
    expect(normalizeSkillProgress(50, NaN)).toBe(0)
    expect(normalizeSkillProgress(50, -10)).toBe(0)
  })

  it('步进从真实进度计算再取整，不从百位重新量化', () => {
    expect(stepSkillProgress(150, 100, 5100)).toBe(250)
    expect(stepSkillProgress(109.970825, 100, 5100)).toBe(210)
    expect(stepSkillProgress(100, -150, 5100)).toBe(0)
    expect(stepSkillProgress(5050, 100, 5100)).toBe(5100)
    expect(stepSkillProgress(NaN, 100, 5100)).toBe(100)
    expect(stepSkillProgress(100, Infinity, 5100)).toBe(100)
  })
})
