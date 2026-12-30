/**
 * 导航单一来源：底部 dock 与顶栏「常去」tab 共用同一份路由 / 文案 / 图标定义。
 * 新增导航项只改这里，两处同步生效（图标统一为 path d 字符串数组，模板单一 {#each} 渲染）。
 */
import type { MessageKey } from '$lib/i18n/i18n.svelte'

export interface NavItem {
  path: NavPath
  key: MessageKey
  icon: string[]
}

/** 导航路由字面量联合：保证 resolve() 的强类型路由校验（NavItem 只允许这些正式入口） */
export type NavPath =
  | '/home'
  | '/character'
  | '/prestige'
  | '/map-unlock'
  | '/flea'
  | '/quests'
  | '/traders'
  | '/hideout'
  | '/stash'
  | '/expansions'
  | '/presets'
  | '/backup'
  | '/account'
  | '/settings'
  | '/about'

/** 角色域子页：dock「角色」与顶栏 tab 按分区归并高亮 */
const CHARACTER_SECTION = ['/character', '/skills', '/health']

/** 仓库域子页：Scav 装备与检视屏同归仓库域 */
const STASH_SECTION = ['/stash', '/inspect', '/scav']

export const NAV: NavItem[] = [
  {
    path: '/home',
    key: 'nav.home',
    icon: ['M3.5 10.5 12 3.5l8.5 7v9a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z', 'M9 20.5v-7h6v7']
  },
  {
    path: '/character',
    key: 'nav.character',
    icon: ['M12 4a4 4 0 1 0 0 8 4 4 0 1 0 0-8z', 'M4.5 21c.4-4.2 3.3-6.5 7.5-6.5s7.1 2.3 7.5 6.5']
  },
  {
    path: '/prestige',
    key: 'nav.prestige',
    icon: [
      'M20 8a8.5 8.5 0 0 0-15.8-1M4 3v4h4M4 16a8.5 8.5 0 0 0 15.8 1M20 21v-4h-4',
      'm12 8 1.5 2.9 3.1.4-2.3 2.2.6 3.1-2.9-1.6-2.9 1.6.6-3.1-2.3-2.2 3.1-.4z'
    ]
  },
  {
    path: '/map-unlock',
    key: 'nav.mapUnlock',
    icon: [
      'M3.5 6.5 9 4l6 2.5L20.5 4v13.5L15 20l-6-2.5L3.5 20zM9 4v13.5M15 6.5V20',
      'M12 10.4a1.6 1.6 0 1 0 0 3.2 1.6 1.6 0 1 0 0-3.2'
    ]
  },
  {
    path: '/flea',
    key: 'nav.flea',
    icon: [
      'M20.4 13.2l-7.2 7.2a2.3 2.3 0 0 1-3.2 0L3.5 13.9V3.5h10.4l6.5 6.5a2.3 2.3 0 0 1 0 3.2Z',
      'M8.1 8.1h.01'
    ]
  },
  {
    path: '/quests',
    key: 'nav.quests',
    icon: [
      'M4 6l1.4 1.4L8 4.8',
      'M4 12l1.4 1.4L8 10.8',
      'M4 18l1.4 1.4L8 16.8',
      'M11.5 6H20',
      'M11.5 12H20',
      'M11.5 18H20'
    ]
  },
  {
    path: '/traders',
    key: 'nav.traders',
    icon: ['M6 8h12l-1 12H7L6 8Z', 'M9 8V6.5a3 3 0 0 1 6 0V8']
  },
  {
    path: '/hideout',
    key: 'nav.hideout',
    icon: ['M3.5 10.5 12 3.5l8.5 7v9a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z', 'M8 20.5v-8h8v8M12 15.5v2']
  },
  {
    path: '/stash',
    key: 'nav.stash',
    icon: ['M3.5 8 12 3l8.5 5v10L12 21l-8.5-3zM3.5 8l8.5 3 8.5-3M12 11v10M7.8 5.5l8.4 3']
  },
  {
    path: '/expansions',
    key: 'nav.expansions',
    icon: ['M12 3.2 3.5 7.7 12 12.2l8.5-4.5L12 3.2Z', 'M3.5 12 12 16.5 20.5 12', 'M3.5 16.2 12 20.7l8.5-4.5']
  },
  {
    path: '/presets',
    key: 'nav.presets',
    icon: ['m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-2.9-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z']
  },
  {
    path: '/backup',
    key: 'nav.backup',
    icon: ['M4 10a8.2 8.2 0 1 1 2.3 8.4M4 4v6h6M12 7.5v5l3.2 2']
  },
  {
    path: '/account',
    key: 'nav.account',
    icon: [
      'M4 4.5h16a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 18V6A1.5 1.5 0 0 1 4 4.5z',
      'M9.5 10.2a2.2 2.2 0 1 0 0 4.4 2.2 2.2 0 1 0 0-4.4z',
      'M6.5 18.4c.7-2.2 1.9-3.2 3-3.2s2.3 1 3 3.2',
      'M15 10h4',
      'M15 13.2h4'
    ]
  },
  {
    path: '/settings',
    key: 'nav.settings',
    icon: [
      'M4 7h7M16 7h4M4 17h3M12 17h8',
      'M11 7a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0z',
      'M7 17a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0z'
    ]
  },
  {
    path: '/about',
    key: 'nav.about',
    icon: ['M12 2a10 10 0 1 0 0 20 10 10 0 1 0 0-20z', 'M12 16v-4', 'M12 8h.01']
  }
]

/**
 * 当前路径归并到导航项序号（角色域 / 仓库域子页归并到父项）；-1 = 未命中任何导航项。
 * dock 滑块定位与顶栏 tab 高亮都走这一个口径，避免两处亮法打架。
 */
export function navIndex(pathname: string): number {
  if (CHARACTER_SECTION.includes(pathname)) return NAV.findIndex((n) => n.path === '/character')
  if (STASH_SECTION.includes(pathname)) return NAV.findIndex((n) => n.path === '/stash')
  return NAV.findIndex((n) => n.path === pathname)
}

/**
 * 跨页跳转意图（一次性）：首页「口袋管理」要落到仓库页的「装备」栏，
 * 但 goto 只接受 resolve() 出来的纯路径（lint svelte/no-navigation-without-resolve，
 * 带 query 的字符串会被当成路由本身），所以用这个短生命周期变量传「打开哪个分栏」，
 * 目标页读一次就清空。
 */
export const navIntent: { stashTab: '' | 'equip'; checkup: boolean } = {
  stashTab: '',
  checkup: false
}
