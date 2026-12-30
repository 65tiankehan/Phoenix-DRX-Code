import { invoke } from '@tauri-apps/api/core'

/**
 * 与旧 Electron preload 同语义的 Tauri invoke 封装。
 * 命名约定：旧 IPC 通道 `server:pick` → Rust 命令 `server_pick`（t11 落地）。
 * 窗口操作不在此层：直接使用 @tauri-apps/api/window（见 PhxTitlebar）。
 *
 * 领域铁律：profile_save 在 Rust 侧必须先落备份再写档案。
 */

export type PhxServerCheck = 'ok' | 'exe' | 'profiles'

export interface PhxServerStatus {
  check: PhxServerCheck
  profileCount: number
  name: string
}

export interface PhxServerRow extends PhxServerStatus {
  id: string
  path: string
}

export interface PhxAddResult {
  id: string
  duplicate: boolean
  status: PhxServerStatus
}

export interface PhxProfileMeta {
  id: string
  nickname: string
  side: string
  level: number
}

export interface PhxProfileHero extends PhxProfileMeta {
  gameVersion: string
  rub: string
  usd: string
  eur: string
}

export interface PhxSaveResult {
  backupPath: string | null
}

export const phxServer = {
  pick: (): Promise<string | null> => invoke('server_pick'),
  add: (path: string): Promise<PhxAddResult> => invoke('server_add', { path }),
  list: (): Promise<PhxServerRow[]> => invoke('server_list'),
  remove: (id: string): Promise<void> => invoke('server_remove', { id }),
  use: (id: string): Promise<boolean> => invoke('server_use', { id }),
  current: (): Promise<PhxServerRow | null> => invoke('server_current')
}

export const phxProfile = {
  list: (): Promise<PhxProfileMeta[]> => invoke('profile_list'),
  load: (id: string): Promise<PhxProfileHero | null> => invoke('profile_load', { id }),
  save: (id: string): Promise<PhxSaveResult> => invoke('profile_save', { id }),
  current: (): Promise<string | null> => invoke('profile_current'),
  use: (id: string): Promise<void> => invoke('profile_use', { id })
}

/** 应用级标志（启动页/引导页首启编排） */
export interface PhxAppFlags {
  splashSeen: boolean
  onboarded: boolean
}

export const phxApp = {
  flags: (): Promise<PhxAppFlags> => invoke('app_flags'),
  markSplashSeen: (): Promise<void> => invoke('mark_splash_seen'),
  markOnboarded: (): Promise<void> => invoke('mark_onboarded')
}

// —— 公告（Opendata 公开仓；启动 toast 消费）——

/** 公告类型：announce 常规公告 / tip 小贴士 / sponsor 推广（首页动态条与未读判定按类型分流） */
export type PhxAnnouncementKind = 'announce' | 'tip' | 'sponsor'

/** 单条公告；字段名对齐 Rust AnnouncementItem serde camelCase 输出 */
export interface PhxAnnouncement {
  id: string
  title: string
  body: string
  kind: PhxAnnouncementKind
  /** 失效时间（ISO 8601）；过期条目前端不展示，null 表示长期有效 */
  until: string | null
  actionLabel: string | null
  actionUrl: string | null
}

export interface PhxAnnouncementPayload {
  announcements: PhxAnnouncement[]
  /** remote 远端 / cache 本地缓存 / none 无数据（仅诊断用，展示不按来源分支） */
  source: string
}

/** 公告拉取：三镜像 → 缓存回退 → killSwitch 均在 Rust 侧完成 */
export const phxAnnouncement = {
  fetch: (): Promise<PhxAnnouncementPayload> => invoke('announcement_fetch')
}

/** 托盘面板（自绘弹窗，/tray 路由）；几何定位与收起均由 Rust 侧裁决 */
export const phxTray = {
  showMain: (): Promise<void> => invoke('app_show_main'),
  quit: (): Promise<void> => invoke('app_quit'),
  openProfilesDir: (): Promise<void> => invoke('tray_open_profiles_dir'),
  hide: (): Promise<void> => invoke('tray_hide'),
  reportHeight: (h: number): Promise<void> => invoke('tray_report_height', { h })
}

// —— 设置页（15-settings）——

/** 问题处理三态：ask 询问我如何处理 / fix 自动修复 / ignore 自动忽略（对齐参考枚举 IssuesAction） */
export type PhxIssueHandling = 'ask' | 'fix' | 'ignore'

export interface PhxSettings {
  /** 启动时静默检查更新（手动检查不受此开关限制；对齐 Rust Settings checkUpdates） */
  checkUpdates: boolean
  /** 自动补全缺失的武器精通/专精等级（对齐 Rust Settings autoAddMasterings） */
  autoAddMasterings: boolean
  /** 自动补全缺失的 Scav 技能等级（对齐 Rust Settings autoAddScavSkills） */
  autoAddScavSkills: boolean
  /** 首页动态条是否展示赞助推荐（关闭后槽位回退公告/小贴士；对齐 Rust Settings showSponsor） */
  showSponsor: boolean
  /** 是否显示真实物品图标（关闭后一律用首字色块；对齐 Rust Settings itemIcons） */
  itemIcons: boolean
  /** 商人头像是否用节日版（关闭后用普通头像；对齐 Rust Settings festiveAvatars） */
  festiveAvatars: boolean
  issueHandling: PhxIssueHandling
  /** AI 助手配置（对齐 Rust Settings ai；密钥不在其中，存系统凭据库） */
  ai: PhxAiSettings
}

/** AI 三件套 + 开关（字段名对齐 Rust AiSettings serde camelCase） */
export interface PhxAiSettings {
  enabled: boolean
  provider: string
  baseUrl: string
  model: string
  pageEntries: boolean
}

/** AI 配置视图（密钥只回「有没有 + 尾 4 位」，对齐 Rust AiConfigView） */
export interface PhxAiConfigView extends PhxAiSettings {
  hasKey: boolean
  keyHint: string | null
}

/** AI 助手底座（稿图 30；密钥永不出 Rust） */
export const phxAi = {
  getConfig: (): Promise<PhxAiConfigView> => invoke('ai_get_config'),
  setConfig: (config: PhxAiSettings): Promise<void> => invoke('ai_set_config', { config }),
  setKey: (key: string): Promise<void> => invoke('ai_set_key', { key }),
  clearKey: (): Promise<void> => invoke('ai_clear_key'),
  detectOllama: (): Promise<string[] | null> => invoke('ai_detect_ollama'),
  testConnection: (): Promise<string> => invoke('ai_test_connection'),
  chat: (body: Record<string, unknown>): Promise<{ content?: string; tool_calls?: unknown[] }> =>
    invoke('ai_chat', { body })
}

