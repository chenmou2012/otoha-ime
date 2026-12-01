<#
.SYNOPSIS
  Windows 10/11 一键构建 Otoha 音羽输入法 (over Rime + Weasel) 安装包（不含模型权重）。

.DESCRIPTION
  适用于本机 Windows 10/11 虚拟机或 GitHub Actions windows-latest 环境：
  1. 编译 otoha-runtime.exe（Rust Release）；
  2. 下载并校验微软官方 ONNX Runtime 1.24.4 win-x64（onnxruntime.dll + MIT LICENSE）；
  3. 编译 otoha-studio.exe（Vue 3 + Tauri 2）；
  4. 调用 build-weasel-otoha.ps1 编译独立零冲突定制版 Rime + Weasel 0.17.4；
  5. 汇总 OLEX v1 词库与全部开源许可证，调用 Inno Setup 6 (ISCC.exe) 打出
     ime/packaging/dist/Otoha-Setup-<Version>-x64.exe 及 SHA256SUMS.txt。

  许可证：GPL-3.0-or-later
#>

[CmdletBinding()]
param(
  [string]$Version = "0.3.0",
  [string]$LexiconPath = "",
  [string]$BoostRoot = "",
  [string]$WeaselStageDir = "",
  [string]$PrebuiltBinDir = "",
  [switch]$SkipWeaselBuild,
  [switch]$UseXmake
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..\..")).Path
$WorkDir = Join-Path $ScriptDir "work"
$StageDir = Join-Path $WorkDir "installer-stage"
$DistDir = Join-Path $RepoRoot "ime\packaging\dist"

New-Item -ItemType Directory -Force -Path $WorkDir, $StageDir, $DistDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "bin"), (Join-Path $StageDir "share"), (Join-Path $StageDir "weasel"), (Join-Path $StageDir "licenses") | Out-Null

# 1. 编译或复用预构建 otoha-runtime.exe
if (-not [string]::IsNullOrWhiteSpace($PrebuiltBinDir) -and (Test-Path (Join-Path $PrebuiltBinDir "otoha-runtime.exe"))) {
  Write-Host "==> [1/6] 复用预构建 otoha-runtime.exe：$PrebuiltBinDir"
  Copy-Item -Force (Join-Path $PrebuiltBinDir "otoha-runtime.exe") (Join-Path $StageDir "bin\otoha-runtime.exe")
} else {
  Write-Host "==> [1/6] 编译 otoha-runtime.exe..."
  & cargo build --release --locked --bin otoha-runtime --manifest-path (Join-Path $RepoRoot "ime\runtime\Cargo.toml")
  if ($LASTEXITCODE -ne 0) { throw "编译 otoha-runtime.exe 失败" }
  Copy-Item -Force (Join-Path $RepoRoot "ime\runtime\target\release\otoha-runtime.exe") (Join-Path $StageDir "bin\otoha-runtime.exe")
}

