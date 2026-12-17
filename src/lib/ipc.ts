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

// —— 原生 SPT 5.0 只读底座（0.5.0 第一段）：版本/布局联合识别，未适配的旧命令由 Rust 前置门阻断 ——
// 字段名逐个对照 src-tauri/src/native.rs 的 #[serde(rename_all = "camelCase")] 结构体。
export type PhxNativeMode = 'legacy' | 'read_only' | 'blocked' | 'empty'
export type PhxNativeAccess = 'legacy41' | 'spt5_read_only' | 'blocked' | 'none'
export type PhxNativeLayout = 'legacy_root' | 'native5_templates' | 'unknown'

export interface PhxNativeStatus {
  mode: PhxNativeMode
  access: PhxNativeAccess
  versionFamily: string | null
  layout: PhxNativeLayout
  reason: string
}

export interface PhxNativeDatabase {
  layout: string
  templateCount: number
  itemTemplates: number
  nodeTemplates: number
  otherTemplates: number
  language: string
  namedTemplates: number
}

/** 仓库直属物品的只读预览；不带实例 id，不是完整仓库写模型 */
export interface PhxNativeItemRow {
  templateId: string
  name: string
  count: number
}

export interface PhxNativeRole {
  key: string
  inventoryRecords: number
  uniqueIds: number
  topLevelItems: number
  stashDirectItems: number
  danglingParents: number
  missingTemplates: number
  quests: number
  questStatus: Record<string, number>
  hideoutAreas: number
  skillsCommon: number
  skillsMastering: number
  stashPreview: PhxNativeItemRow[]
}

export interface PhxNativeCapability {
  domain: string
  read: boolean
  write: boolean
  /** read_only（可只读预览）/ isolated_copy_verified（已在隔离副本走通目标游戏回环）/ pending_game_validation（隔离档写入链已验，待游戏复验）/ unadapted（未适配） */
  state: string
  note: string
}

export interface PhxNativeOverview {
  mode: string
  access: string
  versionFamily: string | null
  database: PhxNativeDatabase
  roles: PhxNativeRole[]
  capabilities: PhxNativeCapability[]
}

// —— 原生 SPT 5.0 写入第一项：只改既有医疗包的中资源数值（upd.MedKit.HpResource） ——
// 字段名逐个对照 src-tauri/src/native_write.rs 的 #[serde(rename_all = "camelCase")] 结构体。
export interface PhxNativeScalarCandidate {
  role: string
  itemId: string
  templateId: string
  itemName: string
  field: string
  value: number
  maxValue: number
}

export interface PhxNativeScalarInventory {
  profileSha256: string
  field: string
  candidates: PhxNativeScalarCandidate[]
  /** 后端按当前档、目标槽 journal 和备份实算；不是上次 apply 的本地缓存 */
  undoAvailable: boolean
}

export interface PhxNativeScalarPreview {
  role: string
  itemId: string
  templateId: string
  itemName: string
  field: string
  nativePath: string
  oldValue: number
  newValue: number
  maxValue: number
  beforeSha256: string
  afterSha256: string
  /** 当前数据库模板完整对象的域分离指纹；模板变化时旧预览不可执行 */
  templateFingerprint: string
  /** 绑定请求、前后哈希、模板及计数结果的计划摘要；应用时由 Rust 重算核对 */
  planDigest: string
}

export interface PhxNativeScalarApplyResult {
  preview: PhxNativeScalarPreview
  backupPath: string
}

export interface PhxNativeScalarUndoResult {
  role: string
  itemId: string
  field: string
  restoredValue: number
  profileSha256: string
}

export const phxNative = {
  /** 只做版本/布局识别；旧 4.1 才返回 legacy */
  status: (): Promise<PhxNativeStatus> => invoke('native_status'),
  /** 5.0 原生只读概览：只算不写，Rust 按真实路径重新判定访问级别 */
  overview: (id: string): Promise<PhxNativeOverview> => invoke('native_overview', { id }),
  /** 可改的既有医疗包条目；只返回带整数耐久字段的真实记录 */
  scalarList: (id: string): Promise<PhxNativeScalarInventory> => invoke('native_scalar_list', { id }),
  /** 只算新值、改动范围与前后校验码，不写盘 */
  scalarPreview: (id: string, role: string, itemId: string, newValue: number): Promise<PhxNativeScalarPreview> =>
    invoke('native_scalar_preview', { id, role, itemId, newValue }),
  /** 确认后调用；expectedBeforeSha256 不符时整次拒绝，不产生备份或写入 */
  scalarApply: (
    id: string,
    role: string,
    itemId: string,
    newValue: number,
    expectedBeforeSha256: string
  ): Promise<PhxNativeScalarApplyResult> =>
    invoke('native_scalar_apply', { id, role, itemId, newValue, expectedBeforeSha256 }),
  /** 用保留的迁移前备份整份换回并校验；目标有后续变化时拒绝覆盖 */
  scalarUndo: (id: string): Promise<PhxNativeScalarUndoResult> => invoke('native_scalar_undo', { id })
}

