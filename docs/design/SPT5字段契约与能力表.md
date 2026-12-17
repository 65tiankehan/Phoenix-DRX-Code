# SPT 5.0.0BE S1 字段契约与能力表

> **已封存｜2026-12-18｜只读证据，不是现行架构或进度。** 字段取样与当时能力判断保留供查证；文中“上位文件”、阶段、候选、不开放写及后续更新口径均不再执行，尤其不能以本表宣布原版页面已完成或未完成。当前唯一口径：[交接-新对话必读](../guides/交接-新对话必读.md)、[重建设计：4.1.6 原版整页与 SPT 5 适配](../plans/重建-原版整页适配方案.md)。

> **状态**：S1 调研的机器可复算底稿（2026-12-16，只读）；**不是适配器说明，也不是写入白名单**。
> **样本**：本机 SPT 5.0.0BE 的目标库与两份真实档，只读；文档中的 `profile-1` 是较小的 A 档，`profile-2` 是较大的 B 档。调用方、昵称、账号值、完整物品标识与任何令牌均不入表。
> **上位文件**：[0.5.0 独立计划书](../plans/0.5.0-5.0.0BE原生适配.md)（阶段硬出口与唯一进展总账）。本表把“看到了什么”与“允许做什么”分开：以下所有域的生产能力仍是 **未适配**。

## 一、证据与复算

| 项 | 结果 |
| --- | --- |
| 机器取数工具 | `tools/spt5_survey.py`，Python 标准库，只读输入，不引用业务代码 |
| 脱敏自检夹具 | `tests/fixtures/spt5/minimal-db/templates/items.json`、`tests/fixtures/spt5/minimal-profile.json` |
| 自检 | `python tools/spt5_survey.py --selftest` → `{"checks":16,"ok":true}` |
| 本机完整脱敏报告 | `tools/accept/s1-ilspy/survey.json`，348,617 B，SHA-256 `d0e66a83bdc76c18d09c50aee11ccf27a8710352274b506e849c4ae7f786d931`；仅本机证据，不入库 |
| 真实库指纹 | `templates/items.json` SHA-256 `8b9f17f621f6e7152a46f3d7c57b710b973e5da5eca00c384ed49394dcd0624a`；6,060 条模板 |
| 档案指纹 | A：`d02221885b9e820c2f0a50a51789bfcdc4042ff5b304f7e5e0c8a42a0812cb73`；B：`06bc1aec334ce8a2e28b0c111d4d793a92a552c08b716a5b85f2a5589a548976` |
| 复算命令 | `python tools/spt5_survey.py --database <库根> --profiles-dir <档根> --models <模型导出.json> --out <本机报告.json>`；`--models` 需要先由已安装服务端程序集导出类型声明。 |

报告记录的是字段路径、JSON 类型、出现次数、长度/范围和文件指纹。`spt.version` 原文可能夹带昵称与账号，工具只写匹配出的 `versionFamily`；对象映射中的 24 位标识键折叠为 `<id>`。自检夹具用带“不可入报告”哨兵昵称的合成版本串验证了这一脱敏行为。

## 二、版本识别规则（给 S2 的契约，尚未写成生产逻辑）

1. **库侧正向证据**：目录是 `SPT_Data\database` 形状，`templates\items.json` 是最外层对象字典，记录含 `_id/_name/_parent/_type/_props`（部分带 `_proto`），而非 4.1 的旧根表布局。该文件指纹只固定“这一次样本”，不能写成唯一放行条件。
2. **档侧正向证据**：最外层含 `characters` 对象，其中 `pmc/scav` 为对象且各自 `Inventory.items` 是数组；`info`、`spt` 为对象。本批两份真实档共有 11 个顶层键（见 §四），但**只凭顶层键齐不齐不能证明可写**。
3. **版本族只作证据之一**：`spt.version` 的版本族匹配为 `5.0.0`；它可能含可变文案，不能当唯一开关或写进日志原文。服务端文件版本、产品构建、兼容客户端版本仍分开登记，不能写成“服务端=客户端=5.0.0”。
4. **失败关闭**：库布局/档骨架缺失、半套 `templates`、版本族与布局不一致、JSON 不完整或出现未登记的结构变体 → 结果是未知/混合，不路由到 4.1 修改器，也不打开 5.0 写入口。两份样本不足以枚举所有合法变体，S2 必须先做拒写单测。

## 三、服务端模型声明 vs 两份真实档/库

对照对象是安装的 `SPTarkov.Server.Core.dll` 与 XML 文档导出的模型声明；`[JsonIgnore]` 字段不计作“应出现字段”，但单独记录它是否实际存在。实际类型只按 JSON 词法分类，不按 C# 可空标注推断值一定非空。

