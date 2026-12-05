<#
.SYNOPSIS
  Windows 10/11 一键构建 Otoha 音羽输入法 (over Rime + Weasel) 安装包（不含模型权重）。

.DESCRIPTION
  适用于本机 Windows 10/11 虚拟机或 GitHub Actions windows-latest 环境：
  1. 隔离编译 otoha-runtime.exe、otoha-studio.exe 与 otoha-launch.exe（不注入更新地址/公钥），再单独向 otohactl.exe 注入更新服务地址与双 OpenPGP 公钥编译；
  2. 下载并校验微软官方 ONNX Runtime 1.24.4 win-x64（onnxruntime.dll + MIT LICENSE）；
  3. 归集全部 Rust 二进制与卸载脚本至安装暂存目录；
  4. 调用 build-weasel-otoha.ps1 编译独立零冲突定制版 Rime + Weasel 0.17.4；
  5. 汇总全部开源许可证，调用 Inno Setup 6 (ISCC.exe) 打出
     packaging/dist/Otoha-Setup-<Version>-x64.exe 及 SHA256SUMS.txt。
     （注：自 0.4.0 起采用 OMP v1.0 自包含模型包，经典词库随 `.omp` 模型包一体分发，安装程序不再携带独立词库。）

  许可证：GPL-3.0-or-later
#>

[CmdletBinding()]
param(
  [string]$Version = "0.4.2-rc.1",
  [string]$BoostRoot = "",
  [string]$WeaselStageDir = "",
  [string]$PrebuiltBinDir = "",
  [string]$LocalOmpPath = "",
  [switch]$SkipWeaselBuild,
  [switch]$UseXmake
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..")).Path
$WorkDir = Join-Path $ScriptDir "work"
$StageDir = Join-Path $WorkDir "installer-stage"
$DistDir = Join-Path $RepoRoot "packaging\dist"

if (Test-Path $StageDir) {
  Remove-Item -Recurse -Force $StageDir
}
New-Item -ItemType Directory -Force -Path $WorkDir, $StageDir, $DistDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "bin"), (Join-Path $StageDir "weasel"), (Join-Path $StageDir "models"), (Join-Path $StageDir "licenses") | Out-Null