// —— 原生 SPT 5.0 物品写入：等占地普通物品换位（只换 location.x / location.y 四个整数） ——
// 字段名逐个对照 src-tauri/src/native_stash.rs 的 #[serde(rename_all = "camelCase")] 结构体。
export interface PhxNativeStashCandidate {
  role: string
  itemId: string
  templateId: string
  itemName: string
  width: number
  height: number
  x: number
  y: number
  stackCount: number
}

export interface PhxNativeStashInventory {
  profileSha256: string
  field: string
  rule: string
  candidates: PhxNativeStashCandidate[]
  /** 后端按目标专属撤回槽、当前档与备份实测；没有匹配撤回点时保持禁用。 */
  undoAvailable: boolean
}

export interface PhxNativeStashSwapPreview {
  role: string
  itemA: string
  itemB: string
  templateIdA: string
  templateIdB: string
  itemNameA: string
  itemNameB: string
  width: number
  height: number
  aFromX: number
  aFromY: number
  aToX: number
  aToY: number
  bFromX: number
  bFromY: number
  bToX: number
  bToY: number
  field: string
  beforeSha256: string
  afterSha256: string
}

export interface PhxNativeStashApplyResult {
  preview: PhxNativeStashSwapPreview
  backupPath: string
}

export interface PhxNativeStashUndoResult {
  role: string
  itemA: string
  itemB: string
  field: string
  restoredAX: number
  restoredAY: number
  restoredBX: number
  restoredBY: number
  profileSha256: string
}

export const phxNativeStash = {
  /** 列出仓库根下满足保守换位条件的普通物品；纯只读，不写盘 */
  list: (id: string): Promise<PhxNativeStashInventory> => invoke('native_stash_list', { id }),
  /** 只在内存中算两件等占地物品换位后的四个坐标与前后校验码 */
  preview: (id: string, role: string, itemA: string, itemB: string): Promise<PhxNativeStashSwapPreview> =>
    invoke('native_stash_preview', { id, role, itemA, itemB }),
  /** 确认后调用；expectedBeforeSha256 不符时整次拒绝，不备份、不写入 */
  apply: (
    id: string,
    role: string,
    itemA: string,
    itemB: string,
    expectedBeforeSha256: string
  ): Promise<PhxNativeStashApplyResult> =>
    invoke('native_stash_apply', { id, role, itemA, itemB, expectedBeforeSha256 }),
  /** 用本次换位前保留的备份整份换回并校验；目标有后续变化时拒绝覆盖 */
  undo: (id: string): Promise<PhxNativeStashUndoResult> => invoke('native_stash_undo', { id })
}

// —— 原生 SPT 5.0 物品写入：原地修改已有仓库堆叠的 StackObjectsCount（不拆叠、不合并） ——
// 字段名逐个对照 src-tauri/src/native_stack.rs 的 #[serde(rename_all = "camelCase")] 结构体。
export interface PhxNativeStackCandidate {
  role: string
  itemId: string
  templateId: string
  itemName: string
  count: number
  maxCount: number
}

export interface PhxNativeStackInventory {
  profileSha256: string
  field: string
  rule: string
  countCap: number
  candidates: PhxNativeStackCandidate[]
  /** 当前档案是否仍有匹配本模块 journal、写后哈希与备份的真实撤回点 */
  undoAvailable: boolean
}

export interface PhxNativeStackPreview {
  role: string
  itemId: string
  templateId: string
  itemName: string
  countBefore: number
  countAfter: number
  maxCount: number
  field: string
  beforeSha256: string
  afterSha256: string
}

export interface PhxNativeStackApplyResult {
  preview: PhxNativeStackPreview
  backupPath: string
}