| 模型类 | 结果 | 契约结论 |
| --- | --- | --- |
| `TemplateItem` | 有效声明 6，实际全中 | 记录键稳定；不能假设 `_proto` 每条都有（实际 5,511/6,060） |
| `TemplateItemProperties` | 声明 511，真实样本见 493 | 20 个声明字段在本样本未出现；都是未观察，不是可丢字段清单 |
| `TemplateItemProperties.armorClass` | C# `Int32?`；实际 108 个 int、**903 个 str** | **类型冲突**；读取需兼容两种 JSON 形态，写入保持原类型，不能统一转成整数 |
| `TemplateItemProperties` 被忽略字段 | `effects_damage`、`effects_health` 实际存在而模型标忽略 | “模型忽略”不等于真实库没有；新适配器不可照抄旧忽略表 |
| `Item`（物品实例） | 有效声明 7；实际键 `_id,_tpl,parentId,slotId,location,upd`；`desc` 未出现 | 实例是稀疏对象：可缺 `parentId/slotId/location/upd`，不要用强类型重建整棵树 |
| `Characters` / `Info` | 声明字段均有实际对应 | 名字与基础分类可契约化；`Info` 值仍属玩家敏感数据，不写日志原文 |
| `Spt` | 10 个声明字段中 9 个实际出现；`pendingPrestige` 未出现 | `mods` 等可为空集合；不能把未出现字段强制补齐 |
| `SptProfile` | 15 个声明字段中 11 个实际出现 | `dialogueProgress,disabledModdedContent,purchasedShopOffers,purchasedShopStashRows` 未出现，保持可选 |
| `PmcData` | 有效声明 45，实际 PMC 角色见 42/43 键；无 dataOnly | 6 个声明字段本样本未出现：`CheckedChambers,CheckedMagazines,SurvivorClass,leagueMaxRank,leagueRank,sptIsPmc`；保守保留，不当必填 |
| `PmcData` 被忽略字段 | `Encyclopedia,Hideout,WishList,savage` 实际存在而模型标忽略 | 再次证明写回不能按模型忽略表删字段；四者均出现在两份 PMC 对象 |
| `Upd` | 有效声明 28，实际样本只出现 9 种 | 其余 18 种是可选/未观察：`Buff,BuyRestrictionCurrent,BuyRestrictionMax,CultistAmulet,FaceShield,Key,Light,Lockable,Map,OriginalStackObjectsCount,PinLockState,RecodableComponent,RepairKit,SideEffect,Tag,Togglable,UnlimitedCount,sptPresetId`；不能整组重建或按声明值填默认 |

未被模型覆盖的新增实际字段（如 PMC 的 `MetaCustomization` 只在 B 出现、`TaskConditionCounters` 等）应进入“未知但保留”集合；S1 的模型核对不是把实际档裁成模型形状的许可。

## 四、档案骨架与只读盘点

两份顶层键相同且按字典序为：`btrDelivery,characters,customisationUnlocks,dialogues,friends,info,inraid,insurance,spt,traderPurchases,userbuilds`。两份 `info` 均为对象、`spt.mods` 均为空数组。顶层缺省不等于可随意新增，写入必须保留全部未涉及字段的原值和原类型。

| 只读核对项 | 样本 A（`profile-1`） | 样本 B（`profile-2`） |
| --- | --- | --- |
| 文件大小 | 66,087 B | 150,323 B |
| `versionFamily` | `5.0.0` | `5.0.0` |
| PMC 对象键数 | 42 | 43（多 `MetaCustomization`） |
| Scav 对象键数 | 23 | 23 |
| PMC `Inventory.items` | 208 条 | 473 条 |
| Scav `Inventory.items` | 25 条 | 28 条 |
| 重复 `_id` / 模板找不到 / 非字符串或缺失 `_id` | 四角色均 0 | 四角色均 0 |
| 根条目 / 父子边有效 / 孤立或断链 / 自指 | A PMC `7 / 201 / 0 / 0`；Scav `3 / 22 / 0 / 0` | B PMC `7 / 466 / 0 / 0`；Scav `3 / 25 / 0 / 0` |
| 从根沿 `parentId` 可达 | A PMC `208/208`；Scav `25/25` | B PMC `473/473`；Scav `28/28` |