# 1 & 3. 编译或复用预构建 otoha-runtime.exe、otohactl.exe、otoha-launch.exe 与 otoha-studio.exe
$HasPrebuiltRust = (
  -not [string]::IsNullOrWhiteSpace($PrebuiltBinDir) -and
  (Test-Path (Join-Path $PrebuiltBinDir "otoha-runtime.exe")) -and
  (Test-Path (Join-Path $PrebuiltBinDir "otohactl.exe")) -and
  (Test-Path (Join-Path $PrebuiltBinDir "otoha-launch.exe")) -and
  (Test-Path (Join-Path $PrebuiltBinDir "otoha-studio.exe"))
)
if ($HasPrebuiltRust) {
  Write-Host "==> [1/5] 复用预构建 Rust 二进制（runtime / otohactl / launch / studio）：$PrebuiltBinDir"
  Copy-Item -Force (Join-Path $PrebuiltBinDir "otoha-runtime.exe") (Join-Path $StageDir "bin\otoha-runtime.exe")
  Copy-Item -Force (Join-Path $PrebuiltBinDir "otohactl.exe") (Join-Path $StageDir "bin\otohactl.exe")
  Copy-Item -Force (Join-Path $PrebuiltBinDir "otoha-launch.exe") (Join-Path $StageDir "bin\otoha-launch.exe")
  Copy-Item -Force (Join-Path $PrebuiltBinDir "otoha-studio.exe") (Join-Path $StageDir "bin\otoha-studio.exe")
  $PrebuiltWv2 = Join-Path $PrebuiltBinDir "WebView2Loader.dll"
  if (Test-Path $PrebuiltWv2) {
    Copy-Item -Force $PrebuiltWv2 (Join-Path $StageDir "bin\WebView2Loader.dll")
  }
} else {
  Write-Host "==> [1/5] 构建 Otoha Studio Vue 前端并编译 Rust 运行时、控制面与图形面板..."
  Push-Location (Join-Path $RepoRoot "apps\studio")
  try {
    & pnpm install --frozen-lockfile
    if ($LASTEXITCODE -ne 0) { throw "pnpm install 失败" }
    & pnpm build
    if ($LASTEXITCODE -ne 0) { throw "pnpm build 失败" }
  } finally {
    Pop-Location
  }
  $SavedUrl = $env:OTOHA_UPDATE_BASE_URL
  $SavedPub = $env:OTOHA_UPDATE_PUBKEYS_JSON
  $SavedPgp = $env:OTOHA_UPDATE_PGP_KEYS_JSON
  try {
    # 先清空更新环境变量，确保零网络/零公钥隔离边界严格成立
    Remove-Item Env:OTOHA_UPDATE_BASE_URL -ErrorAction SilentlyContinue
    Remove-Item Env:OTOHA_UPDATE_PUBKEYS_JSON -ErrorAction SilentlyContinue
    Remove-Item Env:OTOHA_UPDATE_PGP_KEYS_JSON -ErrorAction SilentlyContinue

    & cargo build --release --locked -p otoha-runtime -p otoha-studio --manifest-path (Join-Path $RepoRoot "Cargo.toml")
    if ($LASTEXITCODE -ne 0) { throw "编译 otoha-runtime / otoha-studio 失败" }
    & cargo build --release --locked -p otoha-ctl --bin otoha-launch --manifest-path (Join-Path $RepoRoot "Cargo.toml")
    if ($LASTEXITCODE -ne 0) { throw "编译 otoha-launch 失败" }

    # 仅在编译 otohactl.exe 时注入更新服务地址与受信任 OpenPGP 公钥环
    $KeysJsonPath = Join-Path $RepoRoot "packaging\otoha-release-keys.json"
    if ([string]::IsNullOrWhiteSpace($SavedUrl)) {
      $env:OTOHA_UPDATE_BASE_URL = "https://otoha-api.xyber-nova.space"
    } else {
      $env:OTOHA_UPDATE_BASE_URL = $SavedUrl.Trim().TrimEnd('/')
    }
    if (-not [string]::IsNullOrWhiteSpace($SavedPub)) {
      $env:OTOHA_UPDATE_PUBKEYS_JSON = $SavedPub
    }
    if (-not [string]::IsNullOrWhiteSpace($SavedPgp)) {
      $env:OTOHA_UPDATE_PGP_KEYS_JSON = $SavedPgp
    } elseif (Test-Path $KeysJsonPath) {
      $env:OTOHA_UPDATE_PGP_KEYS_JSON = (Get-Content -Raw -Encoding UTF8 $KeysJsonPath)
    }
    & cargo build --release --locked -p otoha-ctl --bin otohactl --manifest-path (Join-Path $RepoRoot "Cargo.toml")
    if ($LASTEXITCODE -ne 0) { throw "编译 otohactl 失败" }
  } finally {
    if ($null -eq $SavedUrl) { Remove-Item Env:OTOHA_UPDATE_BASE_URL -ErrorAction SilentlyContinue } else { $env:OTOHA_UPDATE_BASE_URL = $SavedUrl }
    if ($null -eq $SavedPub) { Remove-Item Env:OTOHA_UPDATE_PUBKEYS_JSON -ErrorAction SilentlyContinue } else { $env:OTOHA_UPDATE_PUBKEYS_JSON = $SavedPub }
    if ($null -eq $SavedPgp) { Remove-Item Env:OTOHA_UPDATE_PGP_KEYS_JSON -ErrorAction SilentlyContinue } else { $env:OTOHA_UPDATE_PGP_KEYS_JSON = $SavedPgp }
  }
  Copy-Item -Force (Join-Path $RepoRoot "target\release\otoha-runtime.exe") (Join-Path $StageDir "bin\otoha-runtime.exe")
  Copy-Item -Force (Join-Path $RepoRoot "target\release\otohactl.exe") (Join-Path $StageDir "bin\otohactl.exe")
  Copy-Item -Force (Join-Path $RepoRoot "target\release\otoha-launch.exe") (Join-Path $StageDir "bin\otoha-launch.exe")
  Copy-Item -Force (Join-Path $RepoRoot "target\release\otoha-studio.exe") (Join-Path $StageDir "bin\otoha-studio.exe")
  $BuiltWv2 = Join-Path $RepoRoot "target\release\WebView2Loader.dll"
  if (Test-Path $BuiltWv2) {
    Copy-Item -Force $BuiltWv2 (Join-Path $StageDir "bin\WebView2Loader.dll")
  }
}

$UninstallPs1 = Join-Path $ScriptDir "uninstall.ps1"
if (Test-Path $UninstallPs1) {
  Copy-Item -Force $UninstallPs1 (Join-Path $StageDir "bin\uninstall.ps1")
}

# 2. 获取微软官方 ONNX Runtime 1.24.4 win-x64 动态库与 MIT 许可证（通过 NuGet 官方源，避免 GitHub 仓库下线 404）
Write-Host "==> [2/5] 准备 ONNX Runtime 1.24.4 (win-x64)..."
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

