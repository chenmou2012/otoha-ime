<#
.SYNOPSIS
  构建独立零冲突定制版 Rime + Weasel 0.17.4（Otoha 音羽输入法 over Rime + Weasel）。

.DESCRIPTION
  本脚本在 Windows MSVC 环境下：
  1. 拉取固定标签的 rime/weasel 0.17.4 与 librime 子模块源码；
  2. 应用声明式零冲突隔离补丁 weasel-otoha.patch（独立 CLSID/GUID、管道名、注册表根、用户目录与二进制名）；
  3. 将 frontends/windows-weasel/ 与 frontends/common/ 源码注入 librime/plugins/otoha/ 并静态编入 rime.dll；
  4. 编译产出 x86/x64 独立版 otoha_weasel.dll、otoha_weaselx64.dll、OtohaWeaselServer.exe、
     OtohaWeaselDeployer.exe、OtohaWeaselSetup.exe、rime.dll 与独立方案数据目录，
     确保与用户系统已安装的官方小狼毫（Weasel）100% 和平共存。

  许可证：GPL-3.0-or-later（Weasel 上游 GPL-3.0，librime 上游 BSD-3-Clause）
#>

[CmdletBinding()]
param(
  [string]$WorkDir = "",
  [string]$OutDir = "",
  [string]$BoostRoot = "",
  [string]$WeaselTag = "0.17.4",
  [switch]$UseXmake
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..")).Path
if ([string]::IsNullOrWhiteSpace($WorkDir)) {
  $WorkDir = Join-Path $ScriptDir "work"
}
if ([string]::IsNullOrWhiteSpace($OutDir)) {
  $OutDir = Join-Path $WorkDir "weasel-stage"
}

New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# 查找 Visual Studio 开发者环境脚本（优先 VS 2022，兼容 VS 2019）
function Find-VsDevCmd {
  $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
  if (Test-Path $vswhere) {
    $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($installPath) {
      $vcvars = Join-Path $installPath "Common7\Tools\VsDevCmd.bat"
      if (Test-Path $vcvars) { return $vcvars }
    }
  }
  throw "未找到 Visual Studio C++ 构建工具（需安装 Desktop development with C++ 及 ATL/MFC 组件）。"
}

function Invoke-InVsEnv {
  param([string]$WorkingDirectory, [string]$Command)
  $vsDevCmd = Find-VsDevCmd
  # 启用 MSVC 多核并行编译并禁用 MSBuild 后台节点驻留（cmd.exe 中必须使用引号包裹 set "K=V"，防止末尾空格污染变量值）
  $wrapped = "call `"$vsDevCmd`" -arch=x64 -host_arch=x64 && set `"CL=/MP`" && set `"CMAKE_BUILD_PARALLEL_LEVEL=%NUMBER_OF_PROCESSORS%`" && set `"MSBUILDDISABLENODEREUSE=1`" && cd /d `"$WorkingDirectory`" && $Command"
  Write-Host ">>> [MSVC] $Command"
  & cmd.exe /c $wrapped
  if ($LASTEXITCODE -ne 0) {
    throw "MSVC 构建命令执行失败（退出码 $LASTEXITCODE）：$Command"
  }
}

$WeaselDir = Join-Path $WorkDir "weasel"
$PatchFile = Join-Path $ScriptDir "weasel-otoha.patch"
if (-not (Test-Path $PatchFile)) {
  throw "缺少隔离补丁文件：$PatchFile"
}

# 1. 拉取固定版本 rime/weasel 0.17.4（含 librime 子模块）
if (-not (Test-Path (Join-Path $WeaselDir ".git"))) {
  Write-Host "==> 克隆 rime/weasel $WeaselTag..."
  & git clone --depth 1 --branch $WeaselTag https://github.com/rime/weasel.git $WeaselDir
  if ($LASTEXITCODE -ne 0) { throw "克隆 rime/weasel 失败" }
}

Write-Host "==> 还原工作树并应用零冲突补丁 weasel-otoha.patch..."
& git -C $WeaselDir checkout -- .
& git -C $WeaselDir clean -fd -e librime -e deps
& git -C $WeaselDir apply --check $PatchFile
if ($LASTEXITCODE -ne 0) { throw "weasel-otoha.patch 预检失败" }
& git -C $WeaselDir apply $PatchFile
if ($LASTEXITCODE -ne 0) { throw "应用 weasel-otoha.patch 失败" }

# 初始化 librime 子模块（含依赖子模块）
if (-not (Test-Path (Join-Path $WeaselDir "librime\CMakeLists.txt"))) {
  Write-Host "==> 初始化 librime 子模块..."
  & git -C $WeaselDir submodule update --init --recursive librime
  if ($LASTEXITCODE -ne 0) { throw "初始化 librime 子模块失败" }
}

# 2. 编译跨前端共享纯计算静态库 otoha-session（x64 + Win32，启用 +crt-static 匹配 librime 的 /MT 静态运行库）
$CargoToml = Join-Path $RepoRoot "Cargo.toml"
$SessionTargetDir = Join-Path $WorkDir "target-otoha-session"
$SessionHeader = Join-Path $RepoRoot "crates\otoha-session\include\otoha_session.h"
$SessionLib64 = Join-Path $SessionTargetDir "x86_64-pc-windows-msvc\release\otoha_session.lib"
$SessionLib32 = Join-Path $SessionTargetDir "i686-pc-windows-msvc\release\otoha_session.lib"
$PrevRustFlags = $env:RUSTFLAGS
try {
  $env:RUSTFLAGS = if ([string]::IsNullOrWhiteSpace($PrevRustFlags)) {
    "-C target-feature=+crt-static"
  } else {
    "$PrevRustFlags -C target-feature=+crt-static"
  }
  Write-Host "==> 编译 otoha-session 静态库（x86_64-pc-windows-msvc 与 i686-pc-windows-msvc，/MT）..."
  & cargo build --release --locked --manifest-path $CargoToml --target-dir $SessionTargetDir -p otoha-session --target x86_64-pc-windows-msvc
  if ($LASTEXITCODE -ne 0) { throw "编译 otoha-session (x86_64-pc-windows-msvc) 失败" }
  & cargo build --release --locked --manifest-path $CargoToml --target-dir $SessionTargetDir -p otoha-session --target i686-pc-windows-msvc
  if ($LASTEXITCODE -ne 0) { throw "编译 otoha-session (i686-pc-windows-msvc) 失败，请确认已安装 i686-pc-windows-msvc 目标" }
} finally {
  if ($null -eq $PrevRustFlags) {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
  } else {
    $env:RUSTFLAGS = $PrevRustFlags
  }
}

# 将 Otoha 极薄 Rime 插件、跨前端共享核心源码与 otoha-session 静态库注入 librime/plugins/otoha/
$PluginDir = Join-Path $WeaselDir "librime\plugins\otoha"
if (Test-Path $PluginDir) {
  Remove-Item -Recurse -Force $PluginDir
}
New-Item -ItemType Directory -Force -Path $PluginDir | Out-Null
Copy-Item -Force $SessionHeader (Join-Path $PluginDir "otoha_session.h")
Copy-Item -Force $SessionLib64 (Join-Path $PluginDir "otoha_session_x64.lib")
Copy-Item -Force $SessionLib32 (Join-Path $PluginDir "otoha_session_x86.lib")
Copy-Item -Force (Join-Path $RepoRoot "frontends\windows-weasel\weasel_runtime.h") (Join-Path $PluginDir "weasel_runtime.h")
Copy-Item -Force (Join-Path $RepoRoot "frontends\windows-weasel\weasel_runtime.cpp") (Join-Path $PluginDir "weasel_runtime.cpp")
Copy-Item -Force (Join-Path $RepoRoot "frontends\windows-weasel\processor.cpp") (Join-Path $PluginDir "processor.cpp")
Copy-Item -Force (Join-Path $RepoRoot "frontends\windows-weasel\translator.cpp") (Join-Path $PluginDir "translator.cpp")
Copy-Item -Force (Join-Path $RepoRoot "frontends\windows-weasel\module.cpp") (Join-Path $PluginDir "module.cpp")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\ipc_client.h") (Join-Path $PluginDir "ipc_client.h")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\ipc_client.cpp") (Join-Path $PluginDir "ipc_client.cpp")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\runtime_autostart.h") (Join-Path $PluginDir "runtime_autostart.h")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\runtime_autostart.cpp") (Join-Path $PluginDir "runtime_autostart.cpp")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\client_core.h") (Join-Path $PluginDir "client_core.h")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\client_core.cpp") (Join-Path $PluginDir "client_core.cpp")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\preedit_utils.h") (Join-Path $PluginDir "preedit_utils.h")
Copy-Item -Force (Join-Path $RepoRoot "frontends\common\preedit_utils.cpp") (Join-Path $PluginDir "preedit_utils.cpp")