export interface PhxNativeStackUndoResult {
  role: string
  itemId: string
  field: string
  restoredCount: number
  profileSha256: string
}

export const phxNativeStack = {
  /** 列出仓库根下已有合法叠数的受限普通堆叠；纯只读，不写盘 */
  list: (id: string): Promise<PhxNativeStackInventory> => invoke('native_stack_list', { id }),
  /** 只在内存中算改一个整数后的数量与前后校验码；不拆叠、不合并 */
  preview: (id: string, role: string, itemId: string, newCount: number): Promise<PhxNativeStackPreview> =>
    invoke('native_stack_preview', { id, role, itemId, newCount }),
  /** 确认后调用；expectedBeforeSha256 不符时整次拒绝，不备份、不写入 */
  apply: (
    id: string,
    role: string,
    itemId: string,
    newCount: number,
    expectedBeforeSha256: string
  ): Promise<PhxNativeStackApplyResult> =>
    invoke('native_stack_apply', { id, role, itemId, newCount, expectedBeforeSha256 }),
  /** 用本次修改前保留的备份整份换回并校验；目标有后续变化时拒绝覆盖 */
  undo: (id: string): Promise<PhxNativeStackUndoResult> => invoke('native_stack_undo', { id })
}

// —— SPT 5.0 同模板两叠溢出合并（实验；仅后端命令与类型，界面由后续批次接入） ——
// 字段名逐个对照 src-tauri/src/native_merge.rs 与 native_merge_cmd.rs 的 camelCase serde 输出。
// 只在两叠之和严格超过模板上限时成立：目标补满、来源保留正数，不新增 id、删除或拆叠。
export type MergeErrorDisposition = 'W0' | 'W1' | 'W2' | 'W3'

export interface MergeErrorContext {
  role?: string
  targetId?: string
  sourceId?: string
  field?: string
  expectedSha256?: string
  observedSha256?: string
}

/**
 * Rust `MergeError` 的 camelCase 线形；旧命令仍可能以 `native_merge:<code>` 字符串拒绝。
 * `code` 兼容裸内部码与 Rust 当前携带 `native_merge:` 前缀的写法；`message` 保留旧分类前缀。
 */
export interface MergeError {
  code: string
  disposition: MergeErrorDisposition
  stage: string
  operationId?: string
  /** 保留旧字符串码，旧分类器仍可提取同一个 code。 */
  message: string
  context?: MergeErrorContext
}

export type PhxNativeMergeError = MergeError

const MERGE_DISPOSITIONS: readonly MergeErrorDisposition[] = ['W0', 'W1', 'W2', 'W3']
// 仅限定稳定码的字符集，不把未来新增码当作畸形；处置级别以 disposition 为准。
const MERGE_ERROR_CODE = /^[A-Za-z0-9_]{1,128}$/
const MERGE_ERROR_PREFIX = 'native_merge:'
// 对齐 Rust `native_merge_txn::valid_operation_id`：ASCII 字母数字及 . _ -，1..128 字节。
const MERGE_OPERATION_ID = /^[A-Za-z0-9._-]{1,128}$/
const MERGE_CONTEXT_KEYS: readonly (keyof MergeErrorContext)[] = [
  'role', 'targetId', 'sourceId', 'field', 'expectedSha256', 'observedSha256'
]

export function isNativeMergeOperationId(value: unknown): value is string {
  return typeof value === 'string' && MERGE_OPERATION_ID.test(value)
}

export function newNativeMergeOperationId(): string {
  return globalThis.crypto.randomUUID()
}