PMC 角色键（A 的 42 个是 B 去掉 `MetaCustomization`）：`Achievements,BattlePassProgress,BattlePassUniversalDocumentBalance,Bonuses,CarExtractCounts,CompletableItems,CoopExtractCounts,Customization,Encyclopedia,Ending,Health,Hideout,Info,InsuredItems,Inventory,Notes,PDT,Prestige,QuestNotes,Quests,RagfairInfo,ReadQuestData,RepeatableQuests,SeasonalPerkEffectParameters,SeasonalPerks,SeasonalRewards,Skills,Stats,TarCoinBalance,TaskConditionCounters,TradersInfo,UnlockedInfo,UnlockedLocations,Variables,WishList,_id,aid,battlePassDocumentLimitData,karmaValue,moneyTransferLimitData,savage,sessionId`（B 另加 `MetaCustomization`）。Scav 的 23 键：`Bonuses,Customization,Encyclopedia,Health,Hideout,Info,InsuredItems,Inventory,Notes,Prestige,Quests,RagfairInfo,Skills,Stats,TaskConditionCounters,TradersInfo,UnlockedInfo,Variables,WishList,_id,aid,savage,sessionId`。这些是观察到的键集合；不同类型/可选性以模型对照为线索，不能据一次样本把角色差异说成错误。

其他域只取了结构计数/键名：A/B 的 PMC `Quests` 分别 17/23 个对象元素，B 元素多 `completedConditions`；A/B 的 Scav `Quests` 为空。A PMC `Hideout.Areas` 28 项，Scav `Hideout.Areas` 为空。B PMC `Achievements` 非空。两份均有 `Skills/Skills.Common` 列表（A PMC 37 项），B PMC 另有非空 `Mastering`。这些只能支持“元素形状线索”，尚不足以生成任务/技能/藏身处写契约。

## 五、物品树契约（重点）

### 5.1 `Inventory` 锚点与条目

四个角色的 `Inventory` 均见 10 键：`equipment,fastPanel,favoriteItems,hideoutAreaStashes,hideoutCustomizationStashId,items,questRaidItems,questStashItems,sortingTable,stash`。

- PMC：`equipment,stash,sortingTable,questRaidItems,questStashItems,hideoutCustomizationStashId` 为存在的字符串条目 id；`fastPanel` 空对象、`favoriteItems` 空数组、`hideoutAreaStashes` 为对象（A 空、B 非空）。
- Scav：`stash,questStashItems,hideoutCustomizationStashId` 为 `null`；`equipment,questRaidItems,sortingTable` 为存在的字符串 id；其余容器为空对象/空数组。不能把 Scav 的 `null` 锚点当损坏并补造。
- `items` 的每条是物品实例，`_tpl` 指向 `items.json` 的模板 id。本样本没有模板缺失或重复 id；这并非通用保证，读侧仍须按 id 去重（项目既有事故纪律）。

### 5.2 实例字段类型与稀疏规则

`_id/_tpl/parentId/slotId` 是字符串；`parentId/slotId/location/upd` 可缺省或为 `null`。`location` 在这四个角色中只见 `null` 或对象，对象字段为整数 `x,y,r`，少数带布尔 `isSearched`；没有字符串坐标或数字数组坐标。`upd` 是对象，其内字段类型并不统一：`SpawnedInSession/Folded` 布尔，`StackObjectsCount/HpResource/HpPercent/Value/FireMode` 为标量/字符串，`Sight` 含数组成员，`Dogtag` 为对象（含账号/身份类字段，禁止写入报告/日志）。

`slotId` 是父容器的上下文名称，不是全局枚举：装备根用 `ArmorVest/Headwear/TacticalVest/FirstPrimaryWeapon/...`；护甲/头盔子件用模板内的槽名；弹匣内子弹为 `cartridges`；容器网格里的物品可以是数字字符串（实际见 PMC/Scav 弹挂内弹匣和医疗品，父模板 `Grids[]._name` 为数字字符串），且带 `{x,y,r}`；仓库子树使用 `hideout`。容器网格内条目用父 id + 数值字符串槽名 + `location` 描述，不能把它们误判成父物品的装备配件。

### 5.3 `upd` 运行期数值（保守读取，不开放写）

- `StackObjectsCount`：四角色出现 47 / 13 / 89 / 11 次（A PMC/Scav、B PMC/Scav，下同），都是正整数且不超过模板 `StackMaxSize`；`nonPositive=0, overTemplateMax=0`。只能说明样本未越界，不能代替运行时堆叠上限规则。
- `Repairable.{Durability,MaxDurability}` 出现 14 / 2 / 2 / 5 次，全为 int，`Durability≤MaxDurability` 且未见 0 或负值。**耐久可挂在护甲本体，也可挂在独立子件**：A PMC 3 个 PACA 系护甲本体各有 `Repairable`；B Scav 的头盔本体没有，而三个软内衬子件各有 `Repairable`；B PMC 的装甲本体/子件没有，只有两件别的物品带 `Repairable`。因此“护甲耐久只存本体”或“只存子件”都不成立。
- 其它实际见到的 `upd`：`MedKit.HpResource`、`FoodDrink.HpPercent`、`Resource.Value`、`FireMode.FireMode`、`Foldable.Folded`、`Sight.ScopesCurrentCalibPointIndexes/ScopesSelectedModes/SelectedScope`、`Dogtag.*`、`SpawnedInSession`。每份样本的域、形状与次数见报告；未观察到的 18 种不得臆造。
- 模型里声明为浮点的数值在真实 JSON 可能写成 int；解析要宽化数值，保存未改字段要保持原 lexical/number 类型（不能因反序列化把 `60` 写成 `60.0`）。

