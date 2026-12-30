# Phoenix DRX

[![最新版本](https://img.shields.io/github/v/release/65tiankehan/Phoenix-DRX-releases?label=release&color=0091ff)](https://github.com/65tiankehan/Phoenix-DRX-releases/releases/latest)
[![下载量](https://img.shields.io/github/downloads/65tiankehan/Phoenix-DRX-releases/total?label=downloads)](https://github.com/65tiankehan/Phoenix-DRX-releases)
[![界面语言](https://img.shields.io/badge/languages-9-30d158)](#界面语言)
[![永久免费](https://img.shields.io/badge/price-free%20forever-ffc860)](#永远免费)
[![KOOK 社区](https://img.shields.io/badge/KOOK-社区-5865f2)](https://kook.vip/u8iES4)

**SPT 存档编辑器**  一个 Windows 桌面程序，用来查看和修改《单机塔科夫（SPT）》的本地存档：角色、健康、技能、服装、商人、任务、藏身处、仓库物品、预设与检视。

**Free desktop editor for SPT save files on Windows.** Native editing for **SPT 4.1.x, SPT 5.0.0BE, SPT 5.0.0 and SPT 5.0.1**, with one complete interface, automatic backups before writes, and **9 interface languages**.

> **支持版本（已测试）：SPT 4.1.x、SPT 5.0.0BE、SPT 5.0.0、SPT 5.0.1。** 当前 **0.4.3** 在 Ember 主题与整套原生编辑能力之上，新增「地图解锁」页面，并收口真实转生、主线剧情任务保护、角色保存保真与仓库显示修正。各版本仍分别按自身结构读写，它不是完整的跨版本升降级工具。

<img src="docs/forge/screenshots/01-home.png" alt="Phoenix DRX Ember 首页" width="900">

<img src="docs/forge/screenshots/02-character.png" alt="Phoenix DRX 角色档案" width="900">

- **写入有保护**：写入存档或地图门禁配置前先自动备份，默认保留最近 10 份；整份替换原文件，保存后重读核对，备份页可回滚。
- **九种界面语言**：简体中文 / English / Русский / Deutsch / Français / Español / Polski / Português (BR) / Türkçe。
- **九套全应用主题**：Ember、Obsidian、Paper、Vice、Ocean、Leonida、Zinc、Chalk、Ink；主按钮、开关、进度、图标与底部导航一起换色，界面文字仍保持可读对比。
- **一套完整界面**：首页、角色、地图解锁、健康、技能、商人、任务、藏身处、仓库、预设、图鉴、检视、备份和设置都在正常页面里，不是只读概况或简化替身。
- **按本地模板校验**：物品、商人、任务、藏身处、技能等规则从已安装的 SPT 服务器数据读取；编辑器不认识的字段尽量原样保留，不冒充服务器来猜规则。

**下载**：[官网](https://65tiankehan.github.io/Phoenix-DRX/) · [Releases](https://github.com/65tiankehan/Phoenix-DRX-releases/releases/latest) · [SPT Forge](https://forge.sp-tarkov.com/) 搜索 `Phoenix DRX`

**问题与建议**：[KOOK 社区](https://kook.vip/u8iES4)（中文，最快）· [GitHub Issues](https://github.com/65tiankehan/Phoenix-DRX-Code/issues) · [使用文档](https://github.com/65tiankehan/Phoenix-DRX-Code/wiki)

> 如果这个工具帮你省了时间，点个 star 能让更多塔科夫玩家搜到它。

---

## 它能做什么

| 页面 | 能做什么 |
|---|---|
| 首页 | 当前档案概览：任务、藏身处、仓库、商人、技能、健康与角色入口 |
| 转生档案 | 查看各阶门槛与所得，只读显示已记录转生次数；仅在支持时执行下一次真实转生，本机按服务器规则重建角色、商人与奖励，写前保留整档备份 |
| 地图解锁 | 查看 11 张主地图的进入状态，按当前存档或全服务器范围选择并应用解锁；写前备份，展示本次方案的影响范围，恢复只撤销本工具登记的解锁 |
| 扩展中心 | 按分类与拥有状态浏览服务器商店目录，草稿式调整权益并校验保存；塔币余额可编辑，不发起真实付款，仓库扩容暂不写入 |
| 跳蚤市场 | 只读查看存档中记录的交易信誉、在售报价、成交与到期退回；不伪造交易记录 |
| 角色 / 健康 / 技能 | 昵称、阵营、等级与经验、转生与武器预设；健康、水分、能量及上限；技能等级、武器熟练度与专精 |
| 角色衣服 / Scav | 按本地模板选择外观、服装与语音；PMC 与 Scav 分开查看和编辑，包括 Scav 特殊槽 |
| 仓库 / 口袋 / 特殊槽 | 真实图标网格、添加物品、搜索与筛选、货币调整、整叠移动、拆叠、合并、旋转/换位与特殊槽编辑；按模板和实际落位校验 |
| 商人 / 任务 / 藏身处 | 商人忠诚与销售；普通任务状态、事件任务与计时（SPT 5 主线剧情任务只读保护）；藏身处区域等级与配方，未知区域与新字段保留 |
| 预设 / 图鉴 / 检视 | 武器与装备预设的导入、导出、入库与套装入库；物品图鉴、武器检视、配件与改装指标 |
| 问题检测 | 只读体检：等级/经验表不一致、任务状态异常、重复 id、孤立物品、越界堆叠、重叠格与箱内枪支等；报告不写盘 |
| 备份 / 账号 / 设置 | 写前备份、历史回档；多服务器与档案选择；语言、主题、更新检查、公告与联网选项 |

## 数据与联网

- **存档编辑在本机完成**，不需要账号、不注入游戏、不向服务器上传存档，也不是服务器 mod。
- **每次写入存档前先自动备份**，保存在 `%APPDATA%\com.phoenix.drx\backups\`；按存档与路径归档，默认保留最近 10 份，备份页可回档。
- 写入采用临时文件与原子替换，并重读校验；同一页面的连续保存会排队，避免旧结果覆盖新编辑。批量操作先校验，失败不写半批。
- **编辑前请关闭 SPT 与游戏。** 多数页面只改玩家最终存档；地图解锁的「仅当前存档」只改个人名单，「全服务器」会改当前服务器地图配置里的剧情门禁，影响该服务器全部存档，并且要重启服务器后生效。它不修改游戏可执行文件、任务进度、物资、首领或难度；地图解锁、转生、任务与仓库等已接入保护的写入入口若检测到 SPT 服务端正在运行会拒绝写入，保护尚未覆盖所有编辑入口。地图解锁的「恢复」只撤销本工具登记的解锁并先备份，不是通用回滚。首次使用请另留原始存档和服务器配置副本。
- **编辑无需联网**；但物品图标会从 `assets.tarkov.dev` 按需获取并缓存，可在设置中关闭。更新检查、公告、可选 AI 助手与 GitHub 偏好同步也会在启用时联网，可能发送提供该功能所需的数据。
- **跨版本迁移边界**：原生编辑 SPT 4.1.x、SPT 5.0.0BE、SPT 5.0.0 或 SPT 5.0.1 各自的存档，不等于在这些版本之间自动升级、降级或转换。完整升级、降级及旧版继续游玩后的再合并尚未交付；迁移页只是有限入口。回到升级前的存档请用备份。
- **转生、地图与扩展边界**：转生按当前服务器提供的模板与转移规则处理，不支持的档位、规则或数据会明确拒绝，不凭空发奖；新角色从 1 级、0 经验开始并重建全部商人的初始状态，结果仍应以对应游戏客户端和服务端记录为准。地图解锁只解除受支持主地图的进入门禁，不改变任务、物资、首领或难度，不能任意解锁未知或硬锁地图。扩展权益只修改编辑器支持的真实字段，不模拟支付，也不改写服务器运行时规则。

## 要求

- Windows 10 / 11 x64，Microsoft Edge WebView2 运行时（安装器会检测并补齐缺失运行时）。
- **SPT 4.1.x、SPT 5.0.0BE、SPT 5.0.0 或 SPT 5.0.1**，并安装与实际存档版本匹配的服务器数据。
- 程序会自动在游戏根目录下寻找 `SPT_Runtime` 或 `SPT` 目录；首次打开时选游戏根目录，例如 `E:\EFT`。

## 下载

- 官网：https://65tiankehan.github.io/Phoenix-DRX/
- 发版页：https://github.com/65tiankehan/Phoenix-DRX-releases/releases
- SPT Forge：https://forge.sp-tarkov.com/ 搜索 `Phoenix DRX`

推荐下载 `Phoenix-DRX_x.y.z_x64-installer.exe`（自研安装器，可探测并接替旧版安装）。也提供 `-setup.exe`、`.msi` 与免安装 `.zip`；各版本的验证范围与已知边界见对应 Release 说明。需要旧版本时，可从发版页下载历史版本。

## 界面语言

简体中文 / English / Русский / Deutsch / Français / Español / Polski / Português (BR) / Türkçe。

## 永远免费

没有激活码、没有会员、没有有效期、没有功能锁。仓库里不存在任何授权校验代码。MIT 开源。

## 自己构建

需要 Node 20+、Rust stable、WebView2。

```bash
npm install
npm run gate        # 类型检查 + lint + 单元测试
npm run tauri build # 产出安装包
```

开发者须知见 [AGENTS.md](AGENTS.md)，交接入口见 [docs/guides/交接-新对话必读.md](docs/guides/交接-新对话必读.md)。

## 免责

本项目与 Battlestate Games、SPT 官方团队均无关联。它只读写你自己机器上的本地存档文件，请自行承担修改存档带来的风险；改坏了可用备份回滚。

## 许可

[MIT](LICENSE)
