# 把 docs/wiki/*.md 推到 GitHub Wiki（仓库 65tiankehan/Phoenix-DRX-Code）。
#
# 前置条件：Wiki 至少已经有一页（GitHub 只有在网页上创建第一页之后，才会真的
# 建出 <repo>.wiki.git 这个库）。没有的话本脚本会明确报出来，不是静默失败。
#
# 用法：
#   pwsh -File scripts\push-wiki.ps1
#   pwsh -File scripts\push-wiki.ps1 -Message "wiki：补 FAQ 两条"
#
# 只在临时目录里操作远端库，工作树里除 docs/wiki 之外没有任何副作用。

param(
  [string]$Message = "wiki：同步文档",
  [string]$WorkDir = "$env:TEMP\phx-wiki"
)

$ErrorActionPreference = 'Stop'
$repo = 'https://github.com/65tiankehan/Phoenix-DRX-Code.wiki.git'
$src = Join-Path (Split-Path -Parent $PSScriptRoot) 'docs\wiki'

if (-not (Test-Path $src)) { throw "找不到 $src，请从仓库根目录运行。" }

if (Test-Path $WorkDir) { Remove-Item $WorkDir -Recurse -Force }

Write-Host "克隆 wiki 库…"
# 本机到 github.com 常被重置，按仓库既有经验：HTTP/1.1 + 重试。
$cloned = $false
$out = ''
foreach ($i in 1..5) {
  $out = git -c http.version=HTTP/1.1 clone --quiet $repo $WorkDir 2>&1 | Out-String
  if ($LASTEXITCODE -eq 0) { $cloned = $true; break }
  if ($out -match 'not found') { break }        # 真·不存在，不用再试
  Write-Host "  第 $i 次失败，重试…"
  if (Test-Path $WorkDir) { Remove-Item $WorkDir -Recurse -Force }
  Start-Sleep -Seconds 3
}
if (-not $cloned) {
  Write-Host $out
  Write-Host ""
  if ($out -match 'not found') {
    Write-Host "克隆失败：Wiki 还没有第一页。" -ForegroundColor Yellow
    Write-Host "手动做一次就好：打开 https://github.com/65tiankehan/Phoenix-DRX-Code/wiki" -ForegroundColor Yellow
    Write-Host "→ 点 Create the first page → 标题填 Home，正文随便写一行 → Save Page。" -ForegroundColor Yellow
    Write-Host "然后再跑一次本脚本，它会把这七个页面全部推上去。" -ForegroundColor Yellow
  } else {
    Write-Host "克隆失败：连不上 github.com（本机常态，不是 Wiki 的问题）。" -ForegroundColor Yellow
    Write-Host "等网络好一点再跑一次本脚本即可。" -ForegroundColor Yellow
  }
  exit 2
}

Write-Host "复制页面…"
Get-ChildItem $src -Filter *.md | ForEach-Object {
  Copy-Item $_.FullName (Join-Path $WorkDir $_.Name) -Force
  Write-Host ("  + " + $_.Name)
}

Push-Location $WorkDir
try {
  git add --all
  $staged = git status --porcelain
  if (-not $staged) { Write-Host "没有变化，跳过提交。"; return }

  git -c user.name="$(git -C $PSScriptRoot config user.name)" `
      -c user.email="$(git -C $PSScriptRoot config user.email)" `
      commit --quiet -m $Message
  if ($LASTEXITCODE -ne 0) { throw "提交失败" }

  Write-Host "推送…"
  git push --quiet origin HEAD 2>&1 | Out-String | Write-Host
  if ($LASTEXITCODE -ne 0) { throw "推送失败（网络？先重试一次）" }
  Write-Host "完成：https://github.com/65tiankehan/Phoenix-DRX-Code/wiki" -ForegroundColor Green
} finally {
  Pop-Location
}
