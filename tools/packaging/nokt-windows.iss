; Inno Setup 6 installer script for Nokt (Windows x64)
; Invoked via tools\packaging\package-windows.ps1 -BuildInstaller

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef RepoRoot
  #define RepoRoot "..\.."
#endif
#ifndef StageDir
  #define StageDir "..\..\dist\stage\Nokt-0.1.0-windows-x64"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif
#ifndef OutputBaseName
  #define OutputBaseName "Nokt-" + MyAppVersion + "-windows-x64-setup"
#endif

[Setup]
AppId={{9C2E6F21-7D44-4B7A-9B3C-6E2F5E8A41D9}
AppName=Nokt
AppVersion={#MyAppVersion}
AppVerName=Nokt {#MyAppVersion}
AppPublisher=Nokt Contributors
AppPublisherURL=https://github.com/click-25/nokt-darkroom
AppSupportURL=https://github.com/click-25/nokt-darkroom
DefaultDirName={autopf}\Nokt
DefaultGroupName=Nokt
AllowNoIcons=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
LicenseFile={#RepoRoot}\LICENSE-MIT
InfoAfterFile={#RepoRoot}\THIRD_PARTY_NOTICES.md
SetupIconFile={#RepoRoot}\crates\nokt-app\assets\Nokt.ico
UninstallDisplayIcon={app}\Nokt.exe
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes

#define HasChineseSimplified FileExists(AddBackslash(CompilerPath) + "Languages\ChineseSimplified.isl")

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
#if HasChineseSimplified
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif

[CustomMessages]
english.TaskDesktopIcon=Create a &desktop shortcut
english.TaskOpenWith=Register "Open with Nokt" for supported RAW and photo formats
english.TaskRawDefault=Associate camera RAW files (.nef, .dng, .arw, .cr2, .cr3, .raf, .orf, .rw2, .pef) with Nokt
#if HasChineseSimplified
chinesesimplified.TaskDesktopIcon=创建桌面快捷方式(&D)
chinesesimplified.TaskOpenWith=为支持的 RAW 与照片格式注册“用 Nokt 打开”
chinesesimplified.TaskRawDefault=将相机 RAW 文件默认关联到 Nokt（.nef/.dng/.arw/.cr2/.cr3/.raf/.orf/.rw2/.pef）
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:TaskDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "openwith"; Description: "{cm:TaskOpenWith}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "rawassoc"; Description: "{cm:TaskRawDefault}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Nokt"; Filename: "{app}\Nokt.exe"
Name: "{group}\Third-Party Notices"; Filename: "{app}\THIRD_PARTY_NOTICES.md"
Name: "{group}\{cm:UninstallProgram,Nokt}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Nokt"; Filename: "{app}\Nokt.exe"; Tasks: desktopicon

[Registry]
; App Path & non-invasive Open With registration (HKA adapts automatically to per-user or all-users install)
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Nokt.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\Nokt.exe"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Nokt Darkroom"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Nokt.exe,0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Nokt.exe"" ""%1"""; Tasks: openwith

; SupportedTypes mirrors nokt_types::ImageFormat::FORMATS
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".jpg"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".jpeg"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".png"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".tif"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".tiff"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".webp"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".heic"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".heif"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".avif"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".jxl"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".nef"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".nrw"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".dng"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".arw"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".sr2"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".srf"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".cr2"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".crw"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".cr3"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".raf"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".orf"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".rw2"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".pef"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".srw"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".iiq"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".3fr"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".mrw"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".mos"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\Nokt.exe\SupportedTypes"; ValueType: string; ValueName: ".x3f"; ValueData: ""; Tasks: openwith

; Optional ProgID association for primary RAW formats (unchecked by default)
Root: HKA; Subkey: "Software\Classes\Nokt.RawPhoto"; ValueType: string; ValueName: ""; ValueData: "RAW Photo (Nokt)"; Flags: uninsdeletekey; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\Nokt.RawPhoto\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Nokt.exe,0"; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\Nokt.RawPhoto\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Nokt.exe"" ""%1"""; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.nef\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.nrw\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.dng\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.arw\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.cr2\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.cr3\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.raf\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.orf\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.rw2\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc
Root: HKA; Subkey: "Software\Classes\.pef\OpenWithProgids"; ValueType: string; ValueName: "Nokt.RawPhoto"; ValueData: ""; Flags: uninsdeletevalue; Tasks: rawassoc

[Run]
Filename: "{app}\Nokt.exe"; Description: "{cm:LaunchProgram,Nokt}"; Flags: nowait postinstall skipifsilent
