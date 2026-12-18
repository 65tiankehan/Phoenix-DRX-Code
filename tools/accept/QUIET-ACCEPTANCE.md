# 静默单实例验收工具（`quiet-*`）

这是**验收工具基础设施**，不是产品功能、不改变 `npm run gate`。目标：集中做真实编辑器验收时，不碰用户的真实桌面键鼠、不抢开发窗口焦点，一批用例只复用一个隐藏编辑器进程。

> 状态（2026-12-19）：主线程已实测当前**当前桌面隐藏窗口**路线，`real-smoke5` 通过——真实 Tauri/WebView2/Rust 启动到原版 server-select，`initial.png` 有启动 spinner。此前的非活动 WinSta0 桌面路线会使 Tauri 以 `0xC0000142` 失败，**已废弃，不要再走**。本文新增的隔离夹具入口与启动前后前台采样由子代理静态接线，尚未由子代理运行；只有主线程批次实测通过后才能记为验收证据。

## 1. 两条证据链，不能混写

| 模式 | 实际运行的东西 | 能证明 | 不能证明 |
|---|---|---|---|
| `editor-real`（默认） | 验收专用 debug 构建的原版 Tauri 页面 + 真实 Rust 后端；独立应用数据目录；`PHX_QUIET_ACCEPT=1`；初始化完成后以 `SW_HIDE` 隐藏的当前桌面窗口 | 原版页面真实 DOM、WebView2 渲染器内输入/拖拽/截图、真实 Tauri invoke 与后端命令、该隐藏环境下的布局与隔离 I/O | 正常 dev/发行安装包行为；显示窗口时的动画/焦点/托盘/登录恢复/更新行为；真实游戏客户端或服务器进程；用户桌面实际可见画面 |
| `renderer-mock` | `--headless=new` 无头 Edge + 回环 Vite；文档加载前注入显式 JS `mock` | 仅前端渲染器的 DOM/输入/布局/交互 | 真实 IPC、Rust 数据、Tauri 窗口行为、游戏集成 |

`run.log`、`result.json.mode/backend/boundaries` 与 `mockCalls` 是分界标记。`editor-real` 拒绝含 `mock` 的 spec；`renderer-mock` 必须有显式 `mock`，未声明的命令抛 `QuietMockUnmocked`，不会静默回退到真实后端或桌面浏览器。`renderer-mock` 的通过不能拿来写“真实后端已验收”。

## 2. 当前桌面隐藏窗口：不激活、不输入、不切桌面

- Tauri/WebView2 在不活动的 win32 桌面会 `0xC0000142` 初始化失败，因此**不支持后台非活动桌面方案**。`quiet-launch.ps1` 的 runner 路径传入 `-HiddenOnCurrentDesktop`；`quiet-process.mjs` 的 `launchOnQuietDesktop` 是保留的导出名，实际启动的是当前桌面 `SW_HIDE` 子进程，并用 Job Object 约束生命周期。
- `tools/accept/tauri.quiet.config.json` 给验收二进制设置 `app.windows[0].visible=false`、`focus=false`。它只在验收构建中应用，不改正常 `src-tauri/tauri.conf.json`。
- 真实后端由 `quiet-process.mjs` 注入 `PHX_QUIET_ACCEPT=1`。产品 `src-tauri/src/lib.rs` 仅当该变量为 `1` 时在 `setup` 跳过 **tray、auth.restore、updater**。好处：不显示托盘、不读取/恢复真实登录态、不访问更新服务、不另开窗口。**边界：登录恢复、托盘交互、更新流程因此不在真实链覆盖范围；不要给这些功能签“已验收”。** 此门控依赖主线程的 `lib.rs` 改动保存在构建源码中。
- PowerShell 只负责：`CreateProcessW`（共享当前桌面、`CREATE_NO_WINDOW`、显示标志 `SW_HIDE`、仅给子进程设置明确环境变量）和只读前台采样。**没有** `SendKeys`、`SendInput`、`keybd_event`、`mouse_event`、`SetCursorPos`、`SetForegroundWindow`、`AttachThreadInput`、`SwitchDesktop`、CUA 或真实桌面鼠标键盘；没有 `ShowWindow` 激活。不会移动用户焦点或鼠标。
- 输入只在编辑器自己的 WebView2 渲染器内通过回环 CDP 的 `Input.dispatchMouseEvent` / `Input.dispatchKeyEvent` / `Input.insertText` 等执行。`--headless=new` 的 Edge 只用于 `renderer-mock`。