/** 校验完整结构化错误；损坏、缺字段、码不一致或未知处置均返回 null。 */
export function parseMergeError(value: unknown): MergeError | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null
  const raw = value as Record<string, unknown>
  if (typeof raw.code !== 'string') return null
  const code = raw.code.startsWith(MERGE_ERROR_PREFIX)
    ? raw.code.slice(MERGE_ERROR_PREFIX.length)
    : raw.code
  if (!MERGE_ERROR_CODE.test(code)) return null
  if (typeof raw.disposition !== 'string'
    || !MERGE_DISPOSITIONS.includes(raw.disposition as MergeErrorDisposition)) return null
  if (typeof raw.stage !== 'string' || raw.stage.trim().length === 0) return null
  if (typeof raw.message !== 'string') return null
  const at = raw.message.lastIndexOf(MERGE_ERROR_PREFIX)
  if (at < 0) return null
  const legacyCode = raw.message.slice(at + MERGE_ERROR_PREFIX.length).match(/^[A-Za-z0-9_]+/)?.[0]
  if (legacyCode !== code) return null
  if (raw.operationId !== undefined && !isNativeMergeOperationId(raw.operationId)) return null
  let context: MergeErrorContext | undefined
  if (raw.context !== undefined) {
    if (typeof raw.context !== 'object' || raw.context === null || Array.isArray(raw.context)) return null
    const source = raw.context as Record<string, unknown>
    context = {}
    for (const key of MERGE_CONTEXT_KEYS) {
      const entry = source[key]
      if (entry !== undefined && typeof entry !== 'string') return null
      if (typeof entry === 'string') context[key] = entry
    }
  }
  return {
    code: raw.code,
    disposition: raw.disposition as MergeErrorDisposition,
    stage: raw.stage,
    message: raw.message,
    ...(raw.operationId === undefined ? {} : { operationId: raw.operationId as string }),
    ...(context === undefined ? {} : { context })
  }
}

export function isMergeError(value: unknown): value is MergeError {
  return parseMergeError(value) !== null
}

export interface PhxNativeMergeStatus {
  profileSha256: string
  field: string
  /** 当前档仍等于合并写后版本，且专属 journal 与备份均通过哈希核对时才为 true */
  undoAvailable: boolean
  /** 后端持久恢复判定；只有新的 status 权威字段能解除 gate。 */
  recoveryRequired: boolean
  recoveryReason: string | null
  applyBlocked: boolean
  undoBlocked: boolean
  pendingUndoOperationId: string | null
}

export interface PhxNativeMergePreview {
  role: string
  templateId: string
  /** 本次实际采用的堆叠模板上限与固定占地属性的 SHA-256；应用前用于拒绝对话期间换模板 */
  templateFingerprint: string
  /** 覆盖所预览完整计划的带域摘要；目标、来源、上限与计数任一变化都会失配 */
  planDigest: string
  itemName: string
  targetId: string
  sourceId: string
  field: string
  maxCount: number
  moved: number
  targetBefore: number
  targetAfter: number
  sourceBefore: number
  sourceAfter: number
  beforeSha256: string
  afterSha256: string
}

export interface PhxNativeMergeApplyResult {
  preview: PhxNativeMergePreview
  backupPath: string
  operationId: string
  /** A 已应用/幂等已应用，但审计补账尚未确认；不是回滚失败。 */
  auditPending: boolean
}

export interface PhxNativeMergeUndoResult {
  role: string
  targetId: string
  sourceId: string
  field: string
  restoredTargetCount: number
  restoredSourceCount: number
  profileSha256: string
  operationId: string
  applyOperationId: string
  alreadyUndone: boolean
  auditPending: boolean
}

export const phxNativeMerge = {
  /** 只读核对合并专属撤回点；不列出候选，候选由堆叠清单提供并须经预览逐对判定 */
  status: (id: string): Promise<PhxNativeMergeStatus> => invoke('native_merge_status', { id }),
  /** 只在内存中规划指定一对堆叠的溢出合并；不写盘、不建备份或撤回点 */
  preview: (
    id: string,
    role: string,
    targetId: string,
    sourceId: string
  ): Promise<PhxNativeMergePreview> =>
    invoke('native_merge_preview', { id, role, targetId, sourceId }),
  /**
   * 确认后调用；写前哈希、模板指纹或计划摘要不符时在备份前拒绝，不写入。
   * 可重试调用方必须传入并复用同一 operationId；省略时仅本次调用生成随机 UUID。
   */
  apply: (
    id: string,
    role: string,
    targetId: string,
    sourceId: string,
    expectedBeforeSha256: string,
    expectedTemplateFingerprint: string,
    expectedPlanDigest: string,
    operationId?: string
  ): Promise<PhxNativeMergeApplyResult> =>
    invoke('native_merge_apply', {
      id, role, targetId, sourceId, expectedBeforeSha256,
      expectedTemplateFingerprint, expectedPlanDigest,
      operationId: operationId ?? newNativeMergeOperationId()
    }),
  /**
   * 只恢复盘面仍等于本次合并写后版本且备份完整的原档；外部新保存后拒绝覆盖。
   * 可重试调用方必须传入并复用同一 operationId；省略时仅本次调用生成随机 UUID。
   */
  undo: (id: string, operationId?: string): Promise<PhxNativeMergeUndoResult> =>
    invoke('native_merge_undo', {
      id, operationId: operationId ?? newNativeMergeOperationId()
    })
}

