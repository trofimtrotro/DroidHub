; DroidHub installer script (Inno Setup 6+)
; Build:
;   ISCC.exe /DRuntimeRoot=C:\path\to\runtime /DOutputDir=C:\path\to\dist DroidHub.iss

#ifndef RuntimeRoot
  #define RuntimeRoot "..\.."
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#define AppName "DroidHub"
#define AppVersion "1.0.0"
#define AppPublisher "DroidHub"
#define AppExeName "droidlite.exe"

[Setup]
AppId={{7B3D2C5E-3E4A-4F6B-9E4F-0D8C1A5B7C21}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={localappdata}\Programs\DroidHub
DefaultGroupName=DroidHub
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=DroidHub-Setup-{#AppVersion}
SetupIconFile=..\assets\droidlite.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/fast
SolidCompression=yes
WizardStyle=modern
UsePreviousAppDir=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык DroidHub на рабочем столе"; GroupDescription: "Дополнительные значки:"; Flags: checkedonce

[Dirs]
Name: "{app}\logs"
Name: "{app}\icons"
Name: "{app}\userhome"
Name: "{app}\avd\droid.avd"

[Files]
Source: "{#RuntimeRoot}\droidlite.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "config.toml"; DestDir: "{app}"; Flags: onlyifdoesntexist
Source: "avd-config.ini"; DestDir: "{app}\avd\droid.avd"; DestName: "config.ini"; Flags: onlyifdoesntexist
Source: "{#RuntimeRoot}\sdk\*"; DestDir: "{app}\sdk"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#RuntimeRoot}\scrcpy\*"; DestDir: "{app}\scrcpy"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\DroidHub"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"
Name: "{group}\Удалить DroidHub"; Filename: "{uninstallexe}"
Name: "{autodesktop}\DroidHub"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\DroidLite.apk"; ValueType: string; ValueName: ""; ValueData: "Пакет приложения Android"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\DroidLite.apk\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#AppExeName},0"
Root: HKCU; Subkey: "Software\Classes\DroidLite.apk\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\.apk\OpenWithProgids"; ValueType: none; ValueName: "DroidLite.apk"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.apkm\OpenWithProgids"; ValueType: none; ValueName: "DroidLite.apk"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.xapk\OpenWithProgids"; ValueType: none; ValueName: "DroidLite.apk"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.apks\OpenWithProgids"; ValueType: none; ValueName: "DroidLite.apk"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Запустить DroidHub"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\apps.toml"
Type: filesandordirs; Name: "{app}\avd"
Type: filesandordirs; Name: "{app}\logs"
Type: filesandordirs; Name: "{app}\userhome"
Type: filesandordirs; Name: "{app}\icons"

[Code]
procedure CurStepChanged(CurStep: TSetupStep);
var
  AvdIni: string;
begin
  if CurStep = ssPostInstall then
  begin
    AvdIni := ExpandConstant('{app}\avd\droid.ini');
    SaveStringToFile(
      AvdIni,
      'avd.ini.encoding=UTF-8' + #13#10 +
      'path=' + ExpandConstant('{app}\avd\droid.avd') + #13#10 +
      'target=android-30' + #13#10,
      False
    );
  end;
end;