### 前台守卫

- `GetForegroundWindow` / 窗口 PID 的采样由隐藏的 PowerShell 辅助进程完成，**只读**。采样点：`CreateProcessW` 之前和紧接之后、CDP 页面绑定后、文档与 invoke 桥就绪后、连接完成时、场景结束；日志与 `result.json.foregroundSamples` 留存每次 PID/HWND/标题和时间。
- 仅当采样到的前台 PID 等于本次编辑器 PID 时，`stolen=true`；若读不到有效样本，`ok=false`，真实链同样失败（不把不可读当通过）。`result.json.foregroundGuard` 是汇总。用户自己切到别的程序不会触发。
- **这不是“禁止用户切换窗口”**，也不控制任何窗口。若隐藏 WebView2 实际仍会把自己带到前台，守卫会让运行失败；应修复启动方式或报告风险，不能删守卫或改成假数据后称通过。若环境读不到前台 PID，需要主线程在真实桌面确认原因。

## 3. 隔离构建、进程归属与清理

- 构建由 `quiet-build.mjs` 生成验收配置：Tauri CLI `build --debug --no-bundle --config <生成的配置>`；`appDirectoriesOverride` 把应用目录固定到 `src-tauri/target/quiet-accept/appdata`，标识符 `com.phoenix.drx.quietaccept`。Cargo 产物在 `.../quiet-accept/cargo-target`，清单 `.../quiet-accept/build.json` 记二进制 SHA-256、配置哈希与端口。
- **wry 0.57 不合并 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`**：只要有 `additional_browser_args` 就用配置值。因此回环 CDP 端口参数 `9477` 与后台节流相关参数写进验收配置 `app.windows[0].additionalBrowserArgs`，随二进制编译；只设运行时环境变量不够。验收标识符与数据目录隔离，不复用正常用户配置。
- 不设置绝对 `dataDirectory`；WebView2 数据落在覆盖后的 appdata，并另设子进程 `WEBVIEW2_USER_DATA_FOLDER`，重定向子进程的 `TEMP/TMP/APPDATA/LOCALAPPDATA/ROAMING/XDG_*` 等，不改系统/用户环境变量或真实产品存档。
- `single-instance.lock` 让构建/运行互斥；锁在持锁进程退出后可判定为陈旧并恢复。`ownership.json` 记录本次启动的 PID 树。每次 `run` 只启动本模式一组资源：`editor-real` 一个编辑器（WebView2 子进程系统派生）；`renderer-mock` 一个 Vite + 一组无头 Edge。场景串行复用同一页面。`try/finally` 先走正常关停（真实 `app_quit` / CDP `Browser.close`），再按记录的 PID 回收仍存活的自有进程，并写 `cleanupRecords`。工具不会按名字杀其他开发进程，也不复用旧 PID。
- `--fresh-data` 只在**拿到运行锁之后**清本工具专用目录：`appdata`（包括上次夹具副本）、`webview2`、`tmp`、`env`、`roaming`、`local`、`edge-profile`；不清 `cargo-target`、`fixture`、旧证据或其他产品目录。

## 4. 确定性隔离夹具（`--fixture` / `--seed-config`）

真实后端多页面验收需要先有能加载的隔离运行时和档。工具现在支持在持锁、`--fresh-data` 完成清场后，按**明确给定的清单**从只读源复制到 `appdata/semantics/SPT_Runtime`，并生成指向副本的配置。不会枚举或修改用户的真实存档，不猜真实路径。

```json
{
  "schema": "phx.quiet-fixture.v1",
  "name": "某页面的隔离验收夹具",
  "description": "仅此批用例使用；源来自已脱敏/合成的隔离样本",
  "sourceRoot": "src-tauri/target/quiet-accept/fixture",
  "copies": [
    { "from": "SPT_Runtime", "to": "SPT_Runtime" }
  ],
  "config": {
    "splashSeen": true,
    "onboarded": true,
    "currentProfile": "替换为副本 user/profiles 中真实存在的档案 id"
  },
  "settings": {}
}
```

- `schema`、`name`、`sourceRoot`、非空 `copies` 必填；只接受 `phx.quiet-fixture.v1`。`sourceRoot` 给绝对路径，或相对**仓库根**的路径（例如上面的 `src-tauri/target/quiet-accept/fixture`，不是相对清单文件目录）。条目 `from` 是 `sourceRoot` 下相对路径，`to` 只能是 `SPT_Runtime` 或 `SPT_Runtime/...`。禁止绝对路径、`..`、盘符、ADS 冒号、设备路径、符号链接/联接转出源或经暂存目录逃逸。
- **源位置白名单（工具强制）**：清单本身必须位于仓库 `tools/accept` 或本工具运行目录。`sourceRoot` 还用 `realpath` 校验：只允许 `tools/accept/fixtures/**`，或 `src-tauri/target/quiet-accept` 一级的 `fixture*/fixtures*/seed*/baseline*` 子目录（已存在的生成夹具 `.../quiet-accept/fixture` 属于此列）。也拒绝把运行目录 `appdata/webview2/tmp/...` 自身当源/清单。不要把真实用户目录、游戏安装目录或凭据目录填成源；要先用独立脱敏/合成样本准备明确夹具目录。复制仅读取源。
- 只复制清单列出的普通文件与空目录，**不执行源内任何程序**。流式复制并逐文件 SHA-256；`evidenceDir/fixture-files.jsonl` 记录目标路径、大小、哈希，`result.json.fixture` 留摘要、目标绝对根与 `treeSha256`。同名目标已存在（非 `--fresh-data` 不可能进入此步）会拒绝覆盖。任何源校验/复制/写入失败都会回收本次刚创建的部分副本与配置，错误进 `result.json`。
- 暂存目标固定为 `.../quiet-accept/appdata/semantics/SPT_Runtime`，不会写到源。如果复制条目未带 `SPT.Server.exe`，工具在目标写一个**零字节合成标记**并在摘要记为 `syntheticSptServerMarker: true`，只为满足 `server.rs` 的目录校验；它不是可运行服务器，工具不启动它。复制内容仍须含 `user/profiles` 下非空档案 JSON，以及含文件的 `SPT_Data/database`；`config.currentProfile` 若给出，必须是复制后档案目录中存在的 `*.json` id。
- 写入的 `.../appdata/config.json` 遵循产品现有结构：`servers:[{id,path}]` 指向该副本，`currentServerId` 按 `server.rs` 同一算法由路径派生（SHA-1 前 12 位十六进制），并带 `splashSeen`、`onboarded`（默认 `true`，可由清单覆盖）。`currentProfile` 存在时写 `state.json` 的 `{current:{serverId: profileId}}`。`settings` 若提供必须为对象，原样写 `settings.json`（键名按真实 Rust 的 camelCase，例如见 `src-tauri/src/settings.rs`）；省略则不写。此入口不伪造备份、事务账本或任意产品状态。
- `--fresh-data` 必须搭配 `--fixture`，仅支持 `editor-real`。这样每次都是新建的专用副本，页面里的写入只会落在 `appdata/semantics/SPT_Runtime`；证据里可对照 `fixture-files.jsonl` 前后哈希确认副本变化。**工具只隔离数据和进程，不会限制 spec 主动调用任意命令去改其他路径**；spec 作者仍须只用真实页面向当前隔离副本操作，不要把真实档案路径填进命令参数。需要真实 SPT HTTP 服务的页面不能靠零字节标记通过，本工具不启动 SPT 服务器。
- `--seed-config <manifest.json>` 是 `--fixture` 的别名（两者不能同时给）。`fixture-files.jsonl` 是命名路径/哈希清单，不是产品配置。

```powershell
# 仅 editor-real；持锁→fresh-data→暂存清单→启动一个隐藏编辑器→跑完整批
node tools/accept/quiet-accept.mjs run --mode editor-real --fresh-data `
  --fixture tools/accept/<批次夹具>.json `
  --spec tools/accept/<真实批次>.spec.mjs `
  --out src-tauri/target/quiet-accept/evidence/<批次名>
```

