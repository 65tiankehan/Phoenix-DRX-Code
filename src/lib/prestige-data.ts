import type { MessageKey } from '$lib/i18n/i18n.svelte'

/** Approved read-only reference content, transcribed from the official SPT 5.0.0 template. */
export type PrestigeIcon = 'level' | 'quest' | 'skill' | 'hideout' | 'wallet'

export interface PrestigeRequirement {
  icon: PrestigeIcon
  category: MessageKey
  count: number | null
  line: MessageKey
  tokens?: Record<string, string | number>
}

export interface PrestigeRewards {
  keep: number
  tarcoin: number
  charisma: number
  cosmetics: number
  items: number
  extraDaily: number
  grid: string
  rows: number
}

export interface PrestigeTier {
  stage: number
  roman: string
  lede: MessageKey
  requirements: PrestigeRequirement[]
  rewards: PrestigeRewards
}

const level = (n: number): PrestigeRequirement => ({ icon: 'level', category: 'pre.reqCatLevel', count: null, line: 'pre.reqLevel', tokens: { n } })
const wallet = (amount: number): PrestigeRequirement => ({ icon: 'wallet', category: 'pre.reqCatWallet', count: null, line: 'pre.reqWallet', tokens: { amount: amount.toLocaleString('en-US') } })
const quests = (n: number): PrestigeRequirement => ({ icon: 'quest', category: 'pre.reqCatQuest', count: n, line: 'pre.reqQuests', tokens: { n } })
const skills = (str: number, end: number, cha: number): PrestigeRequirement => ({ icon: 'skill', category: 'pre.reqCatSkill', count: 3, line: 'pre.reqSkills', tokens: { str, end, cha } })
const hideout = (variant: 'A' | 'B'): PrestigeRequirement => ({ icon: 'hideout', category: 'pre.reqCatHideout', count: 3, line: variant === 'A' ? 'pre.reqHideoutA' : 'pre.reqHideoutB' })

export const PRESTIGE_TIERS: readonly PrestigeTier[] = [
  {
    stage: 1, roman: 'I', lede: 'pre.lede1',
    requirements: [level(15), wallet(5_000_000)],
    rewards: { keep: 10, tarcoin: 50, charisma: 100, cosmetics: 6, items: 2, extraDaily: 0, grid: '8 × 3', rows: 3 },
  },
  {
    stage: 2, roman: 'II', lede: 'pre.lede2',
    requirements: [level(25), quests(2), skills(10, 10, 7), hideout('A'), wallet(10_000_000)],
    rewards: { keep: 20, tarcoin: 50, charisma: 100, cosmetics: 5, items: 3, extraDaily: 2, grid: '8 × 4', rows: 4 },
  },
  {
    stage: 3, roman: 'III', lede: 'pre.lede3',
    requirements: [level(35), quests(3), skills(10, 10, 7), hideout('A'), wallet(15_000_000)],
    rewards: { keep: 30, tarcoin: 100, charisma: 100, cosmetics: 6, items: 3, extraDaily: 0, grid: '8 × 5', rows: 5 },
  },
  {
    stage: 4, roman: 'IV', lede: 'pre.lede4',
    requirements: [level(40), quests(3), skills(15, 15, 12), hideout('A'), wallet(15_000_000)],
    rewards: { keep: 40, tarcoin: 100, charisma: 100, cosmetics: 6, items: 2, extraDaily: 0, grid: '8 × 6', rows: 6 },
  },
  {
    stage: 5, roman: 'V', lede: 'pre.lede5',
    requirements: [level(47), quests(5), skills(20, 20, 20), hideout('B'), wallet(20_000_000)],
    rewards: { keep: 50, tarcoin: 100, charisma: 100, cosmetics: 6, items: 3, extraDaily: 0, grid: '8 × 7', rows: 7 },
  },
  {
    stage: 6, roman: 'VI', lede: 'pre.lede6',
    requirements: [level(47), quests(3), skills(20, 20, 20), hideout('B'), wallet(20_000_000)],
    rewards: { keep: 50, tarcoin: 200, charisma: 100, cosmetics: 5, items: 4, extraDaily: 0, grid: '8 × 8', rows: 8 },
  },
] as const

export type PrestigeMode = 'regular' | 'pve'

export function tierFor(stage: number): PrestigeTier {
  return PRESTIGE_TIERS.find((tier) => tier.stage === stage) ?? PRESTIGE_TIERS[0]
}

/** Date only: a claim is an archive mark, not a live timer. */
export function formatClaimDate(timestamp: number | null, locale: string): string | null {
  if (timestamp === null || !Number.isFinite(timestamp)) return null
  const milliseconds = Math.abs(timestamp) < 100_000_000_000 ? timestamp * 1000 : timestamp
  const date = new Date(milliseconds)
  if (Number.isNaN(date.getTime())) return null
  try {
    return new Intl.DateTimeFormat(locale, { year: 'numeric', month: '2-digit', day: '2-digit', timeZone: 'UTC' }).format(date)
  } catch {
    return date.toISOString().slice(0, 10)
  }
}