export const phxSettings = {
  get: (): Promise<PhxSettings> => invoke('settings_get'),
  set: (settings: PhxSettings): Promise<void> => invoke('settings_set', { settings }),
  openDataDir: (): Promise<void> => invoke('settings_open_data_dir'),
  reset: (): Promise<void> => invoke('settings_reset'),
  restart: (): Promise<void> => invoke('settings_restart')
}

// —— 角色页（03-character）——

export interface PhxCharVital {
  current: number
  maximum: number
}

export interface PhxCharHealth {
  head: PhxCharVital
  chest: PhxCharVital
  stomach: PhxCharVital
  leftArm: PhxCharVital
  rightArm: PhxCharVital
  leftLeg: PhxCharVital
  rightLeg: PhxCharVital
  hydration: PhxCharVital
  energy: PhxCharVital
}

export interface PhxCharSide {
  side: string
  nickname: string
  level: number
  experience: number
  /** 转生等级（`Info.PrestigeLevel`），仅 PMC 有意义；上限见 `PhxCharData.prestigeMax` */
  prestige: number
  head: string
  voice: string
  health: PhxCharHealth
  pocketsTpl: string
}

/** 「准备转生」结果（`prestige_prepare` 返回值） */
export interface PhxPrestigePrep {
  /** 写入的待执行档位 */
  level: number
  /** 写入前的备份路径 */
  backupPath: string | null
}

export interface PhxCharData {
  side: string
  aid: string
  gameVersion: string
  /** 转生上限（`templates/prestige.json` 的 elements 数，4.1.6 = 4）；0 表示读不到，前端禁用编辑 */
  prestigeMax: number
  /** PMC 已完成的转生记录条数（`pmc.Prestige` 字典长度，只读） */
  prestigeRecords: number
  /** 已准备但尚未执行的转生档位（`spt.pendingPrestige.prestigeLevel`）；null 表示没有待执行的转生 */
  prestigePending: number | null
  pmc: PhxCharSide
  scav: PhxCharSide
}

export interface PhxCharOptionItem {
  id: string
  name: string
}

export interface PhxCharPocketItem {
  id: string
  name: string
  slots: number
  specialSlots: number
}

export interface PhxCharOptions {
  expTable: number[]
  voices: PhxCharOptionItem[]
  heads: PhxCharOptionItem[]
  pockets: PhxCharPocketItem[]
}

export interface PhxCharSaveData {
  pmc: PhxCharSide
  scav: PhxCharSide
}

/** 角色页：读全量 / 选项 / 写回（写回侧 Rust 先落备份） */
export const phxChar = {
  load: (id: string): Promise<PhxCharData | null> => invoke('char_load', { id }),
  options: (): Promise<PhxCharOptions> => invoke('char_options'),
  save: (id: string, data: PhxCharSaveData): Promise<PhxSaveResult> =>
    invoke('char_save', { id, data }),
  /**
   * 准备转生：只写 `spt.pendingPrestige`，真正的清档与转移由服务器在玩家进游戏「重置角色」时执行。
   * `level` 必须是当前转生等级的下一档（服务器按 `clamp(PrestigeLevel - 1, 0, max - 1)` 取档）。
   */
  prestigePrepare: (id: string, level: number): Promise<PhxPrestigePrep> =>
    invoke('prestige_prepare', { id, level }),
  /** 取消已准备的转生（删掉 `spt.pendingPrestige`），返回备份路径 */
  prestigeCancel: (id: string): Promise<string | null> => invoke('prestige_cancel', { id })
}

// —— 商人页（04-traders）——

/** base.json 单等级段下限（前端联动口径：升级补下限 / 手改反推等级） */
export interface PhxTraderLevel {
  minSalesSum: number
  minStanding: number
}

export interface PhxTraderRow {
  id: string
  /** 当前语言的显示名（含 SPT 5 新商人），缺失或未公开时为空串 */
  nickname: string
  /** 英文显示名；供原版商人格副标题使用，不含内部标识 */
  englishName: string
  /** 头像 data URL（images/trader/avatar/<avatarId>.png）；服务端无图时为 null */
  avatar: string | null
  loyaltyLevel: number
  salesSum: number
  standing: number
  unlocked: boolean
  /** 等级上限（base.json 等级段数） */
  maxLevel: number
  /** 各等级段下限（base.json 缺失为空，联动退化为保持当前值） */
  levels: PhxTraderLevel[]
}

export interface PhxTradersData {
  traders: PhxTraderRow[]
  ragfair: { rating: number }
}

export interface PhxTraderSaveRow {
  id: string
  loyaltyLevel: number
  salesSum: number
  standing: number
  unlocked: boolean
}

export interface PhxTradersSaveData {
  traders: PhxTraderSaveRow[]
  ragfair: number
}

/** 商人页：读全量 / 写回（写回侧 Rust 先落备份，Fence 自动同步 Scav 好感） */
export const phxTraders = {
  load: (id: string): Promise<PhxTradersData | null> => invoke('traders_load', { id }),
  save: (id: string, data: PhxTradersSaveData): Promise<PhxSaveResult> =>
    invoke('traders_save', { id, data })
}

// —— 任务页（05-quests）——

export interface PhxQuestRow {
  qid: string
  type: string // Standart / Weekly / Daily / Daily_Savage
  trader: string // 查无 "unknown"
  status: string
  startTime: number
  statusTimers: Record<string, number>
  questName: string
  unlockHint?: string
  condTotal: number // 完成条件总数（templates conditions，三桶已合并）
  condDone: number // 已达成的条件条数（档案 completedConditions ∩ 条件 id）
  condFlags: boolean[] // 逐条条件是否完成（与模板条件顺序一致；超过 40 条时为空）
  rewardExp: number // 奖励摘要：经验
  rewardStanding: number // 奖励摘要：商人好感
  rewardMoney: number // 奖励摘要：卢布现金
  story: boolean // 主线剧情任务只读，由服务端剧情流程推进
}

export interface PhxQuestsData {
  rows: PhxQuestRow[]
  missing: PhxQuestRow[] // templates − 档案 − 事件任务，带判型与名字，供补齐缺失
  traderNames: Record<string, string> // 当前语言的商人显示名（含 SPT 5 新增商人）
}

export interface PhxQuestsSaveData {
  rows: { qid: string; status: string }[]
}

/** 任务页：读全量 / 写回（写回侧 Rust 先落备份，状态修正 + 联动配方增量在 Rust 侧完成） */
export const phxQuests = {
  load: (id: string): Promise<PhxQuestsData | null> => invoke('quests_load', { id }),
  save: (id: string, data: PhxQuestsSaveData): Promise<PhxSaveResult> =>
    invoke('quests_save', { id, data })
}

// —— 技能页（06-skills）——

