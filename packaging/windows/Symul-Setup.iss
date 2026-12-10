; Stage only a verified Windows x64 candidate before running ISCC.
#ifndef SymulPayload
  #error A verified candidate payload directory is required.
#endif
#ifndef SymulBuild
  #error The full tested browser build commit is required.
#endif
#ifndef SymulVersion
  #error The tested installer version is required.
#endif

[Setup]
AppId=org.symul.BrowserUser
AppName=Symul Browser
AppVersion={#SymulVersion}
DefaultDirName={localappdata}\Symul
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
OutputBaseFilename=Symul-Setup
UninstallDisplayIcon={app}\symul-launcher.exe
CloseApplications=no
RestartApplications=no

[Dirs]
Name: "{app}\profiles"; Flags: uninsneveruninstall

[Files]
Source: "{#SymulPayload}\symul-launcher.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SymulPayload}\browser\*"; DestDir: "{app}\versions\{#SymulBuild}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SymulPayload}\notices\*"; DestDir: "{app}\notices"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\Symul Browser"; Filename: "{app}\symul-launcher.exe"; Parameters: "--installed"; AppUserModelID: "org.symul.BrowserUser"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if DirExists(ExpandConstant('{app}\versions\{#SymulBuild}')) then
    Result := 'This build is already present. An installed bundle is immutable.';
  if FileExists(ExpandConstant('{app}\symul-launcher.exe')) then
    Result := 'A launcher is already installed. Use the launcher update path to stage a candidate.';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
begin
  if CurStep = ssPostInstall then
    if not Exec(ExpandConstant('{app}\symul-launcher.exe'),
      '--installed initialize {#SymulBuild}', '', SW_HIDE, ewWaitUntilTerminated, Code)
      or (Code <> 0) then
      RaiseException('Could not initialize the fixed per-user launcher.');
end;