### 5.4 护甲、插板与子件

数据库有 199 个模板含 `_isPlateSlot: true` 的槽（`Slots`）；`_required` 才是必补条件，不能把可选空槽当缺板。两份真实角色档案的只读汇总：

| 角色 | 护甲容器 | 直接子件 | 模板声明板槽 | 必填板槽 | 已填板槽/必填 | 本体带 `Repairable` | 子件带 `Repairable` | 缺必填 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| A PMC | 3 | 12 | 12 | 12 | 12 / 12 | 3 | 0 | 0 |
| A Scav | 0 | 0 | 0 | 0 | 0 / 0 | 0 | 0 | 0 |
| B PMC | 11 | 44 | 46 | 34 | 44 / 34 | 0 | 0 | 0 |
| B Scav | 1 | 3 | 3 | 3 | 3 / 3 | 0 | 3 | 0 |

B PMC 的 46 个声明板槽中 44 个已填、2 个空槽均非必填（`missingRequiredSlots=0`）。这是合法原生状态，不是缺板故障。子件是独立 `items` 记录，`parentId` 指向承载物 id，`slotId` 精确匹配模板槽名；实际大小写并不统一（如 `Front_plate` 与 `front_plate`、`Soft_armor_front` 与 `soft_armor_front`、`Helmet_top` 与 `helmet_top`），不能做大小写无关匹配或统一改写。部分子件无 `upd`，部分有 `SpawnedInSession` 或 `Repairable`。5.0 的写规则必须重新设计，不能直接搬 0.4 的补板策略。

## 六、模板结构要点（禁止把 Dict/List 写反）

`items.json` 是 id→记录的对象字典，6,060 条：`Item` 5,902、`Node` 158；`_id,_name,_parent,_type,_props` 每条都有，`_proto` 5,511 条。`_props` 实际字段 493 种；其中 `armorClass` 双类型见 §三，`StackMaxSize` 等用数值。六个物品子结构均为**数组**，字段在模板出现不代表非空（例如 `Grids` 字段可在 4,308 个模板上看到，但非空元素合计只有 1,604 个）：

| 字段 | 库内出现该数组的模板数 | 元素内已核实的形态 |
| --- | ---: | --- |
| `Grids` | 4,308 个模板含字段；1,604 个元素 | 元素 `_id,_name,_parent,_proto` 字符串、`_props` 对象；`_props.cellsH/cellsV/minCount/maxCount/maxWeight` int、`isSortingTable` bool、`filters[]` 下 `Filter[]`/`ExcludedFilter[]` 为字符串数组 |
| `Slots` | 4,308 个模板含字段；4,881 个元素 | `_isPatronSlot,_isPlateSlot,_mergeSlotWithChildren,_required` bool；`_props.filters[]` 直接有 `Filter[]`、`Shift:int`、`locked:bool`、`Plate:str`、`armorColliders[]/armorPlateColliders[]:str[]`、`bluntDamageReduceFromSoftArmor:bool` 等；不是把 filters 当字典 |
| `Chambers` | 200 个模板含字段；162 个元素 | 类似槽位；`_props.filters[].Filter[]:str[]`，另见 `MaxStackCount:int` |
| `StackSlots` | 230 个模板含字段；229 个元素 | `_max_count:int`；`_props.filters[].Filter[]:str[]` |
| `Cartridges` | 238 个模板含字段；235 个元素 | `_max_count:int`；`_props.filters[].Filter[]:str[]` |
| `ConflictingItems` | 6,059 个模板含字段；元素总数未统计 | 元素是纯字符串 id，不是对象；空数组/缺省视模板而定 |

模型枚举名不能直接当 JSON 数字枚举使用；真实档/库中实际是字符串或数值字符串。S1 只确认已观察字段的形态，未把所有 `_props` 的语义与继承覆盖关系宣称为完备。

## 七、逐域能力表（截至 S1 自验）

状态词固定：`未开始` → `进行中` → `已自验` → `已复验` → `已收口`。**能力词**沿用计划书：`未适配 / 只读可用 / 原生可写待验证 / 原生可写已验收`。S1 只登记契约证据，没有生产适配器，因此生产能力均为“未适配”；表中“未开放”是写入口事实。

