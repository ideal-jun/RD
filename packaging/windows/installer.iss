[Setup]
AppId=dev.redisdesk.desktop
AppName=RD
AppVersion=1.2.1
DefaultDirName={localappdata}\Programs\RD
PrivilegesRequired=lowest
OutputDir=..\..\dist
OutputBaseFilename=RD-Setup
SetupIconFile=..\..\assets\RD.ico
Compression=lzma2
SolidCompression=yes
UninstallDisplayIcon={app}\RD.exe
[Files]
Source: "..\..\target\release\redis-desk.exe"; DestDir: "{app}"; DestName: "RD.exe"; Flags: ignoreversion
[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
[Icons]
Name: "{userprograms}\RD"; Filename: "{app}\RD.exe"; AppUserModelID: "dev.redisdesk.desktop"
Name: "{userdesktop}\RD"; Filename: "{app}\RD.exe"; AppUserModelID: "dev.redisdesk.desktop"; Tasks: desktopicon

[Code]
const
  SHCNE_UPDATEITEM = $00002000;
  SHCNE_ASSOCCHANGED = $08000000;
  SHCNF_PATHW = $0005;
  SHCNF_FLUSH = $1000;

procedure NotifyPath(EventId, Flags: Integer; Path: String; Other: Integer);
  external 'SHChangeNotify@shell32.dll stdcall';
procedure NotifyShell(EventId, Flags, Item, Other: Integer);
  external 'SHChangeNotify@shell32.dll stdcall';

procedure RefreshItem(Path: String);
begin
  if FileExists(Path) then
  begin
    NotifyPath(SHCNE_UPDATEITEM, SHCNF_PATHW or SHCNF_FLUSH, Path, 0);
    Log('RD icon update: ' + Path);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    RefreshItem(ExpandConstant('{app}\RD.exe'));
    RefreshItem(ExpandConstant('{userprograms}\RD.lnk'));
    RefreshItem(ExpandConstant('{userdesktop}\RD.lnk'));
    { Explorer can retain the old taskbar image when the executable path is unchanged. }
    NotifyShell(SHCNE_ASSOCCHANGED, SHCNF_FLUSH, 0, 0);
    Log('RD shell icon refresh completed');
  end;
end;