// —— SPT 5.0 单来源拆分（实验） ——
// 字段名逐个对照 src-tauri/src/native_split.rs、native_split_cmd.rs 与 native_split_error.rs。
export type SplitErrorDisposition = 'W0' | 'W1' | 'W2' | 'W3'

export interface SplitErrorContext {
  role?: string
  sourceId?: string
  newId?: string
  field?: string
  expectedSha256?: string
  observedSha256?: string
  expectedTemplateFingerprint?: string
  expectedPlanDigest?: string
}

export interface SplitError {
  code: string
  disposition: SplitErrorDisposition
  stage: string
  operationId?: string
  message: string
  context?: SplitErrorContext
}

export interface PhxNativeSplitStatus {
  profileSha256: string
  field: string
  undoAvailable: boolean
  recoveryRequired: boolean
  recoveryReason: string | null
  applyBlocked: boolean
  undoBlocked: boolean
  pendingUndoOperationId: string | null
}

export interface PhxNativeSplitPlan {
  rule: string
  role: string
  templateId: string
  itemName: string
  sourceId: string
  newId: string
  field: string
  maxCount: number
  sourceBefore: number
  sourceAfter: number
  newCount: number
  sourceX: number
  sourceY: number
  destinationX: number
  destinationY: number
  destinationR: number
  beforeSha256: string
  templateFingerprint: string
  planDigest: string
}

export interface PhxNativeSplitApplyResult {
  alreadyApplied: boolean
  auditPending: boolean
  operationId: string
  backupPath: string
  beforeSha256: string
  afterSha256: string
  planDigest: string
  sourceBefore: number
  sourceAfter: number
  newCount: number
  newId: string
}

export interface PhxNativeSplitUndoResult {
  alreadyUndone: boolean
  auditPending: boolean
  operationId: string
  applyOperationId: string
  restoredSha256: string
}

const SPLIT_ERROR_DISPOSITIONS: readonly SplitErrorDisposition[] = ['W0', 'W1', 'W2', 'W3']
const SPLIT_ERROR_CODE = /^[A-Za-z0-9_]{1,128}$/
const SPLIT_ERROR_PREFIX = 'native_split:'
// Rust 的 message 可能保留底层 native_split_txn: 前缀；入口错误使用 native_split:。
const SPLIT_MESSAGE_PREFIX = /native_split(?:_txn)?:/
const SPLIT_CONTEXT_KEYS: readonly (keyof SplitErrorContext)[] = [
  'role', 'sourceId', 'newId', 'field', 'expectedSha256', 'observedSha256',
  'expectedTemplateFingerprint', 'expectedPlanDigest'
]

/** 拆叠事务沿用同一 ASCII 操作 ID 约束；与合并使用同一实现。 */
export const isNativeSplitOperationId = isNativeMergeOperationId
export const newNativeSplitOperationId = newNativeMergeOperationId

/**
 * 校验 Rust 结构化拆叠错误。与合并相同，code 兼容带/不带 native_split: 前缀；
 * message 允许 native_split: 或 native_split_txn:，但最后一个前缀后的内部码必须一致。
 */
export function parseSplitError(value: unknown): SplitError | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null
  const raw = value as Record<string, unknown>
  if (typeof raw.code !== 'string') return null
  const code = raw.code.startsWith(SPLIT_ERROR_PREFIX)
    ? raw.code.slice(SPLIT_ERROR_PREFIX.length)
    : raw.code
  if (!SPLIT_ERROR_CODE.test(code)) return null
  if (typeof raw.disposition !== 'string'
    || !SPLIT_ERROR_DISPOSITIONS.includes(raw.disposition as SplitErrorDisposition)) return null
  if (typeof raw.stage !== 'string' || raw.stage.trim().length === 0) return null
  if (typeof raw.message !== 'string') return null
  const prefix = [...raw.message.matchAll(new RegExp(SPLIT_MESSAGE_PREFIX, 'g'))].at(-1)
  if (!prefix || prefix.index === undefined) return null
  const legacyCode = raw.message.slice(prefix.index + prefix[0].length).match(/^[A-Za-z0-9_]+/)?.[0]
  if (legacyCode !== code) return null
  if (raw.operationId !== undefined && !isNativeSplitOperationId(raw.operationId)) return null
  let context: SplitErrorContext | undefined
  if (raw.context !== undefined) {
    if (typeof raw.context !== 'object' || raw.context === null || Array.isArray(raw.context)) return null
    const source = raw.context as Record<string, unknown>
    context = {}
    for (const key of SPLIT_CONTEXT_KEYS) {
      const entry = source[key]
      if (entry !== undefined && typeof entry !== 'string') return null
      if (typeof entry === 'string') context[key] = entry
    }
  }
  return {
    code: raw.code,
    disposition: raw.disposition as SplitErrorDisposition,
    stage: raw.stage,
    message: raw.message,
    ...(raw.operationId === undefined ? {} : { operationId: raw.operationId as string }),
    ...(context === undefined ? {} : { context })
  }
}