| 域 | S1 证据状态 | 当前生产读能力 | 原生写 | 依据 / 未开放原因与下一步 |
| --- | --- | --- | --- | --- |
| 版本/环境识别 | 已自验（只读） | 未适配 | 不适用 | §二规则与布局证据；S2 才写识别与拒写测试 |
| 数据库模板/语言包 | 已自验（`items.json` 结构） | 未适配 | 不适用 | 26 张表仅对 items 做全量字段形态；名称解析/语言包表尚未逐张核对 |
| 档案身份与 `spt` 元数据 | 已自验（只读） | 未适配 | 未开放 | 顶层骨架、模型可选字段、脱敏规则已定；身份值敏感，不能开放裸写 |
| PMC / Scav 基础与属性 | 部分·已自验 | 未适配 | 未开放 | 角色键集合/差异已录；Health/Stats 等子结构未全量契约化 |
| 物品模板 `_props` 与继承树 | 已自验（字段形态） | 未适配 | 不适用 | §三/§六；`armorClass` 双形态、模型忽略字段风险已登记 |
| 仓库/装备/容器物品树 | 已自验（只读） | 未适配 | 未开放 | §五；可作 S2 首个只读视图；移动/叠数/旋转规则尚未验证，写保持关闭 |
| 护甲、插板及子件 | 已自验（只读） | 未适配 | 未开放 | 原生耐久/子件位置与大小写敏感已取证；无任何写入许可，不复用迁移补板 |
| 任务与成就 | 部分·已自验 | 未适配 | 未开放 | 仅列表元素键与数量线索；状态机/条件结构未核对 |
| 技能/专精/生命等成长数据 | 未开始 | 未适配 | 未开放 | 只见到键/列表长度；不能写 |
| 商人、交易、Ragfair | 未开始 | 未适配 | 未开放 | 未盘点，保持关闭 |
| 藏身处与生产 | 未开始 | 未适配 | 未开放 | 只知 Areas 列表计数；配方/生产/区域等级未核对 |
| 预设/外观/百科/统计等余域 | 未开始 | 未适配 | 未开放 | 只知顶层存在；不能写 |

## 八、进入 S2 / S3 的建议（待用户拍板，不是既定实现）

- **S2 第一笔只读纵切**：版本/布局识别 + `templates/items.json` 字典按需读取 + 单个角色的 `Inventory` 只读视图（根/父子/模板名称/堆叠/板槽统计）。这些有可复算真档数字（208/25/473/28 等）可做对照；其余域不开放读写，不要为了铺页面猜字段。只读副本验收应再次确认原档/库指纹不变。
- **S3 第一笔原生写入候选**：单个已拥有医疗物品实例的 `upd.MedKit.HpResource`（或等价 `FoodDrink.HpPercent`/`Resource.Value` 单标量）。理由：值是普通 int、有实例 id 可精确定位、不触碰容器几何/模板继承/经济换算、在编辑器中可直接重读核对。它仍是**候选**：样本只证明字段存在与范围，目标服务端/客户端加载后是否重算/钳制/回写须在隔离测试档按 S3 八步实测；若被推翻，在计划书回填原因再选，不硬写。
- **明确后置**：移动/旋转物品、拆分合并叠数、嵌套容器、护甲板/子件写、任务状态、商人/经济。没有目标实机证据与能力闸门前，后端保持拒绝、界面如实只读。

## 九、未收口与限制

- 样本只有两套真实档与一个 5.0 库版本；字段“未出现”不等于非法或不存在，未出现的 `Upd`/模型字段需在后续真样本或目标运行时继续核对。
- 服务端模型对照停留在类型声明/忽略标记/JSON 词法覆盖；业务不变量（例如哪些数值服务器会重算、槽位锁定规则、任务条件）未验证。
- 真实副本的编辑器隔离写入、目标服务端/客户端加载保存、撤回逐字节还原均未开始；本表没有任何 E2/E3 结论。
- 本轮仅新增调研工具、自检夹具与本底稿并回填计划书；没有生产源码改动，没有改真实库/档/配置，没有 commit/push。

---

## 十、后续生产实现索引（2026-12-16 追加；不追改 S1 历史底稿）

> 本文件第二至九节保留 S1 取样时口径；其中“候选／未写成生产逻辑／不开放写”等是当时状态。现行实现、风险边界与证据以 [0.5.0 独立计划书 §一、§五、§九](../plans/0.5.0-5.0.0BE原生适配.md) 为准。