export interface PhxSkillRow {
  id: string
  name: string // 本地化名；无映射回退 Id（BotReload/BotSound 即此形态）
  progress: number
  cap: number // 普通技能 5100；武器熟练 = globals Level2+Level3
  bot: boolean // bot 开头的机器人内部技能，「全部拉满」跳过
}

export interface PhxSkillSideData {
  common: PhxSkillRow[]
  mastering: PhxSkillRow[]
}

export interface PhxSkillsData {
  pmc: PhxSkillSideData
  scav: PhxSkillSideData
}

export interface PhxSkillsSaveRow {
  side: string // pmc / scav
  group: string // Common / Mastering
  id: string
  progress: number
}

export interface PhxSkillsSaveData {
  rows: PhxSkillsSaveRow[]
}

/** 技能页：读全量 / 写回（写回侧 Rust 先落备份，Progress 夹取 0..cap 在 Rust 侧完成） */
export const phxSkills = {
  load: (id: string): Promise<PhxSkillsData | null> => invoke('skills_load', { id }),
  save: (id: string, data: PhxSkillsSaveData): Promise<PhxSaveResult> =>
    invoke('skills_save', { id, data })
}

// —— 健康页（07-health）——

export interface PhxHealthVital {
  current: number
  maximum: number
}

export interface PhxHealthSide {
  head: PhxHealthVital
  chest: PhxHealthVital
  stomach: PhxHealthVital
  leftArm: PhxHealthVital
  rightArm: PhxHealthVital
  leftLeg: PhxHealthVital
  rightLeg: PhxHealthVital
  hydration: PhxHealthVital
  energy: PhxHealthVital
}

export interface PhxHealthData {
  pmc: PhxHealthSide
  scav: PhxHealthSide
}

export interface PhxHealthSaveData {
  pmc: PhxHealthSide
  scav: PhxHealthSide
}

/** 健康页：读全量 / 写回（写回侧 Rust 先落备份，当前 > 上限时上限抬高在 Rust 侧兜底） */
export const phxHealth = {
  load: (id: string): Promise<PhxHealthData | null> => invoke('health_load', { id }),
  save: (id: string, data: PhxHealthSaveData): Promise<PhxSaveResult> =>
    invoke('health_save', { id, data })
}

// —— 藏身处页（08-hideout，仅 PMC）——

export interface PhxHideoutAreaRow {
  type: number
  level: number
  maxLevel: number // areas.json stages 数 − 1
  name: string
  parentType: number | null // 父区域 type（父子联动用）
}

export interface PhxHideoutRecipeRow {
  id: string
  name: string // 最终产品本地化名；无映射回退模板 id
  productTpl: string
  area: string
  added: boolean // 已在存档解锁清单（UnlockedInfo.unlockedProductionRecipe）
}

export interface PhxHideoutCraftRow {
  id: string
  name: string
  productTpl: string
  area: string
  finished: boolean // progress ≥ productionTime（参考 IsFinished）
  progress: number // 单位小时（参考 SetFinished 折算口径）
  productionTime: number
  startTimestamp: number
}

export interface PhxHideoutData {
  areas: PhxHideoutAreaRow[]
  recipes: PhxHideoutRecipeRow[]
  crafts: PhxHideoutCraftRow[]
}

export interface PhxHideoutAreaSet {
  type: number
  level: number
}

export interface PhxHideoutCraftSet {
  recipeId: string
  progress: number
  productionTime: number
  startTimestamp: number
}

export interface PhxHideoutSaveData {
  areas: PhxHideoutAreaSet[]
  unlocked: string[]
  crafts: PhxHideoutCraftSet[]
}

/** 藏身处页：读全量 / 写回（写回侧 Rust 先落备份；区域父子联动与卡控在 Rust 侧兜底） */
export const phxHideout = {
  load: (id: string): Promise<PhxHideoutData | null> => invoke('hideout_load', { id }),
  save: (id: string, data: PhxHideoutSaveData): Promise<PhxSaveResult> =>
    invoke('hideout_save', { id, data })
}

// —— 仓库页（09-stash，仅 PMC）——

/** 物品余量与上限；耐久上限可改，医疗与资源的模板上限只读。 */
export interface PhxItemLimitRow {
  kind: 'durability' | 'medical' | 'resource'
  current: number
  maximum: number
  editableMaximum: boolean
}

export interface PhxItemLimitsInput {
  current?: number
  maximum?: number
}

export interface PhxStashItemRow {
  id: string
  name: string
  tpl: string
  count: number // StackObjectsCount，缺省 1
  modded: boolean // tpl 不在服务器物品库
  isWeapon: boolean
  isContainer: boolean
  w: number // 模板占格宽（items.json _props.Width）
  h: number // 模板占格高
  x: number // 格位 X；容器内子件无 location 时为 -1
  y: number // 格位 Y；同上
  rot: boolean // location.r === 'Vertical'
  /** 口袋物品的格名（pocket1..pocket4）；其他行没有这个字段 */
  slotId?: string
  /** 可由存档实例表示的余量与上限；不适用时省略 */
  limit?: PhxItemLimitRow
}

export interface PhxEquipSlotRow {
  slot: string // 存档 slotId 字段名（前端走 i18n 槽名映射）
  item: PhxStashItemRow | null
}

export interface PhxAddCategoryRow {
  id: string
  name: string
  parentId: string | null
}

export interface PhxAddItemRow {
  tpl: string
  name: string
  shortName: string
  desc: string
  categoryId: string
  /** 模板占格：只有 1×1 的物品放得进口袋 */
  w: number
  h: number
  /** 新生成时可采用同一套余量规则；不适用时省略 */
  limit?: PhxItemLimitRow
}

export interface PhxStashData {
  /** 仓库根物品 id（顶层物品 parentId）；跨父级转移时作为父级 id */
  stashId: string
  /** PMC 口袋容器物品 id（无口袋为空串）；口袋格与特殊槽都挂在这个父级下 */
  pocketsId: string
  rubles: number
  dollars: number
  euros: number
  bonusRows: number
  gridCols: number // 仓库列数（取不到为 0，前端退回列表）
  gridRows: number
  hasModded: boolean
  items: PhxStashItemRow[]
  equipment: PhxEquipSlotRow[]
  pockets: PhxStashItemRow[]
  /** SPT 5 口袋容器内 SpecialSlot*（独立装备槽语义，不属于口袋网格） */
  specialSlots: PhxEquipSlotRow[]
  categories: PhxAddCategoryRow[]
  addable: PhxAddItemRow[]
}

