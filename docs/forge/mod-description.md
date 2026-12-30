<!--
SPT Forge「Mod Description」的长期介绍源文件。
整段（HTML 注释之外）复制粘贴到 Forge 表单即可。
长期介绍说明产品是什么、能做什么、边界在哪里；每版改动写在 Create Mod Version 的 Description。
-->

# **_SPT's save files have been a wasteland: no standard, no safety net, no one to answer for what breaks. Phoenix-DRX is the fire that ends that — and the first thing it promises is that whatever it burns, it can bring back._**

**Phoenix-DRX is a desktop editor for SPT save files.** It natively edits profiles for **SPT 4.1.x, SPT 5.0.0BE, SPT 5.0.0 and SPT 5.0.1** — all four have been tested — in one complete interface. Version **0.4.3** adds a dedicated Map Unlock page with backup-first, reversible map access changes. It also completes the real next-tier Prestige flow with level 1 / 0 XP character setup and reset traders, protects SPT 5 story quests from direct editing, and improves save fidelity. The editor runs on your own machine — no server mod, no game injection, and no account needed to edit.

[Features](#features) · [Screenshots](#screenshots) · [Install](#install) · [Data safety](#data-safety) · [Notes](#notes) · [Disclaimer](#disclaimer)

## Features

- **One complete interface** — Home, characters, traders, quests, hideout, stash, presets, encyclopedia, inspection, backups and settings live in one consistent desktop application. The pages are built for real editing workflows, not a read-only overview.
- **Nine themes and one icon language** — Ember, Obsidian, Paper, Vice, Ocean, Leonida, Zinc, Chalk and Ink recolor the entire application, from server selection and Home to Settings. Navigation and action icons share one rounded line style and inherit the active theme's accent color.
- **Prestige archive** — Review stage requirements and rewards, edit the stored prestige marker with conflict checks, or rebuild the PMC for a supported server-configured prestige stage. The rebuild follows the installed server transfer rules, inherits eligible skill progress, writes achievements and unlocks, and keeps a full pre-write backup. SPT rules and the server version determine what is supported; this is not a promise that every modded rule set can be applied.
- **Expansion center** — Browse the server's store catalog, filter by category or ownership, stage entitlement changes, and save or revert expansions with read-back verification and automatic backup. Tarcoin balance editing is supported; no real payment is made. Stash capacity is shown for reference only and is not written.
- **Flea archive** — Read the trading records stored in the profile: trading reputation, active offers, completed sales and returned offers. These pages report what the server recorded; they do not create listings, forge sales or edit reputation.
- **Character** — Edit nickname, side, level and experience, appearance and clothing, health and skills. Gear and equipment can be inspected alongside the character.
- **Health & skills** — Edit health values within their allowed ranges, review and change skill progress, and see weapon mastering limits taken from the server's own tables.
- **Traders** — Review and edit trader loyalty, sales sums and standing, with changes checked against the server's trader rules.
- **Quests** — Edit supported quest states, including event quests, with validation against the server's status rules rather than silently accepting unknown values.
- **Hideout** — Review hideout areas and edit their levels up to the stages allowed by the server's area table. Unknown fields and data from newer SPT versions are preserved.
- **Stash & special slots** — Work with multi-cell items on the stash grid: move, rotate, split and merge stacks where the item's rules allow it. Add items by localized name, short name or template ID. PMC and Scav inventories are handled separately, including supported special-slot edits and exchanges.
- **Presets & loadouts** — Keep your own weapon and equipment builds, import or export them, and use ready-made loadouts built from server data.
- **Encyclopedia & inspection** — Browse the item catalog with weapon statistics and attachment details, inspect weapons in your stash, and build a preset from parts.
- **Problem scan** — Run a read-only checkup for level and experience table mismatches, quest status consistency, duplicate ids, orphaned items, overlapping cells, piles over the stack limit and guns inside cases. It reports and never writes.
- **Backups & rollback** — Create an automatic backup before every profile write and restore a previous snapshot from the Backups page.
- **Multiple interface languages** — Use the editor in Chinese, English and other included languages, with a dark desktop interface designed to stay out of the way.

## Screenshots

![Phoenix-DRX Ember homepage with campaign progress, operator dossier, skills, health, stash and quick access](https://raw.githubusercontent.com/65tiankehan/Phoenix-DRX-Code/master/docs/forge/screenshots/01-home.png)

![Redesigned Character page with identity, level and experience, prestige, health, appearance and equipped gear](https://raw.githubusercontent.com/65tiankehan/Phoenix-DRX-Code/master/docs/forge/screenshots/02-character.png)

![Phoenix-DRX Settings with nine whole-app themes](https://raw.githubusercontent.com/65tiankehan/Phoenix-DRX-Code/master/docs/forge/screenshots/03-settings.png)

## Install

1. Download the `.zip` from the **Download** button. The store's **Install** button cannot run a standalone installer.
2. Unpack it and check the SHA-256 listed in `install-notes.txt`, then run `Phoenix-DRX_<version>_x64-installer.exe`.
3. The installer can detect an older installation and update it in place while keeping your settings. It follows your Windows display language.
4. On first launch, choose your SPT server root, for example `E:\EFT`.

The release also includes `.msi` and `-setup.exe` packages if you prefer a standard Windows installer.

**Supported and tested: SPT 4.1.x, SPT 5.0.0BE, SPT 5.0.0 and SPT 5.0.1.** Version **0.4.3** is recommended for new installs and includes the latest features and fixes. It requires Windows 10/11 x64 and Microsoft Edge WebView2; the installer handles a missing runtime. Earlier releases remain available from the Releases page.

## Data safety

Every write to a profile or a map access setting is preceded by an automatic backup:

`%APPDATA%\com.phoenix.drx\backups\`

Backups are kept per profile, keyed by the profile file name plus a short hash of its full path. The most recent 10 are kept. Restore one at any time from the **Backups** page.

Writes use a temporary file and atomic replacement, so a failed save does not leave a half-written file. Results are read back for verification, and supported saves avoid rewriting unchanged data. Unchanged health, trader and Scav saves do not create backup copies.

Most pages edit profile files only. **Map Unlock** is the exception: its current-profile scope changes only that profile's access list, while its server-wide scope changes the map gate condition in the installed SPT server's configuration, affecting every profile on that server. Restart the server after applying map changes. It does not change quests, loot, bosses or difficulty and does not modify game executables. Restore only reverses unlocks recorded by Phoenix-DRX and backs up the files first. **Close SPT and the game before editing.** Key write paths now refuse to write when a running SPT server process is detected, but this protection is not universal.

Profile editing is local by default and requires no account. Phoenix-DRX does not automatically upload your save. App features use the network separately from profile editing: item icons are fetched from `assets.tarkov.dev`; update and announcement feeds and private GitHub preference sync also use the network when enabled. Item icons can be switched off in Settings. Any online feature may send the data needed to provide that feature.

## Notes

- **Not a server mod.** Nothing is installed into `user\mods\`. Phoenix-DRX is a standalone desktop application.
- **Native editing, not a version converter.** Phoenix-DRX edits **SPT 4.1.x, SPT 5.0.0BE, SPT 5.0.0 and SPT 5.0.1** profiles in their own structures. Complete cross-version upgrading, compliant downgrading and merging edits made after switching versions are not yet delivered. The migration page is an early, limited entry. Keep independent backups before editing.
- **Close the server while editing.** Some entry points check for a running SPT server first, but the protection is not universal; in-memory server state may overwrite edits on its next save.
- **SPT updates can change rules.** Phoenix-DRX validates edits against the installed server's templates and data and preserves fields it does not understand, but a new SPT version may still introduce behavior that requires an editor update. Check the release notes for the supported SPT version.
- **Free and open source.** MIT licensed. No activation, no VIP tier, no expiry.

## Links

- **Source:** https://github.com/65tiankehan/Phoenix-DRX-Code
- **Releases:** https://github.com/65tiankehan/Phoenix-DRX-releases/releases
- **Website:** https://65tiankehan.github.io/Phoenix-DRX/
- **Discord:** https://discord.gg/Nb8mhH2UDf

## Disclaimer

Not affiliated with Battlestate Games or the SPT team. Back up your profile before editing and proceed at your own risk.

---

**中文简介：** Phoenix-DRX 是一款 SPT 本地存档桌面编辑器，经测试支持 **SPT 4.1.x、SPT 5.0.0BE、SPT 5.0.0 与 SPT 5.0.1** 存档的原生编辑，全部使用同一套完整界面。当前 **Phoenix-DRX 0.4.3** 新增「地图解锁」页面：区分当前存档与全服务器范围，解锁前自动备份，恢复只撤销本工具登记的地图门禁改动。真实转生收口为仅执行下一次晋升，新角色重置为 1 级、0 经验并按服务器规则重建全部商人初始状态；同时保护 SPT 5 主线剧情任务不被直接改写，改善角色、健康、商人、Scav 与仓库的保存保真。你可以继续使用 Ember 九套主题编辑角色、技能、健康、服装、商人、普通任务、藏身处、仓库与特殊槽，管理扩展中心权益、只读查看跳蚤市场记录，并运行问题扫描。地图解锁目前不改变任务、物资或难度；它不是完整的跨版本升降级工具，首次使用请先备份原始存档。永久免费、MIT 开源。

---

### **_On the land of Single Player T∗∗∗∗∗, in the territories of saved records, the earth is barren and the sky has gone dark — no stars, no dawn, only an endless night. In the king's castle the sovereign sits on a rotting throne, and the people endure hunger, poverty, and plague. They have waited a long time for someone to come. That burden now falls on the phoenix reborn from fierce fire. With flame and lightning across the sky, it will tear apart the filthy, disordered old era, and the roar of the new king will burn everything — and bring salvation to those who have suffered too long. Everything, everything begins tonight._**
