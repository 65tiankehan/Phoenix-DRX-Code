<!--
SPT Forge「Mod Description」的长期介绍源文件。
整段（HTML 注释之外）复制粘贴到 Forge 表单即可。
长期介绍说明产品是什么、能做什么、边界在哪里；每版改动写在 Create Mod Version 的 Description。
-->

# **_SPT's save files have been a wasteland: no standard, no safety net, no one to answer for what breaks. Phoenix-DRX is the fire that ends that — and the first thing it promises is that whatever it burns, it can bring back._**

**Phoenix-DRX is a desktop editor for SPT save files.** It supports native editing of **SPT 4.1.x** profiles as well as **SPT 5.0.0BE**. The original SPT 4.1.x support is retained in the current **Phoenix-DRX 0.4.1**, which adds SPT 5.0.0BE compatibility without replacing Phoenix-DRX's one complete interface or changing how your profile is edited. The editor reads and writes the profile JSON directly on your own machine — no server mod, no game injection, and no account needed to edit.

[Features](#features) · [Screenshots](#screenshots) · [Install](#install) · [Data safety](#data-safety) · [Notes](#notes) · [Disclaimer](#disclaimer)

## Features

- **One complete interface** — Home, characters, traders, quests, hideout, stash, presets, encyclopedia, inspection, backups and settings live in one consistent desktop application. The pages are built for real editing workflows, not a read-only overview.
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

![Welcome to Phoenix](https://raw.githubusercontent.com/65tiankehan/Phoenix-DRX-Code/master/docs/forge/screenshots/01-welcome.png)

![Automatic backups and multi-server profile management](https://raw.githubusercontent.com/65tiankehan/Phoenix-DRX-Code/master/docs/forge/screenshots/02-safety.png)

![Phoenix-DRX is ready](https://raw.githubusercontent.com/65tiankehan/Phoenix-DRX-Code/master/docs/forge/screenshots/03-all-set.png)

## Install

1. Download the `.zip` from the **Download** button. The store's **Install** button cannot run a standalone installer.
2. Unpack it and check the SHA-256 listed in `install-notes.txt`, then run `Phoenix-DRX_<version>_x64-installer.exe`.
3. The installer can detect an older installation and update it in place while keeping your settings. It follows your Windows display language.
4. On first launch, choose your SPT server root, for example `E:\EFT`.

The release also includes `.msi` and `-setup.exe` packages if you prefer a standard Windows installer.

**SPT 4.1.x and SPT 5.0.0BE are both supported.** Version **0.4.1** is recommended for new installs and includes the latest fixes. It requires Windows 10/11 x64 and Microsoft Edge WebView2; the installer handles a missing runtime. If you need to return to an earlier release, **0.4.0** remains available from the Releases page.

## Data safety

Every write to your profile is preceded by an automatic backup:

`%APPDATA%\com.phoenix.drx\backups\`

Backups are kept per profile, keyed by the profile file name plus a short hash of its full path. The most recent 10 are kept. Restore one at any time from the **Backups** page.

Writes replace the profile as a whole using a temporary file and atomic replacement, so a failed save does not leave a half-written profile. Results are read back for verification, and rapid autosaves are serialized so an older save cannot overwrite a newer edit.

The editor changes profile files on disk. It does not edit the server's database or modify game executables. **Close SPT and the game before editing.** The server keeps the profile in memory and may overwrite disk changes on its next save; Phoenix-DRX cannot guarantee that it will detect a running server.

Profile editing is local by default and requires no account. Phoenix-DRX does not automatically upload your save. App features use the network separately from profile editing: item icons are fetched from `assets.tarkov.dev`; update and announcement feeds and private GitHub preference sync also use the network when enabled. Item icons can be switched off in Settings. Any online feature may send the data needed to provide that feature.

## Notes

- **Not a server mod.** Nothing is installed into `user\mods\`. Phoenix-DRX is a standalone desktop application.
- **Native editing, not a version converter.** Each release edits profiles of the SPT version line it targets, in their own structure. Complete cross-version upgrading, compliant downgrading and merging edits made after switching versions are not yet delivered. The migration page is an early, limited entry. Keep independent backups before editing.
- **Close the server while editing.** If the game or server has the profile open, its in-memory state may overwrite your edits on the next save.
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

**中文简介：** Phoenix-DRX 是一款 SPT 本地存档桌面编辑器，支持 **SPT 4.1.x** 与 **SPT 5.0.0BE** 存档的原生编辑。当前 **Phoenix-DRX 0.4.1** 在原有 SPT 4.1.x 编辑能力的基础上加入 SPT 5.0.0BE 适配，始终保留同一套完整的 Phoenix-DRX 界面，直接读写玩家电脑上的存档，不是服务器 mod，也不注入游戏进程。你可以编辑角色、技能、健康、服装、商人、任务、藏身处、仓库与特殊槽，管理预设、检视物品、运行问题扫描；每次写入前自动备份，支持整份替换、结果复核与备份回档。它不是完整的跨版本升降级工具，首次使用请先备份原始存档。永久免费、MIT 开源。

---

### **_On the land of Single Player T∗∗∗∗∗, in the territories of saved records, the earth is barren and the sky has gone dark — no stars, no dawn, only an endless night. In the king's castle the sovereign sits on a rotting throne, and the people endure hunger, poverty, and plague. They have waited a long time for someone to come. That burden now falls on the phoenix reborn from fierce fire. With flame and lightning across the sky, it will tear apart the filthy, disordered old era, and the roar of the new king will burn everything — and bring salvation to those who have suffered too long. Everything, everything begins tonight._**