export type PhxStashOp =
  | { op: 'addMoney'; tpl: string; amount: number }
  | { op: 'setBonusRows'; count: number }
  | { op: 'removeItems'; ids: string[] }
  | { op: 'addItem'; tpl: string; count?: number; fillAmmo?: boolean; limits?: PhxItemLimitsInput }
  | { op: 'setItemLimits'; id: string; current?: number; maximum?: number }
  | { op: 'addBuild'; presetId: string }
  /** 仓库顶层物品拖动摆放：只改存档里的 location.x / y / r */
  | { op: 'moveItem'; id: string; x: number; y: number; rot: boolean }
  /** 口袋（四个 1×1 格）：放一件物品 / 换格 / 取出到仓库 */
  | { op: 'addToPocket'; tpl: string }
  | { op: 'moveInPocket'; id: string; slot: string }
  | { op: 'pocketTakeOut'; id: string }
  /** SPT 5 特殊槽换位：仅改 slotId；目标空则移入，占用则双向过滤器校验后互换 */
  | { op: 'moveInSpecialSlot'; id: string; slot: string }

export interface PhxStashSaveData {
  ops: PhxStashOp[]
}

/** 跨父级单件转移落点：仓库/容器网格传 slotId+x+y+rot；口袋/特殊槽只传 slotId（Rust 同名结构 camelCase） */
export interface PhxStashTransferDestination {
  slotId?: string
  x?: number
  y?: number
  rot?: boolean
}

/** Rust `StashTransferRequest`：一次只移动（或与占用件互换）itemId 这一件，不增删、不改数值 */
export interface PhxStashTransferRequest {
  itemId: string
  fromParentId: string
  toParentId: string
  destination: PhxStashTransferDestination
}

/** 一键整理选项（Rust `organize::OrganizeOpts`，字段名按 serde camelCase） */
export interface PhxOrganizeOpts {
  strategy: 'category' | 'size' | 'keep' | 'name'
  corner: 'tl' | 'bl' | 'tr' | 'br'
  padTop: number
  padBottom: number
  /** 前 N 行保持原样（玩家手动摆放区） */
  keepRows: number
  /** 归箱：把散装物品按过滤器收进选定箱型 */
  collect: boolean
  /** 参与归箱 / 补建的箱型 key（ammo / money / grenade / meds / items / weapon / thicc / thiccWeapon） */
  boxes: string[]
  /** 缺箱时补建（只补选中的、且仓库一个都没有的箱型） */
  createBoxes: boolean
  /** 合并同类堆叠（同型号弹药 / 钱） */
  mergeStacks: boolean
  /** 已装箱的东西也重排（默认关：只填空位，不动玩家摆好的箱内布局） */
  repack: boolean
  /** 整理范围：安全箱内部（默认关；打开才会碰安全箱） */
  scopeSecure: boolean
  /** 整理范围：口袋（只把 1×1 的东西塞进空口袋） */
  scopePockets?: boolean
  /** 整理范围：胸挂（只填空位，不动已摆好的） */
  scopeRig?: boolean
  /** 收掉多余行（默认关；只减附加行数，模板行数不动） */
  shrinkRows?: boolean
}

export interface PhxOrganizeMove {
  id: string
  tpl: string
  name: string
  x: number
  y: number
  rot: boolean
  fromX: number
  fromY: number
  fromRot: boolean
}

/** 整理报告：`moved`/`overflow` 是件数，`rows*` 是用到多少行，`largestFree*` 是最大连续空区 */
export interface PhxOrganizeReport {
  moved: number
  items: number
  occupied: number
  freeCells: number
  rowsBefore: number
  rowsAfter: number
  largestFreeBefore: number
  largestFreeAfter: number
  overflow: number
  /** 归箱件数 / 补建箱数 / 合并掉的堆叠件数 */
  collected: number
  created: number
  merged: number
  /** 被收进箱子的物品 id（格子上标「箱」用） */
  collectedIds: string[]
  /** 安全箱内重排件数（范围勾了安全箱才有值） */
  secureMoved: number
  /** 塞进空口袋的件数 */
  pocketFilled: number
  /** 塞进胸挂空位的件数 */
  rigFilled: number
  evicted: number
  /** 收掉的附加行数（0 = 没动；只在勾了「收掉多余行」且确实有空行时非 0） */
  rowsFreed: number
  /** 写盘前的自动备份绝对路径；`null` 表示这次没写盘 */
  backup: string | null
  warnings: string[]
  plan: PhxOrganizeMove[]
}

/** 体检发现（Rust `checkup::CheckupIssue`，字段名按 serde camelCase） */
export interface PhxCheckupIssue {
  code: string
  severity: 'error' | 'warn'
  detail: string
  itemId: string | null
  name: string
}

export interface PhxCheckupCount {
  code: string
  n: number
}

/** 体检报告：只读，一个字节都不写 */
export interface PhxCheckupReport {
  totalItems: number
  containers: number
  errors: number
  warns: number
  counts: PhxCheckupCount[]
  issues: PhxCheckupIssue[]
}

/** 仓库页：读全量 / 写回（写回侧 Rust 先落备份，op 列表逐条执行；放置引擎在 Rust 侧） */
export const phxStash = {
  load: (id: string): Promise<PhxStashData | null> => invoke('stash_load', { id }),
  save: (id: string, data: PhxStashSaveData): Promise<PhxSaveResult> =>
    invoke('stash_save', { id, data }),
  /** 单件跨父级转移/互换：校验通过才备份一次并原子写回读；成功返回备份路径，需重载仓库 */
  transferItem: (id: string, request: PhxStashTransferRequest): Promise<PhxSaveResult> =>
    invoke('stash_transfer_item', { id, request }),
  /** 一键整理：`dryRun = true` 只算不写（预览），`false` 落盘（写前自动备份） */
  organize: (id: string, opts: PhxOrganizeOpts, dryRun: boolean): Promise<PhxOrganizeReport> =>
    invoke('stash_organize', { id, opts, dryRun }),
  /** 存档体检（只读）：列出游戏可能不认的地方，不写盘 */
  checkup: (id: string): Promise<PhxCheckupReport> => invoke('stash_checkup', { id }),
  /** 打开一个容器：返回格子尺寸与子件（容器内移动的第一步） */
  box: (id: string, containerId: string, slot?: string): Promise<PhxBoxView> =>
    invoke('stash_box', { id, containerId, slot: slot ?? null }),
  /** 只整理一个容器内部（写前自动备份；策略同抽屉里的四选一） */
  tidyBox: (id: string, containerId: string, strategy?: string): Promise<PhxTidyResult> =>
    invoke('stash_tidy_box', { id, containerId, strategy: strategy ?? null })
}

/** 单容器整理的结果 */
export interface PhxTidyResult {
  moved: number
  overflow: number
}

/** 容器视图：格子尺寸 + 子件（子件的 x/y/rot 是它在该容器网格里的位置） */
export interface PhxBoxView {
  id: string
  name: string
  tpl: string
  slot: string
  cols: number
  rows: number
  grids: number
  items: PhxStashItemRow[]
}

