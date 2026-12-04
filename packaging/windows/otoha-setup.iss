; =============================================================================
; Otoha 音羽输入法 (over Rime + Weasel) Windows 10/11 一键安装脚本（Inno Setup 6）
;
; 特性：
;   1. 彻底零冲突：使用独立 CLSID/GUID、管道、注册表（Software\Otoha\Weasel）与
;      用户目录（%APPDATA%\OtohaRime），与官方小狼毫（Weasel）100% 和平共存；
;   2. 开源致谢：全称与系统输入法列表均明确保留 Rime + Weasel 署名，随包安装完整协议；
;   3. 不内嵌模型权重：默认向导支持从可配置占位 URL 在线下载模型包并校验 SHA-256；
;      若当前为占位 URL、离线或用户跳过，otoha-runtime 以无模型待机态启动，
;      可直接在 Otoha Studio「本地模型」页导入本地模型目录并即时热激活。
;
; 许可证：GPL-3.0-or-later
; =============================================================================

#define MyAppName "Otoha 音羽输入法 (over Rime + Weasel)"
#define MyAppShortName "Otoha 音羽输入法"
#ifndef MyAppVersion
  #define MyAppVersion "0.4.1"
#endif
#define MyAppPublisher "Otoha Project (over Rime + Weasel)"
#define MyAppURL "https://github.com/sakura-madoromi/otoha-ime"

; --- OMP v1.0 自包含模型包在线下载配置（指向官方 Cloudflare R2 镜像与真实 SHA-256） ---
#define DefaultModelId "otoha-20261202y"
#define DefaultModelUrl "https://otoha-updates.xyber-nova.space/models/otoha-20261202y.omp"
#define DefaultModelSha256 "47c1913c05bc11010221b159acec0053d248e32227d680008ab07b5dcfcde256"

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
Name: "downloadmodel"; Description: "立即在线下载默认自包含模型包（.omp，约 59 MiB，含神经权重与经典词库；离线可在 Otoha Studio 或 otohactl 导入）"; GroupDescription: "OMP v1.0 自包含模型包："
Name: "autostart"; Description: "开机登录时自动启动输入法服务与后台推理引擎（通过计划任务托管，不强制驻留图形面板）"; GroupDescription: "启动选项："
Name: "studioautostart"; Description: "开机登录时同时最小化驻留 Otoha Studio 系统托盘"; GroupDescription: "启动选项："; Flags: unchecked
Name: "desktopicon"; Description: "创建 Otoha Studio 桌面快捷方式"; GroupDescription: "附加快捷方式："; Flags: unchecked

[Files]
; 1. Rust 推理运行时、必装控制面（otohactl + otoha-launch）、ONNX Runtime 与可选图形面板
Source: "{#StageDir}\bin\otoha-runtime.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\otohactl.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\otoha-launch.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\onnxruntime.dll"; DestDir: "{app}\bin"; Flags: ignoreversion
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
; 3. 通过 otohactl 注册当前用户级计划任务（\OtohaRuntime 与 \OtohaUpdater）
Filename: "{app}\bin\otohactl.exe"; Parameters: "service install"; StatusMsg: "正在注册 Otoha 后台推理服务与定时更新任务..."; Flags: runhidden waituntilterminated runasoriginaluser; Tasks: autostart
; 4. 独立拉起 otoha-runtime 推理后台与 Weasel 前端服务（与 Otoha Studio 解耦，关闭托盘窗口不影响打字）
Filename: "{app}\bin\otoha-runtime.exe"; Parameters: "serve --auto"; StatusMsg: "正在启动 OtohaRuntime 推理后台..."; Flags: runhidden nowait runasoriginaluser
Filename: "{app}\weasel\OtohaWeaselServer.exe"; StatusMsg: "正在启动 Otoha Weasel 前端服务..."; Flags: nowait runasoriginaluser
Filename: "{app}\bin\otoha-studio.exe"; Description: "立即打开 Otoha Studio 控制面板（导入/管理模型与输入方案）"; Flags: nowait postinstall skipifsilent runasoriginaluser
; 5. 由 Otoha Studio 触发静默升级（/RELAUNCHSTUDIO=1）后自动恢复 Studio 窗口
Filename: "{app}\bin\otoha-studio.exe"; Parameters: "--minimized"; Flags: nowait skipifnotsilent runasoriginaluser; Check: ShouldRelaunchStudio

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
var
  DownloadPage: TDownloadWizardPage;
  ModelDownloadedOmp: String;

function ShouldRelaunchStudio(): Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCHSTUDIO|0}') = '1';
end;

function HasInstalledModels(): Boolean;
var
  FindRec: TFindRec;
  ModelsDir: String;
