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
#define MyAppVersion "0.3.0"
#define MyAppPublisher "Otoha Project (over Rime + Weasel)"
#define MyAppURL "https://github.com/sakura-madoromi/otoha-ime"

; --- 模型包在线下载配置（正式发布模型 Release 后替换下方两行即可启用安装期直下） ---
#define DefaultModelId "otoha-20261129a-int8dyn-gated-conv3-ds006.6-last"
#define DefaultModelUrl "https://github.com/sakura-madoromi/otoha-ime/releases/download/model-20261129a/otoha-20261129a-int8dyn-gated-conv3-ds006.6-last.zip"
#define DefaultModelSha256 "PLACEHOLDER_SHA256_REPLACE_BEFORE_RELEASE"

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
UninstallDisplayName={#MyAppName}
UninstallDisplayIcon={app}\bin\otoha-studio.exe
CloseApplications=no

[Languages]
#if FileExists(AddBackslash(CompilerPath) + "Languages\ChineseSimplified.isl")
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "downloadmodel"; Description: "立即在线下载默认神经模型包（约 30 MiB，Apache-2.0；若离线或跳过可在 Otoha Studio 本地导入）"; GroupDescription: "神经网络模型包："
Name: "autostart"; Description: "开机登录时自动驻留 Otoha Studio 系统托盘与输入法服务"; GroupDescription: "启动选项："
Name: "desktopicon"; Description: "创建 Otoha Studio 桌面快捷方式"; GroupDescription: "附加快捷方式："; Flags: unchecked

[Files]
; 1. Rust 推理运行时、ONNX Runtime 与 Tauri 2 控制面板
Source: "{#StageDir}\bin\otoha-runtime.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\onnxruntime.dll"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\otoha-studio.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#StageDir}\bin\WebView2Loader.dll"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist

; 2. OLEX v1 常驻内存二进制词库（含全拼简码声母倒排索引）
Source: "{#StageDir}\share\otoha-lexicon.bin"; DestDir: "{app}\share"; Flags: ignoreversion

; 3. 零冲突独立定制版 Rime + Weasel（内嵌 librime-otoha）
Source: "{#StageDir}\weasel\otoha_weasel.dll"; DestDir: "{app}\weasel"; Flags: ignoreversion
Source: "{#StageDir}\weasel\otoha_weaselx64.dll"; DestDir: "{app}\weasel"; Flags: ignoreversion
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
; 开机登录自启（仅写入当前用户 Run 键，不影响官方小狼毫）
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "OtohaStudio"; ValueData: """{app}\bin\otoha-studio.exe"" --minimized"; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "OtohaWeaselServer"; ValueData: """{app}\weasel\OtohaWeaselServer.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
; 1. 静默注册独立 CLSID 的 x86/x64 TSF 输入法（不覆盖官方小狼毫）
Filename: "{app}\weasel\OtohaWeaselSetup.exe"; Parameters: "/s"; StatusMsg: "正在注册 Otoha 音羽输入法 (Rime + Weasel) TSF 服务..."; Flags: runhidden waituntilterminated
; 2. 仅部署独立用户目录 %APPDATA%\OtohaRime
Filename: "{app}\weasel\OtohaWeaselDeployer.exe"; Parameters: "/deploy"; StatusMsg: "正在初始化 Otoha 独立 Rime 方案..."; Flags: runhidden waituntilterminated
; 3. 拉起独立 Weasel 服务与 Otoha Studio（Studio 会自动以无窗口模式托管拉起 otoha-runtime.exe）
Filename: "{app}\weasel\OtohaWeaselServer.exe"; StatusMsg: "正在启动 Otoha Weasel 前端服务..."; Flags: nowait runasoriginaluser
Filename: "{app}\bin\otoha-studio.exe"; Description: "立即打开 Otoha Studio 控制面板（导入/管理模型与输入方案）"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
; 卸载前优雅停止全部 Otoha 专属进程（绝不触碰官方 WeaselServer.exe）
Filename: "taskkill.exe"; Parameters: "/IM otoha-studio.exe /F"; Flags: runhidden; RunOnceId: "StopOtohaStudio"
Filename: "{app}\bin\otoha-runtime.exe"; Parameters: "shutdown"; Flags: runhidden; RunOnceId: "StopOtohaRuntime"
Filename: "{app}\weasel\OtohaWeaselServer.exe"; Parameters: "/q"; Flags: runhidden waituntilterminated; RunOnceId: "StopOtohaWeasel"
Filename: "{app}\weasel\OtohaWeaselSetup.exe"; Parameters: "/u"; Flags: runhidden waituntilterminated; RunOnceId: "UnregOtohaWeasel"

[Code]
var
  DownloadPage: TDownloadWizardPage;
  ModelDownloadedZip: String;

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
    Log(Format('模型包下载完成：%s', [FileName]));
  Result := True;
end;

procedure InitializeWizard();
begin
  DownloadPage := CreateDownloadPage(
    '下载默认神经模型包（Apache-2.0）',
    '正在从发布地址下载 Otoha 默认神经模型权重包并校验 SHA-256...',
    @OnDownloadProgress
  );
  ModelDownloadedZip := '';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Rc: Integer;
begin
  Result := '';
  // 升级安装前优雅停止已有 Otoha 进程，避免 DLL/EXE 文件占用
  if FileExists(ExpandConstant('{app}\bin\otoha-runtime.exe')) then
    Exec(ExpandConstant('{app}\bin\otoha-runtime.exe'), 'shutdown', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  if FileExists(ExpandConstant('{app}\weasel\OtohaWeaselServer.exe')) then
    Exec(ExpandConstant('{app}\weasel\OtohaWeaselServer.exe'), '/q', '', SW_HIDE, ewWaitUntilTerminated, Rc);
  Exec('taskkill.exe', '/IM otoha-studio.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Rc);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Sha: String;
  Url: String;
begin
  Result := True;
  if CurPageID = wpReady then begin
    if not IsWebView2Installed() then begin
      MsgBox(
        '未检测到 Microsoft Edge WebView2 运行时。Otoha Studio 图形控制面板需要 WebView2 支持（输入法核心仍可正常运行）。安装完成后建议前往微软官网安装 Evergreen WebView2 Runtime。',
        mbInformation, MB_OK
      );
    end;

    if WizardIsTaskSelected('downloadmodel') then begin
      Url := '{#DefaultModelUrl}';
      Sha := '{#DefaultModelSha256}';
      if (Pos('PLACEHOLDER_', Sha) = 1) or (Pos('PLACEHOLDER_', Url) > 0) then begin
        Log('模型下载 URL/SHA256 为占位符，跳过安装期自动下载。');
        MsgBox(
          '当前安装包为预发布/本地构建版本（模型在线下载链接为占位符），将跳过在线下载。' + #13#10 +
          '安装完成后请打开「Otoha Studio → 本地模型」导入您本地解压的模型目录，即可即时热激活！',
          mbInformation, MB_OK
        );
      end else begin
        DownloadPage.Clear;
        DownloadPage.Add(Url, '{#DefaultModelId}.zip', Sha);
        DownloadPage.Show;
        try
          try
            DownloadPage.Download;
            ModelDownloadedZip := ExpandConstant('{tmp}\{#DefaultModelId}.zip');
          except
            if DownloadPage.AbortedByUser then
              Log('用户取消了模型下载，继续以待机模式完成安装。')
            else
              MsgBox(
                '模型在线下载或校验未成功：' + GetExceptionMessage + #13#10 +
                '安装将继续进行；完成后可在「Otoha Studio → 本地模型」手动导入本地模型包。',
                mbInformation, MB_OK
              );
            ModelDownloadedZip := '';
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
  ModelsDir: String;
  Rc: Integer;
begin
  if (CurStep = ssPostInstall) and (ModelDownloadedZip <> '') and FileExists(ModelDownloadedZip) then begin
    ModelsDir := ExpandConstant('{localappdata}\Otoha\models');
    ForceDirectories(ModelsDir);
    // 利用 Windows 10/11 系统自带 bsdtar 解压模型归档至用户可写模型仓库
    if not Exec('tar.exe', Format('-xf "%s" -C "%s"', [ModelDownloadedZip, ModelsDir]), '', SW_HIDE, ewWaitUntilTerminated, Rc) or (Rc <> 0) then begin
      Log(Format('解压模型包失败，退出码：%d', [Rc]));
      MsgBox('已下载模型包，但自动解压失败。请稍后在 Otoha Studio 中手动导入。', mbInformation, MB_OK);
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  OtohaData: String;
  RimeData: String;
begin
  if CurUninstallStep = usPostUninstall then begin
    OtohaData := ExpandConstant('{localappdata}\Otoha');
    RimeData := ExpandConstant('{userappdata}\OtohaRime');
    if DirExists(OtohaData) or DirExists(RimeData) then begin
      if MsgBox(
        '是否同时删除 Otoha 的本地用户数据（包含已下载/导入的模型包、自定义短语、统计记录与独立 Rime 配置）？' + #13#10 +
        '（注：不会触碰您原有官方小狼毫 %APPDATA%\Rime 目录）',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2
      ) = IDYES then begin
        DelTree(OtohaData, True, True, True);
        DelTree(RimeData, True, True, True);
      end;
    end;
  end;
end;
