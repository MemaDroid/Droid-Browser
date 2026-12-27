[Setup]
AppName=Droid Browser
AppVersion=0.1.0
AppPublisher=MemaDroid
DefaultDirName={localappdata}\Programs\Droid Browser
DefaultGroupName=Droid Browser
PrivilegesRequired=lowest
OutputDir=dist
OutputBaseFilename=DroidBrowser-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\droid-browser.exe

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"

[Files]
Source: "target\release\droid-browser.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Droid Browser"; Filename: "{app}\droid-browser.exe"
Name: "{userdesktop}\Droid Browser"; Filename: "{app}\droid-browser.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\droid-browser.exe"; Description: "Запустить Droid Browser"; Flags: nowait postinstall skipifsilent
