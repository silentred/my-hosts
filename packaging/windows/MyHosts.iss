#ifndef AppVersion
  #error AppVersion must be provided by ISCC
#endif
#ifndef SourceDir
  #error SourceDir must be provided by ISCC
#endif
#ifndef OutputDir
  #error OutputDir must be provided by ISCC
#endif
#ifndef OutputBaseFilename
  #error OutputBaseFilename must be provided by ISCC
#endif

[Setup]
AppId={{D95C13E7-7C39-47D9-9AF4-9130AC809E6B}
AppName=My Hosts
AppVersion={#AppVersion}
AppPublisher=My Hosts
DefaultDirName={autopf}\My Hosts
DefaultGroupName=My Hosts
DisableProgramGroupPage=yes
DisableDirPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\..\crates\hosts-desktop\resources\windows\MyHosts.ico
UninstallDisplayIcon={app}\my-hosts.exe
SetupLogging=yes

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourceDir}\my-hosts.exe"; Flags: dontcopy; DestName: "my-hosts-installation-verifier.exe"

[Icons]
Name: "{autoprograms}\My Hosts"; Filename: "{app}\my-hosts.exe"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ExpectedPath: String;
  InstallLocation: String;
  ResultCode: Integer;
begin
  ExpectedPath := ExpandConstant('{autopf}\My Hosts');
  if CompareText(WizardDirValue, ExpectedPath) <> 0 then
    Result := 'My Hosts must be installed in the protected Program Files directory.'
  else if DirExists(ExpectedPath) then
  begin
    if (not RegQueryStringValue(HKLM64,
        'Software\Microsoft\Windows\CurrentVersion\Uninstall\{D95C13E7-7C39-47D9-9AF4-9130AC809E6B}_is1',
        'InstallLocation', InstallLocation)) or
        (CompareText(RemoveBackslashUnlessRoot(InstallLocation), ExpectedPath) <> 0) then
      Result := 'The protected My Hosts directory exists but is not a registered system installation.'
    else
    begin
      ExtractTemporaryFile('my-hosts-installation-verifier.exe');
      if (not Exec(ExpandConstant('{tmp}\my-hosts-installation-verifier.exe'),
          '--verify-installation "' + ExpectedPath + '\my-hosts.exe"', '',
          SW_HIDE, ewWaitUntilTerminated, ResultCode)) or
          (ResultCode <> 0) then
        Result := 'The existing My Hosts installation failed its safety check.';
    end;
  end;
end;

procedure RunIcacls(const Parameters, FailureMessage: String);
var
  ResultCode: Integer;
begin
  if (not Exec(ExpandConstant('{sys}\icacls.exe'), Parameters, '', SW_HIDE,
      ewWaitUntilTerminated, ResultCode)) or (ResultCode <> 0) then
    RaiseException(FailureMessage);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  InstallPath: String;
begin
  if CurStep = ssPostInstall then
  begin
    InstallPath := ExpandConstant('{app}');
    RunIcacls('"' + InstallPath + '" /setowner *S-1-5-32-544 /Q',
      'My Hosts could not assign the protected installation owner.');
    RunIcacls('"' + InstallPath + '" /inheritance:r /grant:r "*S-1-5-32-544:(OI)(CI)F" "*S-1-5-18:(OI)(CI)F" "*S-1-5-32-545:(OI)(CI)RX" /Q',
      'My Hosts could not protect the installation permissions.');
    RunIcacls('"' + InstallPath + '\my-hosts.exe" /setowner *S-1-5-32-544 /Q',
      'My Hosts could not assign the protected executable owner.');
    RunIcacls('"' + InstallPath + '\my-hosts.exe" /inheritance:r /grant:r "*S-1-5-32-544:F" "*S-1-5-18:F" "*S-1-5-32-545:RX" /Q',
      'My Hosts could not protect the executable permissions.');
  end;
end;