# 2. 获取微软官方 ONNX Runtime 1.24.4 win-x64 动态库与 MIT 许可证（通过 NuGet 官方源，避免 GitHub 仓库下线 404）
Write-Host "==> [2/6] 准备 ONNX Runtime 1.24.4 (win-x64)..."
if (-not [string]::IsNullOrWhiteSpace($PrebuiltBinDir) -and (Test-Path (Join-Path $PrebuiltBinDir "onnxruntime.dll"))) {
  Copy-Item -Force (Join-Path $PrebuiltBinDir "onnxruntime.dll") (Join-Path $StageDir "bin\onnxruntime.dll")
  $PrebuiltOrtLic = Join-Path $PrebuiltBinDir "licenses\LICENSE-ONNXRUNTIME-MIT.txt"
  if (Test-Path $PrebuiltOrtLic) {
    Copy-Item -Force $PrebuiltOrtLic (Join-Path $StageDir "licenses\LICENSE-ONNXRUNTIME-MIT.txt")
  }
} else {
  $OrtVer = "1.24.4"
  $OrtCache = Join-Path $WorkDir "deps\onnxruntime-win-x64-$OrtVer"
  $OrtNupkg = Join-Path $WorkDir "deps\microsoft.ml.onnxruntime.$OrtVer.zip"
  if (-not (Test-Path (Join-Path $OrtCache "onnxruntime.dll"))) {
    New-Item -ItemType Directory -Force -Path $OrtCache | Out-Null
    $OrtUrl = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$OrtVer/microsoft.ml.onnxruntime.$OrtVer.nupkg"
    Write-Host "  从微软 NuGet 官方源下载 $OrtUrl..."
    Invoke-WebRequest -Uri $OrtUrl -OutFile $OrtNupkg
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($OrtNupkg)
    try {
      $dllEntry = $zip.GetEntry("runtimes/win-x64/native/onnxruntime.dll")
      if (-not $dllEntry) { throw "NuGet 包内未找到 runtimes/win-x64/native/onnxruntime.dll" }
      [System.IO.Compression.ZipFileExtensions]::ExtractToFile($dllEntry, (Join-Path $OrtCache "onnxruntime.dll"), $true)
      $licEntry = $zip.GetEntry("LICENSE")
      if (-not $licEntry) { $licEntry = $zip.GetEntry("LICENSE.txt") }
      if ($licEntry) {
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($licEntry, (Join-Path $OrtCache "LICENSE"), $true)
      }
    } finally {
      $zip.Dispose()
    }
  }
  Copy-Item -Force (Join-Path $OrtCache "onnxruntime.dll") (Join-Path $StageDir "bin\onnxruntime.dll")
  if (Test-Path (Join-Path $OrtCache "LICENSE")) {
    Copy-Item -Force (Join-Path $OrtCache "LICENSE") (Join-Path $StageDir "licenses\LICENSE-ONNXRUNTIME-MIT.txt")
  }
}

# 3. 编译或复用预构建 Otoha Studio（Vue 3 + Tauri 2）
if (-not [string]::IsNullOrWhiteSpace($PrebuiltBinDir) -and (Test-Path (Join-Path $PrebuiltBinDir "otoha-studio.exe"))) {
  Write-Host "==> [3/6] 复用预构建 otoha-studio.exe：$PrebuiltBinDir"
  Copy-Item -Force (Join-Path $PrebuiltBinDir "otoha-studio.exe") (Join-Path $StageDir "bin\otoha-studio.exe")
  $PrebuiltWv2 = Join-Path $PrebuiltBinDir "WebView2Loader.dll"
  if (Test-Path $PrebuiltWv2) {
    Copy-Item -Force $PrebuiltWv2 (Join-Path $StageDir "bin\WebView2Loader.dll")
  }
} else {
  Write-Host "==> [3/6] 编译 Otoha Studio (Vue 3 + Tauri 2)..."
  Push-Location (Join-Path $RepoRoot "ime\studio")
  try {
    & pnpm install --frozen-lockfile
    if ($LASTEXITCODE -ne 0) { throw "pnpm install 失败" }
    & pnpm build
    if ($LASTEXITCODE -ne 0) { throw "pnpm build 失败" }
  } finally {
    Pop-Location
  }
  & cargo build --release --locked --features custom-protocol --manifest-path (Join-Path $RepoRoot "ime\studio\src-tauri\Cargo.toml")
  if ($LASTEXITCODE -ne 0) { throw "编译 otoha-studio.exe 失败" }
  Copy-Item -Force (Join-Path $RepoRoot "ime\studio\src-tauri\target\release\otoha-studio.exe") (Join-Path $StageDir "bin\otoha-studio.exe")
  $BuiltWv2 = Join-Path $RepoRoot "ime\studio\src-tauri\target\release\WebView2Loader.dll"
  if (Test-Path $BuiltWv2) {
    Copy-Item -Force $BuiltWv2 (Join-Path $StageDir "bin\WebView2Loader.dll")
  }
}

