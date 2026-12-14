# 0.4.x 迁移器 MVP（物品域 + 插板 + R1/R2）

> 2026-12-14 落地，核心随提交 `9f5559a` 入库；同日界面批（`/migrate` 页 + 报告导出）随后补上。范围是「一条能跑通、能回滚、说真话的链」，不是全量迁移器。

## 一、范围与命令

- 代码：`src-tauri/src/migrate.rs`（预览/应用/撤回/全链四个命令：`migrate_preview`、`migrate_apply`、`migrate_undo`、`migrate_chain`；界面批另加 `migrate_env`、`migrate_export_report`），事实来自 `src-tauri/src/db.rs` 的 `Database`（不另开读库口）。
- 界面：`src/routes/migrate/+page.svelte`（设置页「维护」区有入口），只对**当前档案**操作：旧/新库目录（手填或系统文件夹选择器）、三条策略说明、预览、确认后应用、确认后撤回、导出报告；下面列摘要八项、结构复验（I1/I2/I3/I5/I6/I7）、补板表与失败/提醒清单。改动任一目录会立刻作废旧预览；有错误项或复验不过时应用按钮置灰；撤回只认最近一次迁移。
- 报告导出：`migrate_export_report(kind, report)` 只写应用自己的数据目录 `migrate-reports/migrate-{kind}-{时间}.json`，不碰档案；外层 `{ schema: 1, kind, appVersion, generatedAtMs, report }`，`kind` 仅保留 ASCII 字母数字与 `_`/`-` 并截到 24 位，空报告与超 8 MB 的报告拒绝写出。
- 只动 `characters.pmc.Inventory.items`。任务、技能、藏身处进度不在这一版。
- 物品域三件事：
  1. **R1 原号保留**：新库认识 `_tpl` 就一字不改，计入 `exact`。
  2. **R2 同名同占地换号**：新库不认识时，按「英文真名 + `Width×Height`」去新库找候选；**唯一命中**才改 `_tpl`，否则原样保留、写 `tpl_missing` 并把候选列进失败清单。
  3. **堆叠夹取**：`StackObjectsCount` 超过新库上限就夹到上限，写 `stack_clamped`，不静默。
- 插板：目标库里声明了插板槽的可穿戴件才处理；已有子件的槽不覆盖；新补的板 `_id = sha256(护甲 id + 槽名 + 板 tpl)` 前 24 位，幂等。

## 二、三条策略在代码里的样子

| 策略 | 条件 | 代码行为 |
| --- | --- | --- |
| A 全补 | 目标库有插板槽且该槽为空 | 空槽逐个补板；板等级 ≤ 旧件在**旧库**的 `armorClass`，耐久按旧件 `Durability/MaxDurability` 比例折算、至少 1 |
| B 本体清零 | 总是（默认开启） | 护甲本体 `upd` 里的 `Durability / MaxDurability / armorClass` **移除**（不是写 0），计入 `armor_zeroed` |
| C 不补记清单 | `Durability=0 && MaxDurability>0` 且不要求补齐 | 不补，逐槽写 `dismantled_by_player` |

- 偏差（照实记）：策略原话是「B 清零」，实现是移除这三个字段。理由：4.x 本体模板 `armorClass` 已是 0，旧字段在 4.x 没有消费者，留着只会被误读成有效数据；如果后续要用「写 0」，改 `migrate_profile` 里清理那一段即可。
- 板的等级基准取**旧库**：4.x 本体模板 `armorClass` 是 0，拿新库当基准一块也补不出。
- 补不出时失败清单给三条细分码：`no_old_class`（旧件等级 ≤0）/ `slot_filter_class_blocked`（槽过滤器卡住）/ `no_candidate`（目录里没有合格板）。

## 三、护栏

- **写盘前自动备份**（`backup_before_write`）→ `write_atomic` 原子写 → **从磁盘重新读回来复验**，不信内存里的那份。
- 复验不过或清单里有 `error`：一个字节都不写，追加 `not_written` 交回失败清单。
- 不变量：I1 物品 id 唯一、I2 父链完整、I3 插板落在声明槽位且归属对、I5 堆叠不超上限、I6 枪不进容器、I7 条目数对得上。
- I6 的口径：**迁移前就存在的** I6 违规不算这次迁移的账（按条目 id 对账豁免）；迁移动作新造出来的照旧拦写盘。
- 全链：每跳一个版本，失败即停；写过盘就回滚（撤回用备份整份换回），回滚后校验备份 sha；回滚后仍复验结构。失败清单是整条链合并的，带版本号与级别。