export const phxNativeSplit = {
  /** 只读核对拆叠专属事务门禁与撤回点；不产生备份或撤回点 */
  status: (id: string): Promise<PhxNativeSplitStatus> => invoke('native_split_status', { id }),
  /** 只在内存中规划拆叠；新叠 ID 由后端生成，返回完整绑定摘要 */
  preview: (
    id: string,
    role: string,
    sourceId: string,
    newCount: number
  ): Promise<PhxNativeSplitPlan> =>
    invoke('native_split_preview', { id, role, sourceId, newCount }),
  /**
   * 确认后调用；写前哈希、模板指纹或计划摘要过期时在备份前拒绝。
   * 可重试调用方必须复用同一 operationId；省略时仅本次调用生成随机 UUID。
   */
  apply: (
    id: string,
    role: string,
    sourceId: string,
    newId: string,
    newCount: number,
    expectedBeforeSha256: string,
    expectedTemplateFingerprint: string,
    expectedPlanDigest: string,
    operationId?: string
  ): Promise<PhxNativeSplitApplyResult> =>
    invoke('native_split_apply', {
      id, role, sourceId, newId, newCount, expectedBeforeSha256,
      expectedTemplateFingerprint, expectedPlanDigest,
      operationId: operationId ?? newNativeSplitOperationId()
    }),
  /**
   * 只恢复盘面仍等于本次拆分写后版本的原档；expectedAfterSha256 用于拒绝对更新保存覆盖。
   * 可重试调用方必须复用同一 operationId。
   */
  undo: (
    id: string,
    operationId?: string,
    expectedAfterSha256?: string
  ): Promise<PhxNativeSplitUndoResult> =>
    invoke('native_split_undo', {
      id, operationId: operationId ?? newNativeSplitOperationId(),
      ...(expectedAfterSha256 === undefined ? {} : { expectedAfterSha256 })
    })
}

// —— 原生 SPT 5.0 整叠固定占地迁移：只改已证固定占地的普通整叠或叠内单件的 location.x/y ——
// 字段名逐个对照 src-tauri/src/native_move.rs 的 #[serde(rename_all = "camelCase")] 输出。
export interface PhxNativeMoveCandidate {
  role: string
  itemId: string
  templateId: string
  itemName: string
  width: number
  height: number
  x: number
  y: number
  /** 整叠原样迁移的件数；只读展示，不是可编辑的新数量 */
  stackCount: number
}

export interface PhxNativeMoveInventory {
  profileSha256: string
  field: string
  rule: string
  candidates: PhxNativeMoveCandidate[]
  /** 后端按目标专属撤回槽、当前档与备份实测；没有匹配撤回点时保持禁用。 */
  undoAvailable: boolean
}

export interface PhxNativeMovePreview {
  role: string
  itemId: string
  templateId: string
  itemName: string
  width: number
  height: number
  fromX: number
  fromY: number
  toX: number
  toY: number
  stackCount: number
  field: string
  beforeSha256: string
  afterSha256: string
}

export interface PhxNativeMoveApplyResult {
  preview: PhxNativeMovePreview
  backupPath: string
}

export interface PhxNativeMoveUndoResult {
  role: string
  itemId: string
  field: string
  restoredX: number
  restoredY: number
  profileSha256: string
}

