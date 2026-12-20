#ifndef AppVersion
  #define AppVersion "0.9.15"
#endif

#ifndef RepoRoot
  #define RepoRoot ".."
#endif

#define AppName "OrquestadorDesktop"
#define AppDisplay "Orquestador Desktop"
#define AppPublisher "Jagoba Inda"
#define AppExe AppName + ".exe"
#define InstallDir "{localappdata}\Programs\" + AppName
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
DefaultDirName={#InstallDir}
DisableProgramGroupPage=yes
DisableDirPage=yes
UsePreviousAppDir=no
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppDisplay}
PrivilegesRequired=lowest
ChangesEnvironment=yes
SetupLogging=yes
UninstallLogging=yes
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
  PreviousPathEntryOwned: Boolean;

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

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Dir, PreviousDir: String;
begin
  Dir := ExpandConstant('{#InstallDir}');
  if CompareText(WizardDirValue, Dir) <> 0 then
    Result := 'Orquestador Desktop solo se puede instalar en ' + Dir + '.'
  else if RegQueryStringValue(HKA, '{#UninstallKey}', 'InstallLocation', PreviousDir) and
    (CompareText(RemoveBackslashUnlessRoot(PreviousDir), Dir) <> 0) then
    Result := 'Desinstala la versión anterior de Orquestador Desktop antes de instalarla en ' + Dir + '.';
end;

function ReadUserPath(var Path: String): Boolean;
begin
  Path := '';
  Result := RegQueryStringValue(HKCU, EnvironmentKey, PathValue, Path) or
    not RegValueExists(HKCU, EnvironmentKey, PathValue);
end;

function LastPathEntryIndex(const Entries: TArrayOfString; const Dir: String): Integer;
begin
  Result := GetArrayLength(Entries) - 1;
  while (Result >= 0) and (CompareText(RemoveBackslashUnlessRoot(Trim(Entries[Result])), RemoveBackslashUnlessRoot(Dir)) <> 0) do
    Result := Result - 1;
end;

procedure ReportPathWarning(const Message: String; const Silent: Boolean);
begin
  Log(Message);
  if not Silent then
    SuppressibleMsgBox(Message, mbError, MB_OK, IDOK);
end;

function AddPathEntry(const Dir: String; Path: String): Boolean;
var
  UpdatedPath: String;
begin
  Result := False;
  if Pos(';', Dir) <> 0 then
    Exit;
  if (Path = '') and not RegValueExists(HKCU, EnvironmentKey, PathValue) then
    Result := RegWriteExpandStringValue(HKCU, EnvironmentKey, PathValue, Dir)
  else
  begin
    if (Path <> '') and (Copy(Path, Length(Path), 1) <> ';') then
      Path := Path + ';';
    Result := RegWriteStringValue(HKCU, EnvironmentKey, PathValue, Path + Dir);
  end;
  Result := Result and RegQueryStringValue(HKCU, EnvironmentKey, PathValue, UpdatedPath) and
    (LastPathEntryIndex(StringSplit(UpdatedPath, [';'], stAll), Dir) >= 0);
end;

function RemovePathEntry(const Dir: String): Boolean;
var
  Path: String;
  Entries: TArrayOfString;
  Index, I: Integer;
begin
  Result := ReadUserPath(Path);
  if not Result then
    Exit;
  Entries := StringSplit(Path, [';'], stAll);
  Index := LastPathEntryIndex(Entries, Dir);
  if Index < 0 then
    Exit;
  for I := Index to GetArrayLength(Entries) - 2 do
    Entries[I] := Entries[I + 1];
  SetArrayLength(Entries, GetArrayLength(Entries) - 1);
  if GetArrayLength(Entries) = 0 then
    Result := RegDeleteValue(HKCU, EnvironmentKey, PathValue)
  else
    Result := RegWriteStringValue(HKCU, EnvironmentKey, PathValue, StringJoin(';', Entries));
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    PreviousPathEntryOwned := CompareText(GetPreviousData(PathEntryData, ''), ExpandConstant('{app}')) = 0;
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
var
  Dir, Path: String;
  NeedsPathEntry: Boolean;
begin
  Dir := ExpandConstant('{app}');
  if not ReadUserPath(Path) then
  begin
    ReportPathWarning('No se pudo leer el PATH de usuario.', WizardSilent);
    Exit;
  end;
  NeedsPathEntry := LastPathEntryIndex(StringSplit(Path, [';'], stAll), Dir) < 0;
  if NeedsPathEntry and not AddPathEntry(Dir, Path) then
  begin
    ReportPathWarning('No se pudo añadir Orquestador Desktop al PATH de usuario.', WizardSilent);
    Exit;
  end;
  if (NeedsPathEntry or PreviousPathEntryOwned) and not SetPreviousData(PreviousDataKey, PathEntryData, Dir) then
  begin
    if NeedsPathEntry and not RemovePathEntry(Dir) then
      ReportPathWarning('No se pudo retirar Orquestador Desktop del PATH de usuario.', WizardSilent);
    ReportPathWarning('No se pudo registrar la propiedad de la entrada de Orquestador Desktop en el PATH de usuario.', WizardSilent);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Entry: String;
begin
  if (CurUninstallStep = usUninstall) and RegQueryStringValue(HKA, '{#UninstallKey}', 'Inno Setup CodeFile: ' + PathEntryData, Entry) and
    (Entry <> '') and not RemovePathEntry(Entry) then
  begin
    ReportPathWarning('No se pudo retirar Orquestador Desktop del PATH de usuario.', UninstallSilent);
    Abort;
  end;
end;