/** 物品图鉴：分类树 + 全量物品行（只读，服务端数据库直读） */
export interface PhxCatalogCategory {
  id: string
  name: string
  parent: string | null
  /** 相对根节点的层级：1 = 一级分类 */
  depth: number
  count: number
}

export interface PhxCatalogItem {
  tpl: string
  name: string
  short: string
  /** 最贴近的叶子分类 id */
  leaf: string
  w: number
  h: number
  stack: number
  price: number
  rarity: string
}

export interface PhxCatalog {
  categories: PhxCatalogCategory[]
  items: PhxCatalogItem[]
  orphans: number
}

export const phxEncyclopedia = {
  catalog: (): Promise<PhxCatalog | null> => invoke('encyclopedia_catalog')
}

/** 一键全部检视：数据库物品总数 / 已检视 / 剩余（写档走 examine_all，失败即抛） */
export interface PhxExamineData {
  total: number
  examined: number
  remaining: number
}

export const phxExamine = {
  status: (): Promise<PhxExamineData> => invoke('examine_status'),
  all: (): Promise<string | null> => invoke('examine_all')
}

/** 清理 mod 物品：四类计数 + 样本（存档引用了数据库里已不存在的 id） */
export interface PhxModCleanData {
  items: number
  encyclopedia: number
  quests: number
  builds: number
  total: number
  samples: string[]
}

export interface PhxModCleanResult {
  removed: number
  backup: string | null
}

export const phxModClean = {
  scan: (): Promise<PhxModCleanData> => invoke('mods_scan'),
  clean: (): Promise<PhxModCleanResult> => invoke('mods_clean')
}

/** 物品图标缓存（磁盘在 `%APPDATA%\com.phoenix.drx\icons`，来源 assets.tarkov.dev） */
export interface PhxIconStat {
  files: number
  bytes: number
}

export const phxIcons = {
  /** 只查本地缓存，不联网 */
  cached: (tpls: string[]): Promise<Record<string, string>> => invoke('icons_cached', { tpls }),
  /** 缺的按需下载后一并返回（404 属正常：容器类与新物品没有图标） */
  ensure: (tpls: string[]): Promise<Record<string, string>> => invoke('icons_ensure', { tpls }),
  stat: (): Promise<PhxIconStat> => invoke('icons_stat')
}

/** Scav 装备 / 口袋页数据（装备槽 + 口袋物品 + 口袋容器名；与 PMC 仓库装备同构） */
export interface PhxScavData {
  equipment: PhxEquipSlotRow[]
  pockets: PhxStashItemRow[]
  /** SPT 5 特殊槽；Scav 支持余量/耐久上限编辑、合法移动/互换与显式单件删除 */
  specialSlots: PhxEquipSlotRow[]
  pocketsName: string
}

/** Scav 写回：删除 / 编辑余量或耐久上限 / 特殊槽间移动互换；仅作用于 Scav 库存 */
export type PhxScavOp =
  | { op: 'removeItems'; ids: string[] }
  | { op: 'setItemLimits'; id: string; current?: number; maximum?: number }
  | { op: 'moveInSpecialSlot'; id: string; slot: string }

export interface PhxScavSaveData {
  ops: PhxScavOp[]
}

/** Scav 装备 / 口袋页：读全量 / 写回（写回侧 Rust 先落备份） */
export const phxScav = {
  load: (id: string): Promise<PhxScavData | null> => invoke('scav_load', { id }),
  save: (id: string, data: PhxScavSaveData): Promise<PhxSaveResult> =>
    invoke('scav_save', { id, data })
}

export interface PhxBuildPartRow {
  id: string
  name: string
  tpl: string
  slotId: string
  modded: boolean
}

/** 武器改装视图：根武器基础值 + 在库零件累加（后坐力百分比公式在 Rust 侧） */
export interface PhxBuildView {
  id: string
  name: string
  rootTpl: string
  rootName: string
  ergonomics: number
  recoilUp: number
  recoilBack: number
  hasModded: boolean
  parts: PhxBuildPartRow[]
}

/** 检视 / 图鉴页：检视档案内武器 + 服务器全局武器预设（只读）+ 预设写回与导出 */
export const phxInspect = {
  inspect: (id: string, itemId: string): Promise<PhxBuildView | null> =>
    invoke('inspect_weapon', { id, itemId }),
  /** 预设内物品：预设 items 是独立数组，传预设 id + 该物品 id */
  inspectPreset: (id: string, presetId: string, itemId: string): Promise<PhxBuildView | null> =>
    invoke('inspect_preset', { id, presetId, itemId }),
  loadGlobalBuilds: (): Promise<PhxBuildView[]> => invoke('builds_global'),
  presetAdd: (id: string, itemId: string): Promise<void> => invoke('preset_add', { id, itemId }),
  exportPreset: (path: string, presetId: string): Promise<void> =>
    invoke('preset_export', { path, presetId }),
  exportWeapon: (id: string, itemId: string, path: string): Promise<void> =>
    invoke('weapon_export', { id, itemId, path })
}

/** 装备预设视图：13 槽（含口袋容器内直接子项）+ 是否含服务器外物品 */
export interface PhxEquipmentPresetView {
  id: string
  name: string
  slots: PhxEquipSlotRow[]
  pockets: PhxStashItemRow[]
  specialSlots: PhxEquipSlotRow[]
  hasModded: boolean
}

export interface PhxPresetsData {
  weapons: PhxBuildView[]
  equipment: PhxEquipmentPresetView[]
}

export interface PhxImportResult {
  imported: number
  failed: string[]
  backupPath: string | null
}

/** 预设页：用户武器 / 装备预设的读取、增删、入仓、导入导出（写入侧 Rust 先落备份） */
export const phxPresets = {
  load: (id: string): Promise<PhxPresetsData | null> => invoke('presets_load', { id }),
  remove: (id: string, kind: 'weapon' | 'equipment', target: string): Promise<PhxSaveResult> =>
    invoke('build_remove', { id, kind, target }),
  removeAll: (id: string, kind: 'weapon' | 'equipment'): Promise<PhxSaveResult> =>
    invoke('builds_remove_all', { id, kind }),
  toStash: (id: string, kind: 'weapon' | 'equipment', target: string): Promise<PhxSaveResult> =>
    invoke('build_to_stash', { id, kind, target }),
  import: (id: string, kind: 'weapon' | 'equipment', paths: string[]): Promise<PhxImportResult> =>
    invoke('build_import', { id, kind, paths }),
  export: (id: string, kind: 'weapon' | 'equipment', target: string, path: string): Promise<void> =>
    invoke('build_export', { id, kind, target, path }),
  exportAll: (id: string, kind: 'weapon' | 'equipment', dir: string): Promise<number> =>
    invoke('builds_export_all', { id, kind, dir })
}

