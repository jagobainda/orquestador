#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#ifndef RepoRoot
  #define RepoRoot ".."
#endif

#define AppName "OrquestadorDesktop"
#define AppDisplay "Orquestador Desktop"
#define AppPublisher "Jagoba Inda"
#define AppExe AppName + ".exe"
#define AppGuid "5F1ACB34-7DAA-4D4B-8687-B555705C4324"
#define StableAppId "{{" + AppGuid + "}"
#define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\{" + AppGuid + "}_is1"

#ifndef DesktopSource
  #define DesktopSource RepoRoot + "\target\release\orquestador-desktop.exe"
#endif

#ifndef OrqSource
  #define OrqSource RepoRoot + "\target\release\orq.exe"
#endif

#ifndef ServerSource
  #define ServerSource RepoRoot + "\target\release\orq-server.exe"
#endif

[Setup]
AppId={#StableAppId}
CloseApplications=yes
RestartApplications=no
AppName={#AppDisplay}
AppVersion={#AppVersion}
AppVerName={#AppDisplay} {#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={localappdata}\Programs\{#AppName}
DisableProgramGroupPage=yes
DisableDirPage=no
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppDisplay}
PrivilegesRequired=lowest
ChangesEnvironment=yes
OutputDir={#RepoRoot}\releases
OutputBaseFilename={#AppName}-Setup-{#AppVersion}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
SetupIconFile={#RepoRoot}\src-tauri\icons\icon.ico
VersionInfoVersion={#AppVersion}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppDisplay} Setup
VersionInfoProductName={#AppDisplay}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
english.AdditionalOptions=Additional options:
spanish.AdditionalOptions=Opciones adicionales:
english.StartMenuIcon=Create a Start menu shortcut (recommended)
spanish.StartMenuIcon=Crear acceso directo en el menú Inicio (recomendado)
english.AutoStart=Start {#AppDisplay} with Windows
spanish.AutoStart=Iniciar {#AppDisplay} con Windows
english.WebView2Missing={#AppDisplay} requires the Microsoft Edge WebView2 Runtime, which is not installed.%n%nInstall it from https://developer.microsoft.com/microsoft-edge/webview2/ and run this setup again.
spanish.WebView2Missing={#AppDisplay} necesita Microsoft Edge WebView2 Runtime, que no está instalado.%n%nInstálalo desde https://developer.microsoft.com/microsoft-edge/webview2/ y vuelve a ejecutar este instalador.

[Tasks]
Name: "startmenuicon"; Description: "{cm:StartMenuIcon}"; GroupDescription: "{cm:AdditionalOptions}"
Name: "autostart"; Description: "{cm:AutoStart}"; GroupDescription: "{cm:AdditionalOptions}"; Flags: unchecked

[Files]
Source: "{#DesktopSource}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "{#OrqSource}"; DestDir: "{app}"; DestName: "orq.exe"; Flags: ignoreversion
Source: "{#ServerSource}"; DestDir: "{app}"; DestName: "orq-server.exe"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{#AppDisplay}"; Filename: "{app}\{#AppExe}"; Tasks: startmenuicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppName}"; ValueData: """{app}\{#AppExe}"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#AppExe}"; Flags: nowait skipifsilent

[Code]
const
  EnvironmentKey = 'Environment';
  PathValue = 'Path';
  PathEntryData = 'PathEntry';
  WebView2Key = 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

var
  PathEntryOwned: Boolean;

function HasWebView2(const RootKey: Integer): Boolean;
var
  Version: String;
begin
  Result := RegQueryStringValue(RootKey, WebView2Key, 'pv', Version) and (Version <> '') and (Version <> '0.0.0.0');
end;

function InitializeSetup: Boolean;
begin
  Result := HasWebView2(HKLM32) or HasWebView2(HKCU);
  if not Result then
    SuppressibleMsgBox(CustomMessage('WebView2Missing'), mbCriticalError, MB_OK, IDOK);
end;

function UserPathEntries: TArrayOfString;
var
  Path: String;
begin
  if RegQueryStringValue(HKCU, EnvironmentKey, PathValue, Path) then
    Result := StringSplit(Path, [';'], stAll);
end;

function LastPathEntryIndex(const Entries: TArrayOfString; const Dir: String): Integer;
begin
  Result := GetArrayLength(Entries) - 1;
  while (Result >= 0) and (CompareText(RemoveBackslashUnlessRoot(Trim(Entries[Result])), RemoveBackslashUnlessRoot(Dir)) <> 0) do
    Result := Result - 1;
end;

function HasPathEntry(const Dir: String): Boolean;
begin
  Result := LastPathEntryIndex(UserPathEntries, Dir) >= 0;
end;

procedure AddPathEntry(const Dir: String);
var
  Path: String;
begin
  if not RegQueryStringValue(HKCU, EnvironmentKey, PathValue, Path) then
    RegWriteExpandStringValue(HKCU, EnvironmentKey, PathValue, Dir)
  else
  begin
    if (Path <> '') and (Copy(Path, Length(Path), 1) <> ';') then
      Path := Path + ';';
    RegWriteStringValue(HKCU, EnvironmentKey, PathValue, Path + Dir);
  end;
end;

procedure RemovePathEntry(const Dir: String);
var
  Entries: TArrayOfString;
  Index, I: Integer;
begin
  Entries := UserPathEntries;
  Index := LastPathEntryIndex(Entries, Dir);
  if Index < 0 then
    Exit;
  for I := Index to GetArrayLength(Entries) - 2 do
    Entries[I] := Entries[I + 1];
  SetArrayLength(Entries, GetArrayLength(Entries) - 1);
  if GetArrayLength(Entries) = 0 then
    RegDeleteValue(HKCU, EnvironmentKey, PathValue)
  else
    RegWriteStringValue(HKCU, EnvironmentKey, PathValue, StringJoin(';', Entries));
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Dir: String;
begin
  Dir := ExpandConstant('{app}');
  if CurStep = ssInstall then
    PathEntryOwned := not HasPathEntry(Dir) or (CompareText(GetPreviousData(PathEntryData, ''), Dir) = 0)
  else if (CurStep = ssPostInstall) and not HasPathEntry(Dir) then
    AddPathEntry(Dir);
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
var
  Entry: String;
begin
  if PathEntryOwned then
    Entry := ExpandConstant('{app}');
  SetPreviousData(PreviousDataKey, PathEntryData, Entry);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Entry: String;
begin
  if (CurUninstallStep = usUninstall) and RegQueryStringValue(HKA, '{#UninstallKey}', 'Inno Setup CodeFile: ' + PathEntryData, Entry) and (Entry <> '') then
    RemovePathEntry(Entry);
end;