# 准备单头文件 nlohmann/json.hpp（v3.11.3，带 SHA-256 校验）
$JsonDst = Join-Path $PluginDir "json.hpp"
$LocalJson = Join-Path $RepoRoot ".deps\json.hpp"
if (Test-Path $LocalJson) {
  Copy-Item -Force $LocalJson $JsonDst
} elseif (-not (Test-Path $JsonDst)) {
  $JsonUrl = "https://github.com/nlohmann/json/releases/download/v3.11.3/json.hpp"
  $ExpectedJsonSha = "9bea4c8066ef4a1c206b2be5a36302f8926f7fdc6087af5d20b417d0cf103ea6"
  Write-Host "==> 下载 nlohmann/json.hpp v3.11.3..."
  Invoke-WebRequest -Uri $JsonUrl -OutFile $JsonDst
  $ActualSha = (Get-FileHash -Algorithm SHA256 -Path $JsonDst).Hash.ToLowerInvariant()
  if ($ActualSha -ne $ExpectedJsonSha) {
    Remove-Item -Force $JsonDst
    throw "json.hpp SHA-256 校验失败：实际 $ActualSha，预期 $ExpectedJsonSha"
  }
}

$PluginCmake = @"
# Otoha 极薄 librime 内置插件（静态编入 rime.dll，注册 otoha 模块）
# 许可证：GPL-3.0-or-later
set(plugin_name rime-otoha)
set(plugin_objs `$<TARGET_OBJECTS:rime-otoha-objs>)
add_library(rime-otoha-objs OBJECT
  module.cpp
  weasel_runtime.cpp
  processor.cpp
  translator.cpp
  ipc_client.cpp
  runtime_autostart.cpp
  client_core.cpp
  preedit_utils.cpp
)
target_include_directories(rime-otoha-objs PRIVATE `${CMAKE_CURRENT_SOURCE_DIR})
target_compile_features(rime-otoha-objs PRIVATE cxx_std_17)
if(MSVC)
  target_compile_options(rime-otoha-objs PRIVATE /utf-8)