// —— 应用更新（17-update 薄窗 + 设置页手动检查）——

/** 更新状态机；tag = phase，字段名对齐 Rust UpdateStatus serde camelCase 输出 */
export type PhxUpdateStatus =
  | { phase: 'idle' }
  | { phase: 'checking' }
  | { phase: 'available'; version: string; notes: string }
  | { phase: 'notAvailable' }
  | { phase: 'downloading'; version: string; received: number; total: number | null }
  | { phase: 'downloaded'; version: string; notes: string }
  | { phase: 'error'; message: string }

/** 全局状态广播事件名（Rust app.emit；薄窗挂载先 getStatus 取快照再 listen） */
export const PHX_UPDATE_EVENT = 'update://status'

/** 更新链：检查（manual 时有结果即开薄窗）/ 下载（后台任务，关窗不打断）/ 安装（退出跑安装器） */
export const phxUpdate = {
  getStatus: (): Promise<PhxUpdateStatus> => invoke('update_get_status'),
  check: (manual?: boolean): Promise<PhxUpdateStatus> =>
    invoke('update_check', { manual: manual ?? false }),
  download: (): Promise<void> => invoke('update_download'),
  install: (): Promise<void> => invoke('update_install'),
  openWindow: (): Promise<void> => invoke('update_open_window'),
  dismiss: (): Promise<void> => invoke('update_dismiss'),
  /** 【dev 专用】广播假更新状态并开薄窗（三态视觉调试）；正式包返回错误 */
  devMock: (phase: 'available' | 'downloading' | 'downloaded'): Promise<void> =>
    invoke('update_dev_mock', { phase })
}

// —— 形象与服装（角色页 tab，稿图 31；字段名对齐 Rust clothing.rs serde camelCase）——

/** 套装条目（目录来自 traders 各目录下的 suits.json；owned=customisationUnlocks 含该 suiteId） */
export interface PhxSuit {
  suiteId: string
  traderId: string
  name: string
  owned: boolean
}

/** 头型/语音候选（bots/*.json appearance 键） */
export interface PhxLookOption {
  id: string
  name: string
}

export interface PhxClothingData {
  suits: PhxSuit[]
  heads: PhxLookOption[]
  voices: PhxLookOption[]
  currentHead: string
  currentVoice: string
  ownedCount: number
}

export const phxClothing = {
  load: (profileId?: string): Promise<PhxClothingData> => invoke('clothing_load', { profileId }),
  save: (ownedSuiteIds: string[], head: string, voice: string, profileId?: string): Promise<string | null> =>
    invoke('clothing_save', { ownedSuiteIds, head, voice, profileId })
}

// —— 套装军械库（预设页 tab，稿图 32；字段名对齐 Rust arsenal.rs serde camelCase）——

export interface PhxArsenalPiece {
  kind: string
  name: string | null
  detail: string
}

export interface PhxArsenalSet {
  id: string
  name: string
  tier: string
  desc: string
  priceRub: number
  weapon: PhxArsenalPiece | null
  pieces: PhxArsenalPiece[]
  resolvable: boolean
}

export const phxArsenal = {
  load: (): Promise<PhxArsenalSet[]> => invoke('arsenal_load'),
  apply: (setId: string, weaponOnly: boolean): Promise<string | null> =>
    invoke('arsenal_apply', { setId, weaponOnly })
}

// —— AI 助手执行器（稿图 29；白名单六类操作，tag=kind 对齐 Rust AiOp serde）——

export type PhxAiOp =
  | { kind: 'skillsAll'; level: number }
  | { kind: 'tradersMax' }
  | { kind: 'questsComplete'; qids: string[] }
  | { kind: 'moneySet'; rub?: number | null; eur?: number | null; usd?: number | null }
  | { kind: 'clothingUnlockAll'; head?: string | null; voice?: string | null }
  | { kind: 'setLook'; head?: string | null; voice?: string | null }
  | { kind: 'arsenalApply'; setId: string; weaponOnly: boolean }

export interface PhxOpResult {
  index: number
  ok: boolean
  error: string | null
}

export interface PhxAssistantContext {
  version: string
  skills: string[]
  traders: string[]
  quests: [string, string][]
  suits: string[]
  arsenal: [string, string][]
  heads: string[]
  voices: string[]
}

export const phxAssistant = {
  context: (): Promise<PhxAssistantContext> => invoke('assistant_context'),
  execute: (ops: PhxAiOp[]): Promise<PhxOpResult[]> => invoke('assistant_execute', { ops })
}

// —— 问题检测（13 屏：保存拦截弹窗 + 仪表台问题清单）——

/** 问题行（字段名对齐 Rust IssueRow serde camelCase 输出；描述文案由前端按 kind 组装） */
export interface PhxIssueRow {
  id: string
  kind: 'dup' | 'trader-level' | 'quest-level' | 'quest-status' | 'quest-loyalty' | 'quest-standing'
  side: string | null
  traderName: string | null
  questName: string | null
  questTraderName: string | null
  targetQuestName: string | null
  targetTraderName: string | null
  /** trader-level/quest-level = 整数；quest-status = 状态枚举名（前端用 quests.st.* 本地化）；quest-standing = 已格式化两位小数 */
  requiredText: string
}

export interface PhxIssuesFixResult {
  remaining: PhxIssueRow[]
  backupPath: string | null
}

/** 问题检测：扫描（只读）与修复（选中行逐条修，先备份后写盘，返回重扫剩余） */
export const phxIssues = {
  scan: (id: string): Promise<PhxIssueRow[]> => invoke('issues_scan', { id }),
  fix: (id: string, issueIds: string[]): Promise<PhxIssuesFixResult> =>
    invoke('issues_fix', { id, issueIds })
}

// —— 备份管理（14 屏）——

/** 备份行（id = 备份文件主名，timeMs = 生成时间毫秒；Rust 侧已按时间倒序） */
export interface PhxBackupRow {
  id: string
  timeMs: number
}

/** 备份链：列表（倒序）/ 回档（当前档案先备份 → 选中备份覆盖 → 消耗）/ 删除单份 */
export const phxBackup = {
  list: (id: string): Promise<PhxBackupRow[]> => invoke('backup_list', { id }),
  restore: (id: string, backupId: string): Promise<void> =>
    invoke('backup_restore', { id, backupId }),
  delete: (id: string, backupId: string): Promise<void> =>
    invoke('backup_delete', { id, backupId })
}

// —— GitHub 登录与云同步（设置页 GitHub 账号分区；合并引擎在前端 sync store）——

