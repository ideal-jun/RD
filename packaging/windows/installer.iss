[Setup]
AppId=dev.redisdesk.desktop
AppName=RD
AppVersion=1.2.0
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
[Icons]
Name: "{userprograms}\RD"; Filename: "{app}\RD.exe"; AppUserModelID: "dev.redisdesk.desktop"