endif()
set(plugin_modules "otoha" PARENT_SCOPE)
set(plugin_objs `${plugin_objs} PARENT_SCOPE)
if(WIN32)
  if(CMAKE_SIZEOF_VOID_P EQUAL 8)
    set(_otoha_session_lib "`${CMAKE_CURRENT_SOURCE_DIR}/otoha_session_x64.lib")
  else()
    set(_otoha_session_lib "`${CMAKE_CURRENT_SOURCE_DIR}/otoha_session_x86.lib")
  endif()
  set(plugin_deps "`${_otoha_session_lib};advapi32;bcrypt;ntdll;userenv;ws2_32" PARENT_SCOPE)
else()
  set(plugin_deps "" PARENT_SCOPE)
endif()
"@
Set-Content -Path (Join-Path $PluginDir "CMakeLists.txt") -Value $PluginCmake -Encoding UTF8

# 3. 准备 Boost（如未外部提供则直接下载并构建至 work/deps/boost_1_84_0，不依赖 aria2c）
if ([string]::IsNullOrWhiteSpace($BoostRoot)) {
  $BoostRoot = Join-Path $WorkDir "deps\boost_1_84_0"
}
$env:BOOST_ROOT = $BoostRoot
$env:VERSION_MAJOR = "0"
$env:VERSION_MINOR = "17"
$env:VERSION_PATCH = "4"
$env:RELEASE_BUILD = "1"

# 生成 env.bat 指向当前 Boost 路径与 VS2022/2019 工具集，并同步给 librime
$PlatformToolset = "v143"
$BjamToolset = "msvc-14.3"
$CmakeGenerator = '"Visual Studio 17 2022"'
$vsDevCmdPath = Find-VsDevCmd
if ($vsDevCmdPath -match "2019") {
  $PlatformToolset = "v142"
  $BjamToolset = "msvc-14.2"
  $CmakeGenerator = '"Visual Studio 16 2019"'
}
$EnvBat = @"
set BOOST_ROOT=$BoostRoot
set PLATFORM_TOOLSET=$PlatformToolset
set BJAM_TOOLSET=$BjamToolset
set CMAKE_GENERATOR=$CmakeGenerator
"@
Set-Content -Path (Join-Path $WeaselDir "env.bat") -Value $EnvBat -Encoding ASCII
Set-Content -Path (Join-Path $WeaselDir "librime\env.bat") -Value $EnvBat -Encoding ASCII

if (-not (Test-Path (Join-Path $BoostRoot "boost\version.hpp"))) {
  Write-Host "==> 下载 Boost 1.84.0 源码（仅首次需要）..."
  $DepsDir = Split-Path -Parent $BoostRoot
  New-Item -ItemType Directory -Force -Path $DepsDir | Out-Null
  $SevenZipExe = $null
  $SevenZipCmd = Get-Command 7z.exe -ErrorAction SilentlyContinue
  if ($SevenZipCmd) {
    $SevenZipExe = $SevenZipCmd.Source
  } elseif (Test-Path (Join-Path $WeaselDir "output\7z.exe")) {
    $SevenZipExe = (Join-Path $WeaselDir "output\7z.exe")
  }
  if ($SevenZipExe) {
    $BoostArc = Join-Path $DepsDir "boost_1_84_0.7z"
    if (-not (Test-Path $BoostArc)) {
      & curl.exe -fL --retry 3 -o $BoostArc "https://archives.boost.io/release/1.84.0/source/boost_1_84_0.7z"
      if ($LASTEXITCODE -ne 0) { throw "下载 boost_1_84_0.7z 失败" }
    }
    & $SevenZipExe x -y "-o$DepsDir" $BoostArc | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "解压 boost_1_84_0.7z 失败" }
  } else {
    $BoostZip = Join-Path $DepsDir "boost_1_84_0.zip"
    if (-not (Test-Path $BoostZip)) {
      & curl.exe -fL --retry 3 -o $BoostZip "https://archives.boost.io/release/1.84.0/source/boost_1_84_0.zip"
      if ($LASTEXITCODE -ne 0) { throw "下载 boost_1_84_0.zip 失败" }
    }
    & tar.exe -xf $BoostZip -C $DepsDir
    if ($LASTEXITCODE -ne 0) { throw "解压 boost_1_84_0.zip 失败" }
  }
}