- **S4 最新（2026-12-18 01:15，普通固定矩形可叠资格扩到数量调整、同模板合并、拆叠）**：新增共享门 `src-tauri/src/native_fixed_stack.rs`，`native_stack.rs` 不再按五名称前缀放行，改为普通顶层、无子件、静态正宽高与叠数上限的固定矩形可叠模板；数量调整仍只改已有计数。`native_merge.rs` 复用同门与溢出转移规则，仍限同模板、同元数据，来源保留正数，只改两处计数。`native_split.rs` 复用同门并按来源固定整矩形 `first_free_rect` 先行后列找首个空位，不旋转、只新增一个顶层同模板叶件；新 ID 全档无碰撞、来源留正、有效上限与原独立事务不变。没有新增命令、账本、错误码、卡片或九语，生产界面仍共用原入口。真实模板只读清点 5,902 个模板中 212 个 `StackMaxSize>1` 全通过共享字段门：198 弹药、5 货币、9 信息文档（8 个 1×2、`scheme` 2×2）；旧五前缀候选 203 个，新增承认 9 个信息文档。**本批是核心/纯状态扩量与本地矩阵验证；尚未把新矩形数量调整、合并、拆叠逐一送客户端验收，不能把静态合格或旧移动实机证据写成所有新操作已被游戏接受。** 弹药盒/特殊 StackSlot、旋转折叠、维修/内衬、嵌套挂件、跨模板合并继续关闭，规则与反编译证据见 [B 线只读取证](../plans/原生编辑规则-B线只读取证.md)。

- **S4 历史验收（2026-12-18 00:40，固定矩形整叠移动矩阵与隔离可逆验收收口）**：规则仍为 `fixed_footprint_top_level_whole_stack_transform_v3`，无新增命令、账本、错误码、卡片或九语；23:42 表驱动矩阵已覆盖真实静态固定矩形模板的 517 允许案与 588 拒绝案。随后在正常 `/stash → 移动物品` 的隔离调试编辑器真实页面完成四组可逆写：可叠 23 件 1×2 `(9,60,r0)→(9,68,r0)`、同件 `(9,68,r0)→(7,71,r1)`、可叠 17 件 2×2 `(8,46,r0)→(5,68,r1)`、单件 3×2 `(7,56,r0)→(8,64,r1)`（转向后 2×3）；每组预览零写、只改实际变化的位置/朝向叶、写前备份等于原档、撤回恢复原字节并移除账本、再写同后哈希。真实隔离 SPT 5.0.0BE 完成首轮加载、正常退出、重启第二轮与再次正常退出；5 份隔离档快照均保持三件样本身份、数量、位置，客户端主菜单/角色仓库正常渲染。证据 `src-tauri/target/matrix-live/evidence/a-*.json` 与 `client-acceptance.json`（忽略区）。截图受窗宽裁切，只证明两轮客户端加载/渲染/保存，逐件结果来自客户端规范化后的存档；仅隔离副本，真实档只读。[原生编辑规则 B 线只读取证](../plans/原生编辑规则-B线只读取证.md) 同批固化：运行时复合物尺寸、过滤器、盒容量/特殊 StackSlot、内衬/维修默认值分层为已确认或待证；枪/容器等动态尺寸、嵌套子件、特殊槽与维修编辑仍未开放。以下两条较早 S4 条目保留其当时白名单与验收范围，不代替本条现行口径。

