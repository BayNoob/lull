; Inno Setup script for a per-user lull installation on Windows x64.
; No administrator rights are required: files go under %LOCALAPPDATA%\Programs\lull
; and registry changes live under HKCU.
;
; Build from the repository root:
;   ISCC.exe scripts\windows\lull-setup.iss
; Optional override:
;   ISCC.exe /DMyAppVersion=0.4.3 scripts\windows\lull-setup.iss
;
; The release workflow packages lull-<version>.vsix before invoking ISCC so the
; optional VS Code task can install the bundled extension.

#ifndef MyAppVersion
  #define MyAppVersion "0.4.3"
#endif

#define MyAppName "lull"
#define MyAppPublisher "lull contributors"
#define MyAppURL "https://baynoob.github.io/lull/"
#define MyAppExeName "lull.exe"
#define MyAppProgId "lull.Script"

[Setup]
AppId={{7C0E5B8A-4D2F-4E6B-9A41-2B3C8D5E6F70}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={localappdata}\Programs\lull
DefaultGroupName={#MyAppName}
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyMemo=no
PrivilegesRequired=lowest
OutputDir=..\..\dist
OutputBaseFilename=lull-{#MyAppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\lull-icon.ico
UninstallDisplayIcon={app}\lull-icon.ico
UninstallDisplayName={#MyAppName} {#MyAppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesEnvironment=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "associate"; Description: "Associate .lull files with lull (double-click runs in a console that stays open)"; GroupDescription: "File associations:"
Name: "vscode"; Description: "Install the bundled lull extension for VS Code (requires the 'code' command on PATH)"; GroupDescription: "Editor integration:"; Flags: unchecked

[Files]
Source: "..\..\target\release\lull.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\lull-icon.ico"; DestDir: "{app}"; DestName: "lull-icon.ico"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "lull-run.cmd"; DestDir: "{app}"; Flags: ignoreversion
; Included by the release workflow when packaging the VSIX before compiling.
Source: "..\..\editors\vscode-lull\lull-{#MyAppVersion}.vsix"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"

[Registry]
; .lull file association is optional (task "associate") and per-user.
Root: HKCU; Subkey: "Software\Classes\.lull"; ValueType: string; ValueName: ""; ValueData: "{#MyAppProgId}"; Flags: uninsdeletekey; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\.lull"; ValueType: string; ValueName: "Content Type"; ValueData: "text/plain"; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\.lull"; ValueType: string; ValueName: "PerceivedType"; ValueData: "text"; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}"; ValueType: string; ValueName: ""; ValueData: "lull Script"; Flags: uninsdeletekey; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\lull-icon.ico,0"; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\lull-run.cmd"" ""%1"" ""{app}\lull.exe"""; Tasks: associate

[Run]
Filename: "{app}\README.md"; Description: "View the lull README"; Flags: postinstall shellexec skipifsilent nowait unchecked

[Code]
const
  AppVersion = '{#MyAppVersion}';

procedure SHChangeNotify(wEventId: Integer; uFlags: Cardinal; dwItem1, dwItem2: Cardinal);
  external 'SHChangeNotify@shell32.dll stdcall';

function NormalizeDir(const S: String): String;
var
  T: String;
begin
  T := Lowercase(Trim(S));
  if (Length(T) >= 2) and (T[1] = '"') and (T[Length(T)] = '"') then
    T := Trim(Copy(T, 2, Length(T) - 2));
  while (Length(T) > 0) and (T[Length(T)] = '\') do
    Delete(T, Length(T), 1);
  Result := T;
end;

function IsAppDirEntry(const Entry: String): Boolean;
var
  Norm: String;
begin
  Norm := NormalizeDir(Entry);
  Result := (Norm <> '') and
    ((Norm = NormalizeDir(ExpandConstant('{app}'))) or
     (Norm = NormalizeDir(ExpandConstant('{localappdata}\Programs\lull'))) or
     (Norm = '%localappdata%\programs\lull'));
end;

function PathHasAppDir(const PathValue: String): Boolean;
var
  Rest, Item: String;
  P: Integer;
begin
  Result := False;
  Rest := PathValue;
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    if P = 0 then
    begin
      Item := Rest;
      Rest := '';
    end
    else
    begin
      Item := Copy(Rest, 1, P - 1);
      Delete(Rest, 1, P);
    end;
    if IsAppDirEntry(Item) then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

procedure AddToUserPath();
var
  Current, NewPath: String;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Current) then
    Current := '';
  if PathHasAppDir(Current) then
    Exit;
  NewPath := Current;
  if (NewPath <> '') and (NewPath[Length(NewPath)] <> ';') then
    NewPath := NewPath + ';';
  NewPath := NewPath + ExpandConstant('{app}');
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', NewPath);
end;

procedure RemoveFromUserPath();
var
  Current, NewPath, Item: String;
  P: Integer;
  Removed, First: Boolean;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Current) then
    Exit;
  NewPath := '';
  Removed := False;
  First := True;
  while Current <> '' do
  begin
    P := Pos(';', Current);
    if P = 0 then
    begin
      Item := Current;
      Current := '';
    end
    else
    begin
      Item := Copy(Current, 1, P - 1);
      Delete(Current, 1, P);
    end;
    if IsAppDirEntry(Item) then
      Removed := True
    else
    begin
      if not First then
        NewPath := NewPath + ';';
      NewPath := NewPath + Item;
      First := False;
    end;
  end;
  if Removed then
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', NewPath);
end;

procedure InstallVsCodeExtension();
var
  VsixPath, Params: String;
  ResultCode: Integer;
begin
  if not WizardIsTaskSelected('vscode') then
    Exit;
  VsixPath := ExpandConstant('{app}\lull-' + AppVersion + '.vsix');
  if not FileExists(VsixPath) then
  begin
    MsgBox('This installer was built without the lull VS Code extension package.', mbInformation, MB_OK);
    Exit;
  end;
  if Exec(ExpandConstant('{cmd}'), '/C where code >nul 2>nul', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0) then
  begin
    Params := '/C code --install-extension "' + VsixPath + '" --force';
    if not Exec(ExpandConstant('{cmd}'), Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) or (ResultCode <> 0) then
      MsgBox('The lull VS Code extension could not be installed automatically.' + #13#10 +
             'Install it manually with: code --install-extension "' + VsixPath + '"', mbInformation, MB_OK);
  end
  else
    MsgBox('The "code" command was not found on PATH, so the lull VS Code extension was not installed.' + #13#10 +
           'In VS Code, run "Shell Command: Install ''code'' command in PATH", then run:' + #13#10 +
           'code --install-extension "' + VsixPath + '"', mbInformation, MB_OK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    AddToUserPath();
    if WizardIsTaskSelected('associate') then
      SHChangeNotify($08000000, 0, 0, 0);
    InstallVsCodeExtension();
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RemoveFromUserPath()
  else if CurUninstallStep = usPostUninstall then
    SHChangeNotify($08000000, 0, 0, 0);
end;