## 5. 命令与证据

在仓库根 `E:\WorldModelGeneraor\Phoenix-DRX`，主线程集中执行：

```powershell
# 只编译验收二进制，不启动编辑器。首次可能较久；正常批次复用，不需每场景 build。
node tools/accept/quiet-accept.mjs build

# 真实原版页面 + 真实 Rust 后端 + 确定性副本，一个 spec 跑一批，只启一个编辑器。
node tools/accept/quiet-accept.mjs run --mode editor-real --fresh-data `
  --fixture tools/accept/<批次夹具>.json --spec tools/accept/<真实批次>.spec.mjs `
  --out src-tauri/target/quiet-accept/evidence/<批次名>

# 前端渲染器专用（可选；不是真实后端证据）。显式 mock。
node tools/accept/quiet-accept.mjs run --mode renderer-mock --spec tools/accept/quiet-example.spec.mjs `
  --cdp-port 9477 --vite-port 1477 --fresh-data

node tools/accept/quiet-accept.mjs --help
```

- 退出码：`0` 场景、取证、隔离检查、前台守卫与清理全通过；`1` 场景/取证/守卫/清理失败（仍写 `result.json`，可能有部分证据）；`2` 用法、spec 加载或执行前检查失败（尚未启动编辑器）。未捕获渲染器异常等按工具现有分类记录，场景断言应显式 `ctx.check` 或抛错，不能拿进程退出码代替。
- `--route /xxx` / spec `route` 只允许应用内相对路由。省略则等后端初始页。SPA 深链是否回退取决于打包产物，先用 `real-smoke5` 已证的初始页，再通过页面真实导航。
- `--timeout <毫秒>` 覆盖场景超时；`--edge <msedge.exe>` 仅影响 `renderer-mock`。`quiet-example.spec.mjs` 是未运行的占位模板，不是产品验收用例；其 mock 名称不对应真实 IPC。
- `run` 的 `--out` 若已存在非空目录，工具拒绝写入以保护旧证据。`result.json` 包含 `mode`、`backend`、`boundaries`、`evidenceDir`、`spec`、`environment`（初始探针、页面运行时探针、编辑器日志等）、`mockCalls`（仅 mock）、`fixture`（若用）、`foregroundSamples/foregroundGuard`、`cleanupRecords`、`errors` 与场景返回值。`run.log` 记事件时间线，`ownership.json` 记启动归属。

## 6. Spec 契约（一个 spec 跑一批）

```js
// 建议放在 tools/accept/，不要以 quiet- 开头，避免与工具源码混淆。
export default {
  name: '批次名',
  backend: 'editor-real', // 或 renderer-mock；--mode 冲突会报错；真实链禁止 mock 字段
  route: '/',            // 可选
  timeoutMs: 180000,     // 可选
  async run(ctx) {
    // 1) 从后端初始页或真实点击进入原版页面；用真实选择器
    // 2) 同一批串行做按钮/拖拽/输入，每步 ctx.screenshot / ctx.snapshot 留证
    // 3) 返回 JSON 可序列化摘要；失败用 ctx.check 或 throw
    return { cases: [] }
  }
}
```

- 不要在 spec 里再启动编辑器、Edge、Vite 或另发 quit；工具只回收自己记录的进程。单个真实实例应尽量跑完同批可以共享同一隔离副本的场景；写操作注意场景间状态依赖，必要时拆成批次末的多次单实例运行，而不是并行多窗口。
- `ctx.check(cond,msg)`、`ctx.sleep`、`ctx.href`、`ctx.viewport`、`ctx.evaluate(expression,{timeoutMs?})`、`ctx.waitFor(expression,{timeoutMs?,intervalMs?,description?})`、`ctx.navigate('/内部路由')`。`evaluate` 返回 JSON 化结果，直接用于真实页面/后端函数级测试时，应断言真实返回值与隔离副本变化。
- 证据：`await ctx.screenshot(name)` 写 `<name>.png`（返回 `sha256/bytes`，校验 PNG 签名）；`await ctx.snapshot(name,value)` 写 `<name>.json`。名称限 `[A-Za-z0-9._-]`、≤80 字符且不重复。页面 `console`、`exceptions`、日志、`result.json`、`ownership.json` 自动留存。截图非空不等于页面功能已通过，仍要看具体内容与断言。
- 输入助手全走 CDP 渲染器输入：`ctx.center/click/doubleClick/clickAt/mouseMove/typeInto/dragSelectors/dragPoints/pressKey/typeText/wheelAt`。拖拽发 `mousePressed → mouseMoved…(保持 buttons) → mouseReleased`，适配 Pointer Events/Svelte 自绘拖拽；`html5DragPoints` 仅用于明确使用 HTML5 DragEvent 的组件，语义不能混写。失败补发 mouseReleased。`typeText` 用 `Input.insertText`，可输入中文但不证明真实输入法候选/合成。没有 OS 键鼠、窗口控制、切桌面 API；`ctx.page.send('Input.*')` / `evaluate` 是底层逃生口，应明确说明用途。
- `renderer-mock` 的 `mock` 为 `{[IPC命令名]: JSON值 | 函数}`。函数源码被序列化进页面，须自包含，签名 `(args,{state,cmd}) => 返回值或 Promise`；`state` 可模拟跨调用。只近似 `invoke`、事件 listen/unlisten/emit、`transformCallback`；不模拟真实文件、窗口、拖拽文件或插件内部。每笔调用进 `result.json.mockCalls`。mock 数据应来自真实 Rust 输出，不能手造字段。

## 7. 已实测边界与下次集成需看的地方

1. **已实测**（主线程）：当前桌面 `SW_HIDE` + 验收 overlay `visible=false/focus=false` + `additionalBrowserArgs` 能让 WebView2 启动，真实 Tauri invoke/Rust 回到原版 server-select，初始截图有效（`real-smoke5`）。旧非活动桌面 `0xC0000142` 不再支持。
2. **仍须主线程在集成时实测**：`--fixture` 首次真实运行是否被 `server.rs` 接受并指向新副本、首次与后续页面加载是否正常，以及写操作是否仅改变副本并有写前备份。子代理未在构建/运行占用期间复跑真实实例。
3. **隐藏窗口的语义风险**：`document.visibilityState` 可能是 `hidden`，持续动画、滚动绘制、`Page.captureScreenshot` 在后续复杂页面是否稳定，以及隐藏窗口是否影响布局/焦点，初始 spinner 截图不能完全证明。检查 `result.json.environment.runtimeProbe`、后续截图与前台样本；不要用反复弹多窗口来补证据。已编译的后台节流参数是缓解，不是“所有动画已验证”。
4. 前台守卫若报 `ForegroundGuard` / `ForegroundGuardUnavailable`，先解决启动激活/只读采样问题；不能通过关闭守卫、回到非活动桌面或用 OS 键鼠抢回焦点来绕过。`auth.restore`、tray、updater 被验收环境门控跳过；这些路径的成功不能由本工具证明。真实后端值/写盘仍须真实 Rust 输出对照。
5. 编辑器若 `tray/update-window` 等仍出现，工具只接受唯一主页面（`tauri.localhost` 非 tray/update-window），多于一个主动失败防错绑；不要按模糊端口或任意第一个 page 绑定。若 `app_quit` 不能及时退出，工具按记录的 PID 清理并如实记结果。首次 debug 构建可能数分钟，debug 二进制不代表发行性能。
6. **不能证明**：游戏端实际识别、真实 SPT 服务器进程、发行安装包/正常 dev 启动、真实登录态与更新、完整视觉动效在可见窗口的体验。零字节 `SPT.Server.exe` 标记只是路径校验占位。`renderer-mock` 只证明其显式 mock 覆盖的渲染器行为。

静态检查（不启动 UI；先确保没有主线程构建/运行占锁）：

```powershell
Get-ChildItem tools/accept/quiet-*.mjs | ForEach-Object { node --check $_.FullName; if ($LASTEXITCODE) { exit $LASTEXITCODE } }
node tools/accept/quiet-accept.mjs --help
$e=$null; [System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path tools/accept/quiet-launch.ps1),[ref]$null,[ref]$e) | Out-Null; if($e.Count){$e; exit 1}
```