- **S2 已收口**：`src-tauri/src/native.rs` 原生分类/失败关闭与只读概览；未知、混合、半套、坏档不交给 4.1 修改器；新构建真窗口与两真实档隔离副本已复验。
- **S3 已收口**：`src-tauri/src/native_write.rs` 只开放已有医疗包 `upd.MedKit.HpResource` 单标量实验写；编辑器 E2 与隔离副本目标 5.0.0BE 服务端/客户端加载保存退出再读 E3 均已验，不外推到其他字段或正式真实档。
- **S4 历史记录（2026-12-17 23:05，v3 首次隔离验收；后续矩阵、四组可逆写与 B 线规则见上）**：`native_move::RULE=fixed_footprint_top_level_whole_stack_transform_v3`，同角色仓库根内无子件、模板固定占地的普通整叠支持平移、`r=0/1` 旋转或旋转并移动；原地旋转可落在旧占地内，纯平移仍须证明新格空，目标半转交换宽高、仍按全部其他顶层物品保守占用证明。只替换实际变化的 `location.x/y/r` 整数 token，叠数不少于1且不超模板上限，数量、`upd`、编号、模板与其他物品保持。正常 `/stash` 的移动页提供自绘横竖单选、方向键循环、目标朝向实际占地与 `targetR` 预览/确认载荷。23:05 在隔离 UNHEARD 副本上对 `MRE个人即食口粮` 整叠 1 件完成 `(9,29,r0)→(8,70,r1)`：编辑器真实窗口预览不写、确认只改三叶、撤回逐字节恢复原哈希并移除账本、再写同后哈希；隔离 SPT 5.0.0BE 两轮加载均读到横放口粮、来源两格为空，正常退出后库存保持，第二轮相对首轮保存仅四个非库存运行时字段更新。合成夹具覆盖 9 个合法预览与多类拒绝；Rust 定向 **21 passed / 1 ignored**、全量库 **230 passed / 0 failed / 31 ignored**（本批验收只改前端文案/契约与文档，未改 Rust）；批次末 `npm run gate` 退出 0：svelte-check 0 错 0 警、eslint 通过、vitest **19 文件 276 项全过**（文档断言测试 **157**、移动契约 **10**），`git diff --check` 退出 0。**这里只证该固定占地多格单样本；枪/容器等动态占地或特殊槽位、其他尺寸/类别仍不开放或未验证，不把单样本外推为任意品类可写。** **历史 v2**：直立固定占地普通整叠仅改 `location.x/y`；Rust 定向19/1忽略、TS9；E9 已完成隔离编辑器与目标 SPT5.0.0BE 对直立 1×1 M855 80 发 `(3,0)→(4,41)` 的单样本验收，正常退出重启保持，仅限该隔离样本，不能冒充 v3 旋转/多格证据。以下为原四链、合并与拆叠记录（各自证据限当时版本样本）：**S4 进行中（四链与最小合并子集均有隔离复验，恢复/并发加固已落地）**：`native_stash.rs` 仅换同角色仓库根下保守白名单两件同占地普通物品的 `location.x/y`；`native_stack.rs` 仅改已有普通堆叠的 `upd.StackObjectsCount`（1–有效上限，上限取模板 `StackMaxSize` 与 1,000,000 较小者）；`native_move.rs` 仅移同角色仓库根模板 `StackMaxSize==1`、实际数量 1、固定占地无子件的普通单件坐标到保守占用模型证明的空位；`native_write.rs` 仅改已有医疗包 `upd.MedKit.HpResource`（0–模板上限）。四项均走预览不写→确认→写前复核→自动备份核验→原子定点写→重读复验→独立撤回点，且均已落地按目标路径分槽 journal、真实 `undoAvailable`、仅所有权匹配时条件补偿回滚、区分回滚失败与跳过、迟到 IPC 应答隔离和严重告警。目标真实 5.0.0BE 隔离回环分别为医疗包 E3、堆叠计数 E4（游戏货币 `$1 234`）、单件固定 MRE 移动 E5（可见并保存保持 `(0,51)`）、两叠普通物品换位 E6（M855 与 M882 在游戏默认库存可见互换并正常保存保持）。只读仓库 `/stash` 对真实保存隔离 B 档 PMC226件可定位、Scav 空缺仓库如实说明且零写控件；只读不扩大写边界。E6 后游戏正常保存使旧撤回点失效，最终构建真实窗口四链撤回均由后端真实状态置灰。同模板两叠溢出计数合并已有 `native_merge.rs` 的只读预览核与事务化确认写/撤回内核，并在 `native_merge_cmd.rs` 接为 `native_merge_status/preview/apply/undo` 四个 Tauri 命令与 TS `phxNativeMerge` IPC 封装（JSON 契约夹具钉住 camelCase 键）；预览附当前模板指纹与带版本域的 `planDigest`，确认写先绑定旧哈希、模板指纹、目标/来源与完整计划；新增 `native_merge_txn.rs` 独立分槽密封账本：替换前落 `COMMITTING`，成功落 `APPLIED`，撤回先落独立 `UNDOING` 并保留 `UNDONE` 墓碑，异常按盘面与备份分类并 W3 锁闭；新增 `native_merge_error.rs` 返回 W0–W3 结构化错误；合并入口严格校验实例键/位置/旋转/`SpawnedInSession`、全档 ID 唯一、模板固定占地与上限及重复解码键。`src/lib/nativeMergeState.ts` 纯状态机消费同一夹具守卫旧预览、迟到/错配回执、写失败分类、恢复锁闭与待续做撤回 ID；`src/lib/components/PhxNativeMerge.svelte` 与 `src/lib/nativeMergeCard.ts` 已挂到首页原生实验区，并在 E7 修复无当前预览时预览键被误禁用；DOM 控制器经 `phxNativeMerge` 四命令封装取数、预览与确认写/撤回，纯状态测试覆盖在途旧应答取消、确认前不发请求、结构化 W1/W3、本档写锁与待续做撤回沿用同一 ID，九语种各补 39 条 `native.merge.*` 文案。同角色同模板仓库根普通叶两叠均在有效上限内、目标未满且溢出后来源至少留 1，只改两处已有 `StackObjectsCount` 整数 token，不删记录、不新增 id、不拆叠。确认写在任何备份/写入前重算模板指纹与计划摘要，不符报 `template_changed`/`plan_mismatch` 且不建备份或账本；排他创建备份并核验后持久化带校验的提交意图，再原子定点写、复验并落 `APPLIED`（落账失败仍可审计，同操作 ID 重放不二次扣）。写调用报错后复读盘面：完整原字节报确定未写，完整新字节继续复验，第三种或不可读盘面进 W3 恢复锁闭；补偿/撤回失败也保守锁闭并保留现场。命令适配取应用内锁、校验当前选中档案并返回结构化错误，不重复算术或直接写盘。现有证据为合成 JSON 夹具、注入 IO、核心/纯状态/契约测试，以及 E7 隔离回环：修复无当前预览时预览入口被误禁用后，编辑器在隔离副本完成同模板两叠 M855 预览→确认写→撤回→再写，目标 5.0.0BE 客户端经 SPT Launcher 真实加载进入仓库可见目标 80/来源 40，正常退出保存后再启动保持。仅该同模板两叠隔离样本；跨进程排他租约、操作系统掉电级数据/目录持久性证明未完成，不把应用内锁、合成 IO 与单个实机样本外推为完整崩溃安全或通用验收。对外能力词仍为只读/实验写，不开放全量拆叠。仅证明各自白名单、字段、物品与隔离副本；全量拆叠/合并、容器嵌套、装备子件、任意其他 `_props`/运行期字段仍关闭，跨进程 CAS 与掉电级目录持久性未实现，S4 整体未收口、S5 未开始、未发布。详见计划 §九与各 `src-tauri/src/native_*.rs`。
- **S4 拆叠（规划、纯内存候选构造、独立库内持久事务、Tauri 命令适配、最小 TS 前端；E8 已完成隔离编辑器与目标 5.0.0BE 单样本验收）**：`native_split::preview_split` 仅从原文/角色/来源 ID/新 ID/数量返回纯内存 `SplitPlan`，白名单限同角色仓库根五前缀普通无子件固定 1×1 堆叠，校验新 ID 严格 24 位小写 hex 且全档唯一、来源留正、新叠正整数且不超上限，复用保守占用证明选先行后列首个确定空格，输出模板指纹、写前 SHA-256 与域分离摘要；不创建记录、不生成候选 ID、不改原文、不写盘、不注册命令或界面。`prepare_split`／`patched_from_plan` 在重算计划一致后只改来源计数 token 并于内存追加一条六键新叠记录，保留 BOM/CRLF/原空白/转义/未知域，严格重解码整树核对后返回 `PreparedSplit`。独立库模块 `native_split_txn` 消费该候选：排他原文备份并核验→密封分槽账本绑定目标/备份/ID/模板指纹/计划摘要/前后哈希与数量→先落 `COMMITTING`→原子替换并完整读回复验→`APPLIED`；相同 apply ID 幂等。撤回独立 `undoId` 绑定期望 A 哈希、先落 `UNDOING`，恢复并核验 B 后保留 `UNDONE` 墓碑，相同 undo ID 幂等；坏账本/坏备份/外部盘面/意外状态持久 `NEEDS_RECOVERY` 锁闭后续 apply/undo，扫描补齐缺失墓碑。`native_split_cmd` 已接为 `native_split_status/preview/apply/undo` 四个 Tauri 命令：预览由 OS 随机 12 字节生成 24 位小写 hex 新叠 ID，只对全档碰撞最多重试 8 次；确认写绑定写前哈希、当前模板指纹与计划摘要，任一变化在备份和账本前拒绝，并绑定 operationId 防重用；撤回携带可选期望写后哈希；`native_split_error` 返回 W0–W3 camelCase 结构化错误。拆叠定向核心/命令/错误与事务测试 31 项通过；最小前端新增 TypeScript IPC 封装、纯状态机、无 DOM 控制器与首页原生实验区拆叠卡片（九语种各 44 条 `native.split.*`），三组前端定向测试 19 项通过。并在 E8 完成隔离编辑器真实闭环（首次拆 17 后来源 60→43、撤回回 60；再拆 11 后来源 49、新叠 11、上限 80）与隔离目标 5.0.0BE 实机回环（加载后仓库悬停显示 M855 来源 49、第 11 行第 1 列新叠 11，正常退出并重启仍保持）；这些只证该固定 1×1 M855 隔离样本，未写正式真实档。应用级锁、跨进程租约与掉电级目录持久性未证；任意占地/复杂物品、全量拆叠、删来源的全量合并、容器嵌套及装备子件仍关闭。
- **S5 未开始**：0.5.0 仍是 0.4.0 发布线之后的未发布开发树，以上实验能力不等于整份 5.0 档案可编辑。