# 2.5. 归集微软 Visual C++ 2015-2022 应用本地运行库（onnxruntime.dll 在干净 Windows 10/11 上的必需依赖）
$VcCrtDlls = @("vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll")
$VcSearchDirs = @()
if (-not [string]::IsNullOrWhiteSpace($PrebuiltBinDir)) {
  $VcSearchDirs += $PrebuiltBinDir
}
$VcRedistGlob = Get-ChildItem -Path "C:\Program Files\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" -Directory -ErrorAction SilentlyContinue | Sort-Object FullName -Descending
foreach ($d in $VcRedistGlob) {
  $VcSearchDirs += $d.FullName
}
$VcSearchDirs += (Join-Path $env:SystemRoot "System32")
foreach ($dllName in $VcCrtDlls) {
  $foundDll = $null
  foreach ($dir in $VcSearchDirs) {
    $cand = Join-Path $dir $dllName
    if (Test-Path $cand) {
      $foundDll = $cand
      break
    }
  }
  if (-not $foundDll) {
    throw "未找到 onnxruntime.dll 所需的 Visual C++ 运行库 $dllName（已搜索：$($VcSearchDirs -join '; ')）"
  }
  Copy-Item -Force $foundDll (Join-Path $StageDir "bin\$dllName")
}

Write-Host "==> [3/5] Rust 运行时、控制面 otohactl / otoha-launch 与 Otoha Studio 二进制已归集完毕"

# 4. 编译或复用独立零冲突版 Rime + Weasel 0.17.4
Write-Host "==> [4/5] 准备独立零冲突定制版 Rime + Weasel..."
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

# 4.5. 读取 packaging/default-model.json，校验 SHA-256 并使用内置 otoha-runtime.exe unpack-omp 预解包基础模型
$ModelManifestPath = Join-Path $RepoRoot "packaging\default-model.json"
if (-not (Test-Path $ModelManifestPath)) {
  throw "缺少默认基础模型清单：$ModelManifestPath"
}
$DefaultModel = Get-Content -Raw -Encoding UTF8 $ModelManifestPath | ConvertFrom-Json
$ModelId = [string]$DefaultModel.model_id
$ModelFile = [string]$DefaultModel.omp_filename
$ModelUrl = [string]$DefaultModel.download_url
$ModelSha = ([string]$DefaultModel.sha256).ToLowerInvariant()
Write-Host "==> [4.5/5] 准备默认自包含基础模型 $ModelId ..."

$OmpCacheDir = Join-Path $WorkDir "deps\models"
New-Item -ItemType Directory -Force -Path $OmpCacheDir | Out-Null
if (-not [string]::IsNullOrWhiteSpace($LocalOmpPath)) {
  if (-not (Test-Path $LocalOmpPath)) { throw "指定的 LocalOmpPath 不存在：$LocalOmpPath" }
  $OmpPath = $LocalOmpPath
} else {
  $OmpPath = Join-Path $OmpCacheDir $ModelFile
  if (-not (Test-Path $OmpPath)) {
    Write-Host "  正在下载默认基础模型包 $ModelUrl ..."
    $TmpOmp = "$OmpPath.part"
    Invoke-WebRequest -Uri $ModelUrl -OutFile $TmpOmp
    Move-Item -Force $TmpOmp $OmpPath
  }
}
$ActualOmpSha = (Get-FileHash -Algorithm SHA256 -Path $OmpPath).Hash.ToLowerInvariant()
if ($ActualOmpSha -ne $ModelSha) {
  throw "默认基础模型 SHA-256 校验失败（预期 $ModelSha，实际 $ActualOmpSha）：$OmpPath"
}
$StagedModelDir = Join-Path $StageDir "models\$ModelId"
& (Join-Path $StageDir "bin\otoha-runtime.exe") unpack-omp $OmpPath $StagedModelDir
if ($LASTEXITCODE -ne 0) {
  throw "使用 otoha-runtime.exe unpack-omp 预解包基础模型失败（退出码 $LASTEXITCODE）"
}

# 5. 调用 Inno Setup 6 生成自包含安装包
Write-Host "==> [5/5] 调用 Inno Setup 6 生成自包含安装包..."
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
& $Iscc "/DMyAppVersion=$Version" "/DDefaultModelId=$ModelId" "/DStageDir=$StageDir" "/DOutputDir=$DistDir" $IssPath
if ($LASTEXITCODE -ne 0) { throw "ISCC 打包失败（退出码 $LASTEXITCODE）" }

$SetupExe = Join-Path $DistDir "Otoha-Setup-$Version-x64.exe"
$Hash = (Get-FileHash -Algorithm SHA256 -Path $SetupExe).Hash.ToLowerInvariant()
Set-Content -Path (Join-Path $DistDir "Otoha-Setup-$Version-x64.sha256") -Value "$Hash  Otoha-Setup-$Version-x64.exe" -Encoding ASCII

Write-Host ""
Write-Host "构建成功：$SetupExe"
Write-Host "SHA-256 : $Hash"