if (-not (Test-Path (Join-Path $BoostRoot "stage\lib"))) {
  Write-Host "==> 编译 Boost 1.84.0 静态库（x86 + x64）..."
  Invoke-InVsEnv -WorkingDirectory $WeaselDir -Command "call build.bat boost"
}

# 预先建齐 Weasel/librime 产物复制目标目录
New-Item -ItemType Directory -Force -Path `
  (Join-Path $WeaselDir "output"), `
  (Join-Path $WeaselDir "output\Win32"), `
  (Join-Path $WeaselDir "lib"), `
  (Join-Path $WeaselDir "lib64"), `
  (Join-Path $WeaselDir "include") | Out-Null

# 4. 编译含 librime-otoha 的 librime（x64 + Win32）
Write-Host "==> 编译内嵌 otoha 模块的 librime (x64 & Win32)..."
Invoke-InVsEnv -WorkingDirectory $WeaselDir -Command "call build.bat rime"

# 跳过上游 build.bat weasel 自动拉取 plum 配方与重复构建 OpenCC（Otoha 仅使用独立方案与 OLEX 词库）
New-Item -ItemType Directory -Force -Path (Join-Path $WeaselDir "output\data\opencc") | Out-Null
if (-not (Test-Path (Join-Path $WeaselDir "output\data\essay.txt"))) {
  Set-Content -Path (Join-Path $WeaselDir "output\data\essay.txt") -Value "" -Encoding ASCII
}
if (-not (Test-Path (Join-Path $WeaselDir "output\data\opencc\TSCharacters.ocd2"))) {
  Set-Content -Path (Join-Path $WeaselDir "output\data\opencc\TSCharacters.ocd2") -Value "" -Encoding ASCII
}

# 5. 编译隔离版 Weasel（TSF x86+x64、Server x64、Deployer x64、Setup x86）
if ($UseXmake) {
  Write-Host "==> 使用 xmake 编译独立版 Otoha Weasel..."
  Invoke-InVsEnv -WorkingDirectory $WeaselDir -Command "call xbuild.bat weasel"
} else {
  Write-Host "==> 使用 MSBuild 编译独立版 Otoha Weasel..."
  Invoke-InVsEnv -WorkingDirectory $WeaselDir -Command "call build.bat weasel"
}

# 6. 归集隔离版 Weasel 产物并统一规范文件名
$WeaselOut = Join-Path $WeaselDir "output"
$StageData = Join-Path $OutDir "data"
New-Item -ItemType Directory -Force -Path $StageData | Out-Null

function Copy-Required {
  param([string[]]$Candidates, [string]$DestName)
  foreach ($c in $Candidates) {
    if (Test-Path $c) {
      Copy-Item -Force $c (Join-Path $OutDir $DestName)
      Write-Host "  [+] $DestName <= $c"
      return
    }
  }
  throw "未找到必需构建产物 $DestName，已检查：$($Candidates -join ', ')"
}

Copy-Required @((Join-Path $WeaselOut "otoha_weasel.dll"), (Join-Path $WeaselOut "weasel.dll")) "otoha_weasel.dll"
Copy-Required @((Join-Path $WeaselOut "otoha_weaselx64.dll"), (Join-Path $WeaselOut "weaselx64.dll")) "otoha_weaselx64.dll"
Copy-Required @((Join-Path $WeaselOut "OtohaWeaselServer.exe"), (Join-Path $WeaselOut "WeaselServer.exe")) "OtohaWeaselServer.exe"
Copy-Required @((Join-Path $WeaselOut "OtohaWeaselDeployer.exe"), (Join-Path $WeaselOut "WeaselDeployer.exe")) "OtohaWeaselDeployer.exe"
Copy-Required @((Join-Path $WeaselOut "OtohaWeaselSetup.exe"), (Join-Path $WeaselOut "WeaselSetup.exe")) "OtohaWeaselSetup.exe"
Copy-Required @((Join-Path $WeaselOut "rime.dll")) "rime.dll"
Copy-Required @((Join-Path $WeaselOut "start_service.bat")) "start_service.bat"

# 若构建期需要 winsparkle.dll（WeaselServer 动态链接），同步复制
foreach ($optDll in @("WinSparkle.dll", "winsparkle.dll")) {
  $p = Join-Path $WeaselOut $optDll
  if (Test-Path $p) {
    Copy-Item -Force $p (Join-Path $OutDir $optDll)
  }
}

# 复制独立 Otoha Rime 方案与默认面板配置
Copy-Item -Force (Join-Path $RepoRoot "frontends\windows-weasel\otoha.schema.yaml") (Join-Path $StageData "otoha.schema.yaml")
Copy-Item -Force (Join-Path $ScriptDir "data\default.yaml") (Join-Path $StageData "default.yaml")
Copy-Item -Force (Join-Path $ScriptDir "data\weasel.yaml") (Join-Path $StageData "weasel.yaml")

# 复制上游 Weasel 与 librime 许可证，确保随安装包完整致谢分发
$LicOut = Join-Path $OutDir "licenses"
New-Item -ItemType Directory -Force -Path $LicOut | Out-Null
Copy-Item -Force (Join-Path $WeaselDir "LICENSE.txt") (Join-Path $LicOut "LICENSE-WEASEL-GPL-3.0.txt")
Copy-Item -Force (Join-Path $WeaselDir "librime\LICENSE") (Join-Path $LicOut "LICENSE-LIBRIME-BSD-3.txt")

Write-Host "==> 独立零冲突定制版 Rime + Weasel 产物归集完成：$OutDir"