export const phxNativeMove = {
  /** 列出仓库根下可证明固定占地的普通整叠（含叠内单件）；纯只读，不写盘 */
  list: (id: string): Promise<PhxNativeMoveInventory> => invoke('native_move_list', { id }),
  /** 只在内存中校验目标位置并返回前后校验码；不写盘 */
  preview: (id: string, role: string, itemId: string, toX: number, toY: number): Promise<PhxNativeMovePreview> =>
    invoke('native_move_preview', { id, role, itemId, toX, toY }),
  /** 确认后调用；expectedBeforeSha256 不符时拒绝，不备份、不写入 */
  apply: (
    id: string,
    role: string,
    itemId: string,
    toX: number,
    toY: number,
    expectedBeforeSha256: string
  ): Promise<PhxNativeMoveApplyResult> =>
    invoke('native_move_apply', { id, role, itemId, toX, toY, expectedBeforeSha256 }),
  /** 用本次移动前保留的备份整份换回并核对；目标有后续变化时拒绝覆盖 */
  undo: (id: string): Promise<PhxNativeMoveUndoResult> => invoke('native_move_undo', { id })
}

export interface PhxNativeWarehouseIssue {
  code: string
  itemId: string | null
}

export interface PhxNativeWarehouseItem {
  itemId: string
  templateId: string
  name: string
  nameResolved: boolean
  slotId: string
  x: number | null
  y: number | null
  rotation: number | null
  templateWidth: number | null
  templateHeight: number | null
  stackCount: number | null
  maxCount: number | null
  countMissing: boolean
  renderable: boolean
  issueCodes: string[]
}

export interface PhxNativeWarehouseRole {
  role: 'pmc' | 'scav' | string
  state: 'ready' | 'no_stash' | 'malformed' | string
  containerId: string | null
  containerTemplateId: string | null
  containerName: string | null
  cols: number | null
  rows: number | null
  items: PhxNativeWarehouseItem[]
  issues: PhxNativeWarehouseIssue[]
}

export interface PhxNativeWarehouseView {
  schemaVersion: number
  profileSha256: string
  roles: PhxNativeWarehouseRole[]
}

export const phxNativeWarehouse = {
  /** 纯只读投影：只返回仓库根模板网格与直属物品，不授予写权限 */
  view: (id: string): Promise<PhxNativeWarehouseView> => invoke('native_warehouse_view', { id })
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
  /** 商人原名（base.json），缺失为空串 */
  nickname: string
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
}

export interface PhxQuestsData {
  rows: PhxQuestRow[]
  missing: PhxQuestRow[] // templates − 档案 − 事件任务，带判型与名字，供补齐缺失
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
}

export interface PhxStashData {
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
  categories: PhxAddCategoryRow[]
  addable: PhxAddItemRow[]
}

export type PhxStashOp =
  | { op: 'addMoney'; tpl: string; amount: number }
  | { op: 'setBonusRows'; count: number }
  | { op: 'removeItems'; ids: string[] }
  | { op: 'addItem'; tpl: string; count?: number; fillAmmo?: boolean }
  | { op: 'addBuild'; presetId: string }
  /** 仓库顶层物品拖动摆放：只改存档里的 location.x / y / r */
  | { op: 'moveItem'; id: string; x: number; y: number; rot: boolean }
  /** 口袋（四个 1×1 格）：放一件物品 / 换格 / 取出到仓库 */
  | { op: 'addToPocket'; tpl: string }
  | { op: 'moveInPocket'; id: string; slot: string }
  | { op: 'pocketTakeOut'; id: string }

export interface PhxStashSaveData {
  ops: PhxStashOp[]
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
  pocketsName: string
}

/** Scav 写回只支持删除（行内删除与清空装备共用） */
export type PhxScavOp = { op: 'removeItems'; ids: string[] }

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
  load: (): Promise<PhxClothingData> => invoke('clothing_load'),
  save: (ownedSuiteIds: string[], head: string, voice: string): Promise<string | null> =>
    invoke('clothing_save', { ownedSuiteIds, head, voice })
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
  apply: (sourceId: string): Promise<PhxSyncPreview> => invoke('sync_apply', { sourceId }),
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
  apply: (fromDb: string, toDb: string): Promise<PhxMigratePlan> => invoke('migrate_apply', { fromDb, toDb }),
  /** 撤回上一次迁移（按备份字节恢复并核对 sha256） */
  undo: (): Promise<PhxMigrateUndo> => invoke('migrate_undo'),
  /** 把报告导出成 JSON 到数据目录 migrate-reports/，供用户反馈 */
  exportReport: (kind: string, report: unknown): Promise<PhxMigrateExport> =>
    invoke('migrate_export_report', { kind, report })
}