/** 登录会话（字段名对齐 Rust AuthStatus serde camelCase 输出） */
export interface PhxAuthStatus {
  configured: boolean
  login: string | null
  avatarUrl: string | null
}

/** 配对码登录起步（字段名对齐 Rust DeviceCodeStart serde camelCase 输出） */
export interface PhxDeviceCodeStart {
  userCode: string
  verificationUri: string
  /** 配对码有效期（秒） */
  expiresIn: number
  /** 建议轮询间隔（秒，Rust 侧已按此节奏轮询，前端仅用于展示倒计时） */
  interval: number
}

/** 云端 settings 四键（全部可缺：远端可能没有该键） */
export interface PhxSyncSettings {
  soundEnabled?: boolean
  motionEnabled?: boolean
  locale?: string
  readAnnouncements?: string[]
}

/** 拉取结果（字段名对齐 Rust PullResult serde camelCase 输出；未登录/远端无数据 settings = null） */
export interface PhxPullResult {
  settings: PhxSyncSettings | null
  updatedAt: string | null
}

/** GitHub 登录链：会话读取 / 配对码起步 / 取消等待 / 退出登录（Rust 侧轮询与凭据落库） */
export const phxAuth = {
  status: (): Promise<PhxAuthStatus> => invoke('auth_is_configured'),
  deviceStart: (): Promise<PhxDeviceCodeStart> => invoke('auth_device_start'),
  deviceCancel: (): Promise<void> => invoke('auth_device_cancel'),
  logout: (): Promise<void> => invoke('auth_logout')
}

/** 云同步链：拉取（只读）/ 推送（写入；「立即同步」由前端编排 pull → 有脏键才 push） */
export const phxSync = {
  pull: (): Promise<PhxPullResult> => invoke('sync_pull'),
  push: (settings: PhxSyncSettings): Promise<void> => invoke('sync_push', { settings })
}

/** 登录事件（Rust app.emit；成功载荷 = PhxAuthStatus，失败载荷 = {code, message}，message 为 Rust 中文串，前端按 code 映射文案） */
export const PHX_AUTH_DEVICE_SUCCESS = 'auth:device-success'
export const PHX_AUTH_DEVICE_ERROR = 'auth:device-error'
/** 会话变更广播（登录成功/退出登录共用；载荷 = {configured, login}） */
export const PHX_AUTH_SESSION_CHANGED = 'auth:session-changed'

// —— 内容索引（只读）——

/** 库不认识的条目：同一 tpl 出现多次只算一行，count 记件数 */
export interface PhxIndexUnknown {
  tpl: string
  count: number
  parent: string | null
}

/** 库里「名字 + 占地」撞车、模板不同的候选 */
export interface PhxIndexDup {
  name: string
  tpls: string[]
}

/** 已手工指定的未知项：只写索引，不改档案 */
export interface PhxIndexMapped {
  tpl: string
  target: string
  count: number
}

/** 索引报告：库 × 档案的对照结果，落盘在 %APPDATA%\com.phoenix.drx\index\ */
export interface PhxIndexReport {
  profile: string
  dbFingerprint: string
  profileFingerprint: string
  builtMs: number
  fromCache: boolean
  tplCount: number
  itemCount: number
  usedTplCount: number
  knownTplCount: number
  unknown: PhxIndexUnknown[]
  mapped: PhxIndexMapped[]
  dups: PhxIndexDup[]
  path: string
}


/** 档案间同步：预览结果（changes/conflicts 都是纯计算结果，落盘与否看 shaAfter 是否为空） */
export interface PhxSyncChange {
  domain: string
  strategy: string
  added: number
  updated: number
  skipped: number
}
export interface PhxSyncConflict {
  domain: string
  key: string
}
export interface PhxSyncPreview {
  source: string
  target: string
  shaBefore: string
  shaAfter: string | null
  backup: string | null
  changes: PhxSyncChange[]
  conflicts: PhxSyncConflict[]
}
export interface PhxSyncUndo {
  restored: boolean
  sha: string
}

export const phxIndex = {
  report: (): Promise<PhxIndexReport> => invoke('index_report'),
  /** 把库不认识的 tpl 指到一件库认识的模板（只写索引） */
  map: (tpl: string, target: string): Promise<void> => invoke('index_map', { tpl, target }),
  unmap: (tpl: string): Promise<void> => invoke('index_unmap', { tpl })
}

export const phxProfileSync = {
  preview: (sourceId: string): Promise<PhxSyncPreview> => invoke('sync_preview', { sourceId }),
  apply: (sourceId: string, expectedTarget: string): Promise<PhxSyncPreview> =>
    invoke('sync_apply', { sourceId, expectedTarget }),
  undo: (): Promise<PhxSyncUndo> => invoke('sync_undo')
}

// —— 跨版本迁移（0.4.x 迁移器 MVP）：物品域 + 护甲插板 + R1/R2 ——
// 字段名逐个对照 src-tauri/src/migrate.rs 的 #[serde(rename_all = "camelCase")] 结构体。
export interface PhxMigrateSummary {
  total: number
  exact: number
  renamed: number
  missing: number
  platesAdded: number
  armorZeroed: number
  errors: number
  warnings: number
}
export interface PhxMigrateEntry {
  level: string
  code: string
  localId: string
  from: string
  to: string | null
  detail: string
  candidates: string[]
}
export interface PhxPlateAdd {
  armorId: string
  slot: string
  tpl: string
  durability: number
  maxDurability: number
}
export interface PhxInvariantReport {
  i1UniqueIds: boolean
  i2ParentChain: boolean
  i3PlateSlots: boolean
  i5Stacks: boolean
  i6Weapons: boolean
  i7Count: boolean
  detail: string[]
  i6Ids: string[]
}
export interface PhxMigratePlan {
  profile: string
  fromDb: string
  toDb: string
  shaBefore: string
  shaAfter: string | null
  backup: string | null
  verified: boolean
  writesNothing: boolean
  summary: PhxMigrateSummary
  entries: PhxMigrateEntry[]
  plates: PhxPlateAdd[]
  invariants: PhxInvariantReport
}
export interface PhxMigrateUndo {
  restored: boolean
  sha: string
}
export interface PhxMigrateEnv {
  currentDb: string | null
  currentProfile: string | null
}
export interface PhxMigrateExport {
  path: string
  bytes: number
}

