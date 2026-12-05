; =============================================================================
; Otoha 音羽输入法 (over Rime + Weasel) Windows 10/11 自包含安装脚本（Inno Setup 6）
;
; 特性：
;   1. 彻底零冲突：使用独立 CLSID/GUID、管道、注册表（Software\Otoha\Weasel）与
;      用户目录（%APPDATA%\OtohaRime），与官方小狼毫（Weasel）和平共存；
;   2. 开源致谢：全称与系统输入法列表保留 Rime + Weasel 署名，随包安装完整协议；
;   3. 自包含基础模型包：默认将通过 SHA-256 校验的基础 OMP v1.0 模型预解包安装至
;      {app}\models\<model_id>\（只读内置，离线装完即可打字）；
;   4. 启动自动追新模型：安装完成后默认在后台非阻塞触发一次 otohactl update tick，
;      若有更新的签名模型包则自动下载至用户目录并热切换（取消勾选可保持纯离线）。
;
; 许可证：GPL-3.0-or-later
; =============================================================================

#define MyAppName "Otoha 音羽输入法 (over Rime + Weasel)"
#define MyAppShortName "Otoha 音羽输入法"
#ifndef MyAppVersion
  #define MyAppVersion "0.4.2-rc.1"
#endif
#define MyAppPublisher "Otoha Project (over Rime + Weasel)"
#define MyAppURL "https://github.com/sakura-madoromi/otoha-ime"

; 默认内置基础模型元信息（与 packaging/default-model.json 保持一致）
#ifndef DefaultModelId
  #define DefaultModelId "otoha-20261205h"
#endif

#ifndef StageDir
  #define StageDir "work\installer-stage"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{8F6C2B41-3E94-4D5A-9A12-7D3B5E10C9F4}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\Otoha