begin
  Result := False;
  ModelsDir := ExpandConstant('{localappdata}\Otoha\models');
  if DirExists(ModelsDir) and FindFirst(ModelsDir + '\*', FindRec) then begin
    try
      repeat
        if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0) and
           (FindRec.Name <> '.') and (FindRec.Name <> '..') and
           FileExists(ModelsDir + '\' + FindRec.Name + '\COMPLETE') then begin
          Result := True;
          Break;
        end;
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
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

function OnDownloadProgress(const Url, FileName: String; const Progress, ProgressMax: Int64): Boolean;
begin
  if Progress = ProgressMax then
    Log(Format('OMP 模型包下载完成：%s', [FileName]));
  Result := True;
end;

procedure InitializeWizard();
begin
  DownloadPage := CreateDownloadPage(
    '下载默认 OMP v1.0 自包含模型包',
    '正在从发布地址下载 Otoha 默认模型包（.omp，含神经权重与经典词库）并校验 SHA-256...',
    @OnDownloadProgress
  );
  ModelDownloadedOmp := '';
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
var
  Sha: String;
  Url: String;
begin
  Result := True;
  if CurPageID = wpReady then begin
    if (not WizardSilent) and (not IsWebView2Installed()) then begin
      MsgBox(
        '未检测到 Microsoft Edge WebView2 运行时。Otoha Studio 图形控制面板需要 WebView2 支持（输入法核心仍可正常运行）。安装完成后建议前往微软官网安装 Evergreen WebView2 Runtime。',
        mbInformation, MB_OK
      );
    end;

    if (not WizardSilent) and (not HasInstalledModels()) and WizardIsTaskSelected('downloadmodel') then begin
      Url := '{#DefaultModelUrl}';
      Sha := '{#DefaultModelSha256}';
      if (Pos('PLACEHOLDER_', Sha) = 1) or (Pos('PLACEHOLDER_', Url) > 0) then begin
        Log('模型下载 URL/SHA256 为占位符，跳过安装期自动下载。');
        MsgBox(
          '当前安装包为预发布/本地构建版本（模型在线下载链接为占位符），将跳过在线下载。' + #13#10 +
          '安装完成后请打开「Otoha Studio → 本地模型」直接导入 .omp 单文件模型包，即可即时热激活！',
          mbInformation, MB_OK
        );
      end else begin
        DownloadPage.Clear;
        DownloadPage.Add(Url, '{#DefaultModelId}.omp', Sha);
        DownloadPage.Show;
        try
          try
            DownloadPage.Download;
            ModelDownloadedOmp := ExpandConstant('{tmp}\{#DefaultModelId}.omp');
          except
            if DownloadPage.AbortedByUser then
              Log('用户取消了模型下载，继续以待机模式完成安装。')
            else
              MsgBox(
                '模型在线下载或校验未成功：' + GetExceptionMessage + #13#10 +
                '安装将继续进行；完成后可在「Otoha Studio → 本地模型」手动导入 .omp 模型包。',
                mbInformation, MB_OK
              );
            ModelDownloadedOmp := '';
          end;
        finally
          DownloadPage.Hide;
        end;
      end;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  RuntimeExe: String;
  StagedOmp: String;
  Rc: Integer;
  Ok: Boolean;
begin
  if (CurStep = ssPostInstall) and (ModelDownloadedOmp <> '') and FileExists(ModelDownloadedOmp) then begin
    RuntimeExe := ExpandConstant('{app}\bin\otoha-runtime.exe');
    // 先复制到普通用户可读的 {app} 临时路径，避免标准账户经管理员提权安装时无法读取管理员 {tmp}
    StagedOmp := ExpandConstant('{app}\{#DefaultModelId}.omp.tmp');
    if not CopyFile(ModelDownloadedOmp, StagedOmp, False) then begin
      Log('复制已下载的 OMP 模型包至暂存路径失败');
      MsgBox('已下载 .omp 模型包，但准备自动导入失败。请稍后在 Otoha Studio 中手动导入。', mbInformation, MB_OK);
      Exit;
    end;
    Rc := -1;
    Ok := False;
    try
      try
        // 使用原始交互用户身份执行导入，确保标准账户经管理员提权安装时模型落盘至本人 %LOCALAPPDATA%\Otoha\models
        Ok := ExecAsOriginalUser(RuntimeExe, Format('import "%s"', [StagedOmp]), '', SW_HIDE, ewWaitUntilTerminated, Rc);
      except
        Log('以原始用户身份调用 otoha-runtime.exe import 异常：' + GetExceptionMessage);
        Ok := False;
      end;
    finally
      DeleteFile(StagedOmp);
    end;
    if (not Ok) or (Rc <> 0) then begin
      Log(Format('导入 OMP 模型包失败，退出码：%d', [Rc]));
      MsgBox('已下载 .omp 模型包，但自动导入或校验失败。请稍后在 Otoha Studio 中手动导入。', mbInformation, MB_OK);
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  OtohaData: String;
  OtohaConfig: String;
  RimeData: String;
begin
  if CurUninstallStep = usPostUninstall then begin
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
