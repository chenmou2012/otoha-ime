<#
.SYNOPSIS
  Otoha 音羽输入法 (over Rime + Weasel) Windows 独立卸载脚本（不影响系统已安装的官方小狼毫）。

.DESCRIPTION
  适用于便携版/开发构建卸载，或在未通过安装程序安装时清理独立服务与注册表项：
  1. 清理 Windows 计划任务并按依赖顺序优雅停止 otoha-studio.exe、OtohaWeaselServer.exe、otoha-runtime.exe、otohactl.exe 与 otoha-launch.exe；
  2. 调用 OtohaWeaselSetup.exe /u 反注册独立 CLSID 的 x86/x64 TSF 输入法；
  3. 清理开机自启项与 HKCU\Software\Otoha 隔离注册表根（绝不触碰官方 HKCU\Software\Rime）；
  4. 可选清理本地模型、配置与独立 Rime 用户目录（默认保留，传入 -PurgeUserData 时一并删除）。

  许可证：GPL-3.0-or-later
#>

[CmdletBinding()]
param(
  [string]$InstallDir = "",
  [switch]$PurgeUserData,
  [switch]$Quiet
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Continue"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
  $ParentDir = Split-Path -Parent $ScriptDir
  if (Test-Path (Join-Path $ParentDir "weasel\OtohaWeaselSetup.exe")) {
    $InstallDir = $ParentDir
  } else {
    $InstallDir = Join-Path ${env:ProgramFiles} "Otoha"
  }
}

$UserDirs = @(
  (Join-Path ${env:LOCALAPPDATA} "Otoha"),
  (Join-Path ${env:APPDATA} "Otoha"),
  (Join-Path ${env:APPDATA} "OtohaRime")
)

# 若存在 Inno Setup 官方卸载程序（兼容 unins000.exe / unins001.exe），统一通过官方卸载器移除程序目录与控制面板条目
$InnoUnins = Get-ChildItem -Path $InstallDir -Filter "unins*.exe" -File -ErrorAction SilentlyContinue |
  Sort-Object Name -Descending |
  Select-Object -First 1 -ExpandProperty FullName
if ($InnoUnins) {
  if ($Quiet -or $PurgeUserData) {
    Write-Host "==> 检测到官方卸载程序：$InnoUnins，正在执行静默卸载..."
    try {
      $proc = Start-Process -FilePath $InnoUnins -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART" -Verb RunAs -Wait -PassThru -ErrorAction Stop
    } catch {
      Write-Warning "卸载已取消或 UAC 提权失败，未清理任何本地用户数据：$($_.Exception.Message)"
      exit 1
    }
    if (-not $proc -or $proc.ExitCode -ne 0) {
      $code = if ($proc) { $proc.ExitCode } else { -1 }
      Write-Warning "官方卸载程序未成功完成（退出码 $code），已中止本地用户数据清理。"
      exit 1
    }
    if ($PurgeUserData) {
      foreach ($d in $UserDirs) {
        if ($d -and (Test-Path $d)) {
          Write-Host "  [-] 删除：$d"
          Remove-Item -Path $d -Recurse -Force -ErrorAction SilentlyContinue
        }
      }
    }
  } else {
    Write-Host "==> 检测到官方卸载程序：$InnoUnins，正在拉起标准卸载向导..."
    try {
      Start-Process -FilePath $InnoUnins -Verb RunAs -ErrorAction Stop
    } catch {
      Write-Warning "未能拉起官方卸载向导（可能取消了 UAC 授权）：$($_.Exception.Message)"
      exit 1
    }
  }
  exit 0
}

Write-Host "==> [1/4] 正在清理计划任务并按序停止 Otoha 专属后台进程..."
$CtlExe = Join-Path $InstallDir "bin\otohactl.exe"
if (Test-Path $CtlExe) {
  & $CtlExe service uninstall 2>$null | Out-Null
}
Get-Process -Name "otoha-studio" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

$WeaselServer = Join-Path $InstallDir "weasel\OtohaWeaselServer.exe"
if (Test-Path $WeaselServer) {
  & $WeaselServer /q 2>$null | Out-Null
}
Start-Sleep -Milliseconds 300
Get-Process -Name "OtohaWeaselServer" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

$RuntimeExe = Join-Path $InstallDir "bin\otoha-runtime.exe"
if (Test-Path $RuntimeExe) {
  & $RuntimeExe shutdown 2>$null | Out-Null
}
Start-Sleep -Milliseconds 300
Get-Process -Name "otoha-runtime" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Get-Process -Name "otohactl" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Get-Process -Name "otoha-launch" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

Write-Host "==> [2/4] 正在反注册 Otoha 独立 TSF 输入法服务..."
$WeaselSetup = Join-Path $InstallDir "weasel\OtohaWeaselSetup.exe"
if (Test-Path $WeaselSetup) {
  & $WeaselSetup /u
}

Write-Host "==> [3/4] 正在清理开机自启与 Otoha 隔离注册表项..."
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
Remove-ItemProperty -Path $RunKey -Name "OtohaStudio" -ErrorAction SilentlyContinue
Remove-ItemProperty -Path $RunKey -Name "OtohaWeaselServer" -ErrorAction SilentlyContinue
Remove-Item -Path "HKCU:\Software\Otoha" -Recurse -Force -ErrorAction SilentlyContinue

Write-Host "==> [4/4] 检查本地用户数据目录..."
$RemoveData = $PurgeUserData.IsPresent
if (-not $RemoveData -and -not $Quiet) {
  $ans = Read-Host "是否同时删除本地模型包、配置、统计记录与独立 OtohaRime 目录？(y/N)"
  if ($ans -match '^(y|yes)$') {
    $RemoveData = $true
  }
}
if ($RemoveData) {
  foreach ($d in $UserDirs) {
    if ($d -and (Test-Path $d)) {
      Write-Host "  [-] 删除：$d"
      Remove-Item -Path $d -Recurse -Force -ErrorAction SilentlyContinue
    }
  }
}

Write-Host ""
Write-Host "Otoha 音羽输入法组件清理完成（未触碰官方小狼毫 %APPDATA%\Rime 与 HKCU\Software\Rime）。"