# 4. 定位 OLEX v1 常驻二进制词库
Write-Host "==> [4/6] 准备 OLEX v1 词库 otoha-lexicon.bin..."
if ([string]::IsNullOrWhiteSpace($LexiconPath)) {
  $lexCands = @()
  if (-not [string]::IsNullOrWhiteSpace($PrebuiltBinDir)) {
    $lexCands += (Join-Path $PrebuiltBinDir "otoha-lexicon.bin")
  }
  $lexCands += @(
    (Join-Path $DistDir "otoha-lexicon-v$Version.bin"),
    (Join-Path $DistDir "otoha-lexicon.bin"),
    (Join-Path $env:LOCALAPPDATA "Otoha\otoha-lexicon.bin")
  )
  foreach ($cand in $lexCands) {
    if (Test-Path $cand) {
      $LexiconPath = $cand
      break
    }
  }
}
if ([string]::IsNullOrWhiteSpace($LexiconPath) -or -not (Test-Path $LexiconPath)) {
  throw "未找到 otoha-lexicon.bin；请通过 -LexiconPath 指定路径或先运行 ime/tools/build_lexicon.py 生成。"
}
Copy-Item -Force $LexiconPath (Join-Path $StageDir "share\otoha-lexicon.bin")

# 5. 编译或复用独立零冲突版 Rime + Weasel 0.17.4
Write-Host "==> [5/6] 准备独立零冲突定制版 Rime + Weasel..."
if ([string]::IsNullOrWhiteSpace($WeaselStageDir)) {
  $WeaselStageDir = Join-Path $WorkDir "weasel-stage"
}
if (-not $SkipWeaselBuild) {
  $weaselParams = @{
    WorkDir = $WorkDir
    OutDir  = $WeaselStageDir
  }
  if (-not [string]::IsNullOrWhiteSpace($BoostRoot)) { $weaselParams["BoostRoot"] = $BoostRoot }
  if ($UseXmake) { $weaselParams["UseXmake"] = $true }
  & (Join-Path $ScriptDir "build-weasel-otoha.ps1") @weaselParams
}
if (-not (Test-Path (Join-Path $WeaselStageDir "otoha_weaselx64.dll"))) {
  throw "Weasel 归集目录缺少 otoha_weaselx64.dll：$WeaselStageDir"
}

Copy-Item -Force -Recurse (Join-Path $WeaselStageDir "*") (Join-Path $StageDir "weasel")
# 将上游许可证移至根目录 licenses/
if (Test-Path (Join-Path $StageDir "weasel\licenses")) {
  Copy-Item -Force (Join-Path $StageDir "weasel\licenses\*") (Join-Path $StageDir "licenses")
  Remove-Item -Recurse -Force (Join-Path $StageDir "weasel\licenses")
}
Copy-Item -Force (Join-Path $RepoRoot "LICENSE") (Join-Path $StageDir "licenses\LICENSE-OTOHA-GPL-3.0.txt")
Copy-Item -Force (Join-Path $RepoRoot "NOTICE") (Join-Path $StageDir "licenses\NOTICE.md")

# 6. 调用 Inno Setup 6 生成一键安装包
Write-Host "==> [6/6] 调用 Inno Setup 6 生成安装包..."
$Iscc = $null
foreach ($cand in @(
  (Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
  (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
  (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe")
)) {
  if ($cand -and (Test-Path $cand)) {
    $Iscc = $cand
    break
  }
}
if (-not $Iscc) {
  throw "未找到 Inno Setup 6 (ISCC.exe)。请先安装 Inno Setup 6（winget install JRSoftware.InnoSetup）。"
}

$IssPath = Join-Path $ScriptDir "otoha-setup.iss"
& $Iscc "/DMyAppVersion=$Version" "/DStageDir=$StageDir" "/DOutputDir=$DistDir" $IssPath
if ($LASTEXITCODE -ne 0) { throw "ISCC 打包失败（退出码 $LASTEXITCODE）" }

$SetupExe = Join-Path $DistDir "Otoha-Setup-$Version-x64.exe"
$Hash = (Get-FileHash -Algorithm SHA256 -Path $SetupExe).Hash.ToLowerInvariant()
Set-Content -Path (Join-Path $DistDir "Otoha-Setup-$Version-x64.sha256") -Value "$Hash  Otoha-Setup-$Version-x64.exe" -Encoding ASCII

Write-Host ""
Write-Host "构建成功：$SetupExe"
Write-Host "SHA-256 : $Hash"