export const phxMigrate = {
  /** 当前登记服务器的 database 目录 + 当前档案 id（作为表单默认值） */
  env: (): Promise<PhxMigrateEnv> => invoke('migrate_env'),
  /** 只算不写：返回失败清单与「会不会写」 */
  preview: (fromDb: string, toDb: string): Promise<PhxMigratePlan> => invoke('migrate_preview', { fromDb, toDb }),
  /** 写当前档案：先自动备份，再原子写，再从磁盘读回复验 */
  apply: (fromDb: string, toDb: string, profilePath?: string): Promise<PhxMigratePlan> =>
    invoke('migrate_apply', { fromDb, toDb, ...(profilePath ? { profilePath } : {}) }),
  /** 撤回上一次迁移（按备份字节恢复并核对 sha256） */
  undo: (): Promise<PhxMigrateUndo> => invoke('migrate_undo'),
  /** 把报告导出成 JSON 到数据目录 migrate-reports/，供用户反馈 */
  exportReport: (kind: string, report: unknown): Promise<PhxMigrateExport> =>
    invoke('migrate_export_report', { kind, report })
}

/** 扩展中心：字段与 src-tauri/src/expansion.rs 的 serde camelCase 输出一一对应。 */
export type PhxExpansionCategory = 'outfit' | 'hideout' | 'stash' | 'voice'
export interface PhxExpansionPiece {
  id: string
  name: string
  owned: boolean
  editable: boolean
}
export interface PhxExpansionOffer {
  id: string
  category: PhxExpansionCategory
  name: string
  description: string
  price: number
  owned: boolean
  editable: boolean
  removable: boolean
  ownedUnits: number
  totalUnits: number
  rowsCount: number | null
  art: string | null
  pieces: PhxExpansionPiece[]
}
export interface PhxExpansionOverview {
  supported: boolean
  version: string
  locale: string
  reason: string | null
  balance: number | null
  balanceMax: number
  stashRows: number | null
  stashMaxRows: number | null
  offers: PhxExpansionOffer[]
}
export interface PhxExpansionWrite {
  changed: boolean
  backupPath: string | null
}
export const phxExpansions = {
  load: (locale: string): Promise<PhxExpansionOverview> => invoke('expansions_load', { locale }),
  setBalance: (amount: number): Promise<PhxExpansionWrite> => invoke('expansions_set_balance', { amount }),
  setOwned: (offerId: string, own: boolean): Promise<PhxExpansionWrite> =>
    invoke('expansions_set_owned', { offerId, own }),
  setPieces: (offerId: string, ownedIds: string[]): Promise<PhxExpansionWrite> =>
    invoke('expansions_set_pieces', { offerId, ownedIds }),
  art: (key: string): Promise<string> => invoke('expansions_art', { key })
}

/** 档案转生：字段对应 src-tauri/src/archives.rs 的 serde camelCase 输出。 */
export interface PhxPrestigeClaim {
  stage: number
  id: string
  recordedAt: number | null
}
export interface PhxPrestigeLevels {
  regular: number | null
  pve: number | null
}
export interface PhxPrestigeOverview {
  supported: boolean
  version: string
  claims: PhxPrestigeClaim[]
  levels: PhxPrestigeLevels
  selectedMode: string | null
  unknownRecords: number
  /** 当前 PMC 存下的「档内转生等级」；不读服务器或战局里的临时画面。 */
  prestigeLevel: number | null
  /** SPT 5 服务器模板的有效档位上限；读不到为 null，不代表上限为 0。 */
  prestigeMax: number | null
  /** 旧版转生写坏、待修复的外观奖励解锁条数。 */
  legacyRewardEntries: number
}
export interface PhxPrestigeLevelSaved {
  level: number
  backupPath: string
  overview: PhxPrestigeOverview
}
export interface PhxPrestigeRunResult {
  level: number
  backupPath: string
  overview: PhxPrestigeOverview
  tarcoinGained: number
  skillPointsGained: number
  itemStacksGranted: number
  unlocksGranted: number
  dailyQuestsGranted: number
  achievementsGranted: number
}
export interface PhxPrestigeRepairResult {
  repaired: number
  backupPath: string | null
}
export const phxPrestige = {
  /** 读取当前存档的转生记录与 PMC 档内等级。 */
  load: (): Promise<PhxPrestigeOverview> => invoke('prestige_load'),
  /** 只改 PMC 档内等级；expectedLevel 是用户看到的已存值，落盘前会先备份并核对是否被别处改动。 */
  setLevel: (expectedLevel: number, targetLevel: number): Promise<PhxPrestigeLevelSaved> =>
    invoke('prestige_set_level', { expectedLevel, targetLevel }),
  /** 按 SPT 5 官方模板执行一次真实转生：备份、重建 PMC、转移技能、发奖并写回。 */
  execute: (expectedLevel: number, targetLevel: number): Promise<PhxPrestigeRunResult> =>
    invoke('prestige_execute', { expectedLevel, targetLevel }),
  /** 修复旧版写坏的奖励解锁类型；幂等，只修已知类别并先备份。 */
  repairRewards: (): Promise<PhxPrestigeRepairResult> => invoke('prestige_repair_rewards')
}

export interface PhxFleaOffer {
  id: string
  /** 本地数据库查不到展示名时为 null，界面显示未识别物品而不暴露内部键。 */
  name: string | null
  price: number | null
  quantity: number | null
}
export interface PhxFleaOverview {
  supported: boolean
  version: string
  rating: number | null
  isRatingGrowing: boolean | null
  sellSum: number | null
  notSellSum: number | null
  offers: PhxFleaOffer[]
}
export const phxFlea = {
  /** 只读当前存档的账本与在售报价，不修改报价、信誉或累计成交。 */
  load: (locale: string): Promise<PhxFleaOverview> => invoke('flea_load', { locale })
}

export interface PhxMapZone {
  id: string
  byProfile: boolean
  byServer: boolean
  open: boolean
  canUnlock: boolean
  /** `profile` 只影响当前存档；`server` 影响该服务器全部存档。 */
  scope: 'profile' | 'server'
  requiresRestart: boolean
}
export interface PhxMapRestorable {
  serverCount: number
  profileCount: number
  total: number
}
export interface PhxMapUnlockState {
  profileId: string
  profileName: string
  zones: PhxMapZone[]
  restorable: PhxMapRestorable
}
export interface PhxMapApplyOutcome {
  unlocked: number
  globalCount: number
  profileCount: number
  backupCount: number
}
export interface PhxMapRestoreOutcome {
  globalCount: number
  profileCount: number
}
export const phxMapUnlock = {
  /** 只读当前存档与服务器门禁，不上写；实际可解锁项由后端判定。 */
  load: (): Promise<PhxMapUnlockState> => invoke('map_unlock_load'),
  /** 写入前列出全部门禁变更并备份；任一冲突会拒绝整批。 */
  apply: (ids: string[]): Promise<PhxMapApplyOutcome> => invoke('map_unlock_apply', { ids }),
  /** 只撤销本工具留下的解锁记录，先备份当前文件。 */
  restore: (): Promise<PhxMapRestoreOutcome> => invoke('map_unlock_restore')
}