DefaultGroupName={#MyAppShortName}
AllowNoIcons=yes
LicenseFile={#StageDir}\licenses\LICENSE-OTOHA-GPL-3.0.txt
InfoBeforeFile={#StageDir}\licenses\NOTICE.md
OutputDir={#OutputDir}
OutputBaseFilename=Otoha-Setup-{#MyAppVersion}-x64
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
MinVersion=10.0.17763
DisableProgramGroupPage=yes
Uninstallable=yes
CreateUninstallRegKey=yes
UninstallDisplayName={#MyAppName}
UninstallDisplayIcon={app}\bin\otoha-studio.exe
CloseApplications=no

[Languages]
#if FileExists(AddBackslash(CompilerPath) + "Languages\ChineseSimplified.isl")
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autoupdatemodel"; Description: "启动后自动联网检查并热更新最新签名模型包（不上传任何打字内容；取消勾选则保持纯离线）"; GroupDescription: "模型更新选项："
Name: "autostart"; Description: "开机登录时自动启动输入法服务与后台推理引擎（通过计划任务托管，不强制驻留图形面板）"; GroupDescription: "启动选项："
Name: "studioautostart"; Description: "开机登录时同时最小化驻留 Otoha Studio 系统托盘"; GroupDescription: "启动选项："; Flags: unchecked
Name: "desktopicon"; Description: "创建 Otoha Studio 桌面快捷方式"; GroupDescription: "附加快捷方式："; Flags: unchecked

[Files]
; 1. Rust 推理运行时、控制面（otohactl + otoha-launch）、ONNX Runtime 与图形面板
Source: "{#StageDir}\bin\otoha-runtime.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\otohactl.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\otoha-launch.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\onnxruntime.dll"; DestDir: "{app}\bin"; Flags: ignoreversion
; 微软 Visual C++ 2015-2022 应用本地运行库（onnxruntime.dll 动态依赖，确保干净 Windows 10/11 免装 VC++ Redist 开箱可用）
Source: "{#StageDir}\bin\vcruntime140.dll"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\vcruntime140_1.dll"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\msvcp140.dll"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\msvcp140_1.dll"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\otoha-studio.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\WebView2Loader.dll"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#StageDir}\bin\uninstall.ps1"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist

; 2. 零冲突独立定制版 Rime + Weasel（内嵌 librime-otoha）
; TSF 进程内 DLL 可能被桌面宿主程序锁定，启用 restartreplace/uninsrestartdelete 支持无阻塞替换与清理
Source: "{#StageDir}\weasel\otoha_weasel.dll"; DestDir: "{app}\weasel"; Flags: ignoreversion restartreplace uninsrestartdelete
Source: "{#StageDir}\weasel\otoha_weaselx64.dll"; DestDir: "{app}\weasel"; Flags: ignoreversion restartreplace uninsrestartdelete
Source: "{#StageDir}\weasel\OtohaWeaselServer.exe"; DestDir: "{app}\weasel"; Flags: ignoreversion
Source: "{#StageDir}\weasel\OtohaWeaselDeployer.exe"; DestDir: "{app}\weasel"; Flags: ignoreversion
Source: "{#StageDir}\weasel\OtohaWeaselSetup.exe"; DestDir: "{app}\weasel"; Flags: ignoreversion
Source: "{#StageDir}\weasel\rime.dll"; DestDir: "{app}\weasel"; Flags: ignoreversion
Source: "{#StageDir}\weasel\start_service.bat"; DestDir: "{app}\weasel"; Flags: ignoreversion
Source: "{#StageDir}\weasel\WinSparkle.dll"; DestDir: "{app}\weasel"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#StageDir}\weasel\data\*"; DestDir: "{app}\weasel\data"; Flags: ignoreversion recursesubdirs createallsubdirs

; 3. 随包内置只读基础 OMP v1.0 模型包（离线装完即可打字；用户后续在线更新的新版模型会落盘至 %LOCALAPPDATA%\Otoha\models 并优先启用）
Source: "{#StageDir}\models\*"; DestDir: "{app}\models"; Flags: ignoreversion recursesubdirs createallsubdirs

; 4. 完整开源许可证与致谢归属声明
Source: "{#StageDir}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Otoha Studio 控制面板"; Filename: "{app}\bin\otoha-studio.exe"
Name: "{group}\重新部署 Otoha Rime 方案"; Filename: "{app}\weasel\OtohaWeaselDeployer.exe"; Parameters: "/deploy"
Name: "{group}\开源致谢与许可证 (NOTICE)"; Filename: "{app}\licenses\NOTICE.md"
Name: "{group}\卸载 Otoha 音羽输入法"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Otoha Studio"; Filename: "{app}\bin\otoha-studio.exe"; Tasks: desktopicon

[Registry]
; 开机登录自启（仅写入当前用户 Run 键，不影响官方小狼毫；Studio 默认不强制开机驻留）
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "OtohaStudio"; ValueData: """{app}\bin\otoha-studio.exe"" --minimized"; Flags: uninsdeletevalue; Tasks: studioautostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "OtohaWeaselServer"; ValueData: """{app}\weasel\OtohaWeaselServer.exe"""; Flags: uninsdeletevalue; Tasks: autostart
; 卸载时同步清理 Otoha 专属隔离注册表根（绝不触碰官方小狼毫 Software\Rime）
Root: HKCU; Subkey: "Software\Otoha"; Flags: uninsdeletekey dontcreatekey

[Run]
; 1. 静默注册独立 CLSID 的 x86/x64 TSF 输入法（不覆盖官方小狼毫）
Filename: "{app}\weasel\OtohaWeaselSetup.exe"; Parameters: "/s"; StatusMsg: "正在注册 Otoha 音羽输入法 (Rime + Weasel) TSF 服务..."; Flags: runhidden waituntilterminated
; 2. 仅部署独立用户目录 %APPDATA%\OtohaRime（必须以原始登录用户身份运行，避免 UAC 提权写入管理员目录）
Filename: "{app}\weasel\OtohaWeaselDeployer.exe"; Parameters: "/deploy"; StatusMsg: "正在初始化 Otoha 独立 Rime 方案..."; Flags: runhidden waituntilterminated runasoriginaluser
; 3. 写入首次模型自动更新授权选择（仅在尚未决策时生效，避免覆盖升级前用户的既有偏好）
Filename: "{app}\bin\otohactl.exe"; Parameters: "update consent --if-undecided --allow-check --auto-model=true"; StatusMsg: "正在配置后台自动检查最新模型..."; Flags: runhidden waituntilterminated runasoriginaluser; Tasks: autoupdatemodel
Filename: "{app}\bin\otohactl.exe"; Parameters: "update deny --if-undecided"; StatusMsg: "正在配置纯离线模式..."; Flags: runhidden waituntilterminated runasoriginaluser; Tasks: not autoupdatemodel
; 4. 通过 otohactl 注册当前用户级计划任务（\OtohaRuntime 与 \OtohaUpdater）
Filename: "{app}\bin\otohactl.exe"; Parameters: "service install"; StatusMsg: "正在注册 Otoha 后台推理服务与定时更新任务..."; Flags: runhidden waituntilterminated runasoriginaluser; Tasks: autostart
; 5. 独立拉起 otoha-runtime 推理后台（经 otoha-launch.exe 无黑框分离启动，立即加载内置基础模型）与 Weasel 前端服务
Filename: "{app}\bin\otoha-launch.exe"; Parameters: """{app}\bin\otoha-runtime.exe"" serve --auto"; StatusMsg: "正在启动 OtohaRuntime 推理后台..."; Flags: runhidden nowait runasoriginaluser
Filename: "{app}\weasel\OtohaWeaselServer.exe"; StatusMsg: "正在启动 Otoha Weasel 前端服务..."; Flags: nowait runasoriginaluser
; 6. 后台非阻塞触发一次签名目录检查与最新模型热更新（经 otoha-launch.exe 避免弹出黑框）
Filename: "{app}\bin\otoha-launch.exe"; Parameters: """{app}\bin\otohactl.exe"" update tick"; Flags: runhidden nowait runasoriginaluser; Tasks: autoupdatemodel
; 7. 可选立即打开 Otoha Studio 控制面板
Filename: "{app}\bin\otoha-studio.exe"; Description: "立即打开 Otoha Studio 控制面板（自定义方案、短语与外观）"; Flags: nowait postinstall skipifsilent runasoriginaluser
; 8. 由 Otoha Studio 触发静默升级（/RELAUNCHSTUDIO=1）后自动恢复 Studio 窗口
Filename: "{app}\bin\otoha-studio.exe"; Flags: nowait skipifnotsilent runasoriginaluser; Check: ShouldRelaunchStudio

[UninstallRun]
; 卸载前先清理计划任务，再按依赖顺序停止全部 Otoha 专属进程（绝不触碰官方 WeaselServer.exe）
; 注意：[UninstallRun] 节禁止使用 runasoriginaluser，卸载程序本身以管理员权限运行可直接清理计划任务
Filename: "{app}\bin\otohactl.exe"; Parameters: "service uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "UninstallOtohaTasks"
Filename: "{sys}\taskkill.exe"; Parameters: "/IM otoha-studio.exe /F"; Flags: runhidden waituntilterminated; RunOnceId: "StopOtohaStudio"
Filename: "{app}\weasel\OtohaWeaselServer.exe"; Parameters: "/q"; Flags: runhidden waituntilterminated; RunOnceId: "StopOtohaWeasel"
Filename: "{sys}\taskkill.exe"; Parameters: "/IM OtohaWeaselServer.exe /F"; Flags: runhidden waituntilterminated; RunOnceId: "KillOtohaWeasel"
Filename: "{app}\bin\otoha-runtime.exe"; Parameters: "shutdown"; Flags: runhidden waituntilterminated; RunOnceId: "StopOtohaRuntime"
Filename: "{sys}\taskkill.exe"; Parameters: "/IM otoha-runtime.exe /F"; Flags: runhidden waituntilterminated; RunOnceId: "KillOtohaRuntime"
Filename: "{sys}\taskkill.exe"; Parameters: "/IM otohactl.exe /F"; Flags: runhidden waituntilterminated; RunOnceId: "KillOtohaCtl"
Filename: "{sys}\taskkill.exe"; Parameters: "/IM otoha-launch.exe /F"; Flags: runhidden waituntilterminated; RunOnceId: "KillOtohaLaunch"
Filename: "{app}\weasel\OtohaWeaselSetup.exe"; Parameters: "/u"; Flags: runhidden waituntilterminated; RunOnceId: "UnregOtohaWeasel"

[UninstallDelete]
; 清理更新下载暂存缓存，保留用户模型/配置交由卸载末步弹窗确认
Type: filesandordirs; Name: "{localappdata}\Otoha\updates"

[Code]
function ShouldRelaunchStudio(): Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCHSTUDIO|0}') = '1';
end;

function IsWebView2Installed(): Boolean;
var
  Ver: String;
begin
  Result :=
    (RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Ver) and (Ver <> '') and (Ver <> '0.0.0.0')) or
    (RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Ver) and (Ver <> '') and (Ver <> '0.0.0.0')) or
    (RegQueryStringValue(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Ver) and (Ver <> '') and (Ver <> '0.0.0.0'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Rc: Integer;
begin
  Result := '';
  // 升级安装前先结束计划任务实例，再按依赖顺序停止已有 Otoha 进程，避免 DLL/EXE 文件占用
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/End /TN \OtohaRuntime', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/End /TN \OtohaUpdater', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/End /TN \Otoha\OtohaRuntime', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/End /TN \Otoha\OtohaUpdater', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM otoha-studio.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  if FileExists(ExpandConstant('{app}\weasel\OtohaWeaselServer.exe')) then
    Exec(ExpandConstant('{app}\weasel\OtohaWeaselServer.exe'), '/q', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM OtohaWeaselServer.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  if FileExists(ExpandConstant('{app}\bin\otoha-runtime.exe')) then
    Exec(ExpandConstant('{app}\bin\otoha-runtime.exe'), 'shutdown', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM otoha-runtime.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM otohactl.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM otoha-launch.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Rc);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID = wpReady) and (not WizardSilent) and (not IsWebView2Installed()) then begin
    MsgBox(
      '未检测到 Microsoft Edge WebView2 运行时。Otoha Studio 图形控制面板需要 WebView2 支持（输入法核心仍可正常运行）。安装完成后建议前往微软官网安装 Evergreen WebView2 Runtime。',
      mbInformation, MB_OK
    );
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  OtohaData: String;
  OtohaConfig: String;
  RimeData: String;
begin
  if CurUninstallStep = usPostUninstall then begin
    // 无论安装时是否勾选自启任务，卸载时均清理用户后续在 Studio 中写入的 Run 键值
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'OtohaStudio');
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'OtohaWeaselServer');
    OtohaData := ExpandConstant('{localappdata}\Otoha');
    OtohaConfig := ExpandConstant('{userappdata}\Otoha');
    RimeData := ExpandConstant('{userappdata}\OtohaRime');
    if DirExists(OtohaData) or DirExists(OtohaConfig) or DirExists(RimeData) then begin
      if SuppressibleMsgBox(
        '是否同时删除 Otoha 的本地用户数据（包含已下载/导入的模型包、配置、自定义短语、统计记录与独立 Rime 配置）？' + #13#10 +
        '（注：不会触碰您原有官方小狼毫 %APPDATA%\Rime 目录）',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO
      ) = IDYES then begin
        DelTree(OtohaData, True, True, True);
        DelTree(OtohaConfig, True, True, True);
        DelTree(RimeData, True, True, True);
      end;
    end;
  end;
end;