## 四、已验证的事实（2026-12-14，离线自检壳 + 真 cargo + 真窗口）

- 单测 9 条全过（含 `full_plate_and_rename`、`dismantled_armor_gets_no_plate`、`stack_clamped_not_silent`、`audit_catches_bad_plate_slot`、`audit_catches_orphan_parent`、`export_report_writes_versioned_bundle`）。
- 真 `cargo check`（本机网络恢复后依赖可下载）：`Finished dev profile`，0 error；余两处 `db.rs` 的 dead_code 警告（`SlotFact.required`、`Database.node_count`）。
- 真 `cargo test --lib migrate`：6 条全过（`migrate_env`/`migrate_export_report` 依赖 Tauri 运行时，不在单测里；导出核心 `export_report_to` 有单测覆盖）。本机注意：系统 Temp 目录在沙箱里拒绝建目录，跑 Rust 单测要先把 `TEMP`/`TMP` 指到工作区内可写目录（`tools/rustcheck/tmp`）。
- `npm run gate` 全绿：svelte-check 0 错 0 警、eslint 0、vitest 7 文件 95 用例（i18n 九语键集合/顺序/占位符一致，九语各新增 68 个 `migrate.*` 键）。
- 真语料全链 `3.5.1 合成档 → 4.1.6`：389 件物品，R1 386 / R2 0 / `tpl_missing` 3；补板 12 块；清零 5 件（含被拆件）；`error` 0 / `warn` 31；五段 step 全 `ok`；回滚后与迁移前逐字节一致。
- 样本：合成档里护甲的 id 必须在两版都存活（3.5.1 的 240 件护甲里只有 93 件在 4.1.6 仍有插板槽），否则插板这条路整条跑不到。`tools/corpus/refit_armor.py` 把样本护甲挪到这些幸存 id 上并保留原始样本 `.orig.json`；这是夹具修补，不是对真档的结论。
- 半路抓到并修掉的两个真问题：`db.rs` 旧库数值是字符串（`"armorClass": "6"`）导致等级读成 0；真库槽名挂在 `Slots[]._name` 而不是 `_props._name`。

## 五、硬缺口与没做的事

- **没有 4.0.x 真档**：本次是跨版本直跳 3.5.1 → 4.1.6，`4.0.x → 4.1.x` 这一跳**未经真档验证**；全链只验证了「当前库 → 4.1.6」一跳。拿到 4.0.x 真档后要重跑单跳再定稿。
- **真窗口验收已完成（2026-12-14）**：在可见的 Tauri 真窗口里，由人从启动页 → 服务器选择 → 设置 →「跨版本迁移」实际点完预览 → 导出 → 确认应用 → 复验 → 导出 → 确认撤回，操作对象只是工作区合成夹具。合成 `3.5.1 → 4.1.6`：预览后档案哈希仍是 `d35487b34733a94bebad5c8c8dfb885a3bcedb29f0e5a7790bd0c561ba0abcec`、没有写备份或撤回记录；确认应用后显示「已写入 · 复验通过」，盘上 937325 → 565272 字节、SHA-256 → `20e90674dc125cded98cf51263b3b324f39f60192cc8c62ce8a3b76f977ad774`，自动备份先落盘且哈希等于迁移前；31 条清单全是提醒（`tpl_missing` 3 + `dismantled_by_player` 28），0 错误；预览与应用各导出一份报告；确认撤回后显示「已撤回，当前 sha256：d35487b34733a94b…」，盘上回到原件哈希，`migrate-last.json` 移除、迁移前备份仍在。截图、两份报告、备份、盘上独立对照与盘上哈希见 `tools/accept/evidence/20261214-migrate-real-window/README.md`。验收用的是版本号 bump 前的 debug 可执行文件（界面与报告 `appVersion` 为 `0.3.5`）；最终 `0.4.0` 打包产物由 CI 构建并随 `v0.4.0` 发布；人工点击验收不等同于最终安装包实装验收。
- **验收小瑕疵（不影响数据）**：撤回成功后「撤回上次迁移」按钮仍可点，确认后会显示带双引号的 `"没有可撤回的迁移记录"`；再次核对档案与备份未变。留待 0.4.x 维护批收口。
- 没有做任务/技能/藏身处迁移；没有做批量多档案；没有做迁移历史列表（撤回只认最近一次）；`migrate_chain` 只有命令与单测，界面未暴露（界面面向玩家单次迁移）。
