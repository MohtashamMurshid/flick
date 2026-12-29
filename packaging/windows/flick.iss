#if VER < EncodeVer(6, 3, 0, 0)
  #error Inno Setup 6.3 or newer is required.
#endif

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

#ifndef SourceDir
  #error SourceDir must be defined via /DSourceDir=...
#endif

#ifndef OutputDir
  #define OutputDir "..\..\target\package-windows"
#endif

#ifndef OutputBaseFilename
  #define OutputBaseFilename "Flick-" + AppVersion + "-windows-x86_64-setup"
#endif

[Setup]
AppId={{8B3E9F4C-6D2A-4A7E-9C1B-5F8E2D4A7C3E}
AppName=Flick
AppVersion={#AppVersion}
AppVerName=Flick {#AppVersion}
AppPublisher=Flick
AppPublisherURL=https://flick.mohtasham.dev
AppSupportURL=https://github.com/MohtashamMurshid/flick/issues
AppUpdatesURL=https://github.com/MohtashamMurshid/flick/releases
DefaultDirName={autopf}\Flick
DefaultGroupName=Flick
AllowNoIcons=yes
DisableProgramGroupPage=auto
LicenseFile=..\..\LICENSE
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
SetupIconFile=flick.ico
UninstallDisplayIcon={app}\flick.ico
UninstallDisplayName=Flick
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
CloseApplicationsFilter=*.exe,*.dll
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "associatefiles"; Description: "Register Flick for video, audio, torrent files, and magnet/flick links"; GroupDescription: "File associations and protocols:"

[InstallDelete]
Type: files; Name: "{app}\libmpv-2.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libdvdnav-4.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libdvdread-8.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libdvdcss-2.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libbluray-4.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libxml2-16.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libiconv-2.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\zlib1.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libfreetype-6.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libbrotlidec.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libbrotlicommon.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libbz2-1.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libpng16-16.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libharfbuzz-0.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libglib-2.0-0.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libgraphite2.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libpcre2-8-0.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libintl-8.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libgcc_s_seh-1.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libstdc++-6.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libwinpthread-1.dll"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libbluray-j2se-*.jar"; Check: FlickAlreadyInstalled
Type: files; Name: "{app}\libbluray-awt-*.jar"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libdvdnav"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libdvdread"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libdvdcss"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libbluray"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libxml2"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libiconv"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\zlib"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\freetype"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\brotli"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\bzip2"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libpng"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\harfbuzz"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\glib2"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\graphite2"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\pcre2"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\gettext-runtime"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libgcc"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libstdc++"; Check: FlickAlreadyInstalled
Type: filesandordirs; Name: "{app}\licenses\libwinpthread"; Check: FlickAlreadyInstalled
Type: dirifempty; Name: "{app}\licenses"; Check: FlickAlreadyInstalled

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "flick.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Flick"; Filename: "{app}\flick.exe"; IconFilename: "{app}\flick.ico"
Name: "{group}\Uninstall Flick"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Flick"; Filename: "{app}\flick.exe"; IconFilename: "{app}\flick.ico"; Tasks: desktopicon

[Registry]
; RegisteredApplications and Capabilities (HKCU only)
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Flick"; ValueData: "Software\Flick\Capabilities"; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick"; Flags: uninsdeletekey; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Flick"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Play videos, music, streams, and torrents"; Tasks: associatefiles

; Capabilities\FileAssociations
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mp4"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".m4v"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mkv"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webm"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mov"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".avi"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mpg"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mpeg"; ValueData: "Flick.Video"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mp3"; ValueData: "Flick.Audio"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".flac"; ValueData: "Flick.Audio"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".m4a"; ValueData: "Flick.Audio"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".wav"; ValueData: "Flick.Audio"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\FileAssociations"; ValueType: string; ValueName: ".torrent"; ValueData: "Flick.Torrent"; Tasks: associatefiles

; Capabilities\URLAssociations
Root: HKCU; Subkey: "Software\Flick\Capabilities\URLAssociations"; ValueType: string; ValueName: "magnet"; ValueData: "Flick.Magnet"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Flick\Capabilities\URLAssociations"; ValueType: string; ValueName: "flick"; ValueData: "Flick.Url"; Tasks: associatefiles

; Flick-owned ProgIDs
Root: HKCU; Subkey: "Software\Classes\Flick.Video"; ValueType: string; ValueName: ""; ValueData: "Flick Video File"; Flags: uninsdeletekey; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Video\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\flick.ico"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Video\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\flick.exe"" ""%1"""; Tasks: associatefiles

Root: HKCU; Subkey: "Software\Classes\Flick.Audio"; ValueType: string; ValueName: ""; ValueData: "Flick Audio File"; Flags: uninsdeletekey; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Audio\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\flick.ico"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Audio\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\flick.exe"" ""%1"""; Tasks: associatefiles

Root: HKCU; Subkey: "Software\Classes\Flick.Torrent"; ValueType: string; ValueName: ""; ValueData: "Flick Torrent File"; Flags: uninsdeletekey; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Torrent\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\flick.ico"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Torrent\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\flick.exe"" ""%1"""; Tasks: associatefiles

Root: HKCU; Subkey: "Software\Classes\Flick.Magnet"; ValueType: string; ValueName: ""; ValueData: "Flick Magnet Link"; Flags: uninsdeletekey; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Magnet\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\flick.ico"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Magnet\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\flick.exe"" ""%1"""; Tasks: associatefiles

Root: HKCU; Subkey: "Software\Classes\Flick.Url"; ValueType: string; ValueName: ""; ValueData: "Flick Link"; Flags: uninsdeletekey; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Url\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\flick.ico"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Flick.Url\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\flick.exe"" ""%1"""; Tasks: associatefiles

; Custom flick: URL scheme (never overwrite HKCU\Software\Classes\magnet directly)
Root: HKCU; Subkey: "Software\Classes\flick"; ValueType: string; ValueName: ""; ValueData: "URL:Flick Protocol"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\flick"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\flick\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\flick.ico"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\flick\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\flick.exe"" ""%1"""; Tasks: associatefiles

; Per-extension OpenWithProgids (uninsdeletevalue only; never delete shared extension keys)
Root: HKCU; Subkey: "Software\Classes\.mp4\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.m4v\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.mkv\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.webm\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.mov\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.avi\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.mpg\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.mpeg\OpenWithProgids"; ValueType: string; ValueName: "Flick.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.mp3\OpenWithProgids"; ValueType: string; ValueName: "Flick.Audio"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.flac\OpenWithProgids"; ValueType: string; ValueName: "Flick.Audio"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.m4a\OpenWithProgids"; ValueType: string; ValueName: "Flick.Audio"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.wav\OpenWithProgids"; ValueType: string; ValueName: "Flick.Audio"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\.torrent\OpenWithProgids"; ValueType: string; ValueName: "Flick.Torrent"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatefiles

; Applications\flick.exe for reliable "Open with" listing
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Flick"; Flags: uninsdeletekey; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\flick.ico"; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\flick.exe"" ""%1"""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".mp4"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".m4v"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".mkv"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".webm"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".mov"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".avi"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".mpg"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".mpeg"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".mp3"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".flac"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".m4a"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".wav"; ValueData: ""; Tasks: associatefiles
Root: HKCU; Subkey: "Software\Classes\Applications\flick.exe\SupportedTypes"; ValueType: string; ValueName: ".torrent"; ValueData: ""; Tasks: associatefiles

[Run]
Filename: "{app}\flick.exe"; Description: "{cm:LaunchProgram,Flick}"; Flags: nowait postinstall skipifsilent

[Code]
function FlickAlreadyInstalled: Boolean;
begin
  Result := FileExists(ExpandConstant('{app}\flick.exe'));
end;

function FlickProtocolOwnedByThisInstall: Boolean;
var
  Command, ExePath, ExpectedExe: string;
  EndPos: Integer;
begin
  Result := False;
  if not RegQueryStringValue(HKCU, 'Software\Classes\flick\shell\open\command', '', Command) then
    Exit;

  Command := Trim(Command);
  if Command = '' then
    Exit;

  ExpectedExe := ExpandConstant('{app}\flick.exe');
  StringChangeEx(ExpectedExe, '/', '\', True);

  if Command[1] = '"' then
  begin
    Command := Copy(Command, 2, Length(Command) - 1);
    EndPos := Pos('"', Command);
    if EndPos <= 1 then
      Exit;
    ExePath := Copy(Command, 1, EndPos - 1);
    StringChangeEx(ExePath, '/', '\', True);
    Result := CompareText(ExePath, ExpectedExe) = 0;
  end
  else
  begin
    StringChangeEx(Command, '/', '\', True);
    if (Length(Command) >= Length(ExpectedExe)) and
       (CompareText(Copy(Command, 1, Length(ExpectedExe)), ExpectedExe) = 0) then
    begin
      if Length(Command) = Length(ExpectedExe) then
        Result := True
      else
        Result := (Command[Length(ExpectedExe) + 1] = ' ') or (Command[Length(ExpectedExe) + 1] = #9);
    end;
  end;
end;

procedure RemoveFlickAssociations;
var
  VideoExts: array[0..7] of string;
  AudioExts: array[0..3] of string;
  I: Integer;
begin
  RegDeleteValue(HKCU, 'Software\RegisteredApplications', 'Flick');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Flick');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\Flick.Video');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\Flick.Audio');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\Flick.Torrent');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\Flick.Magnet');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\Flick.Url');
  if FlickProtocolOwnedByThisInstall then
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\flick');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\Applications\flick.exe');

  VideoExts[0] := '.mp4';
  VideoExts[1] := '.m4v';
  VideoExts[2] := '.mkv';
  VideoExts[3] := '.webm';
  VideoExts[4] := '.mov';
  VideoExts[5] := '.avi';
  VideoExts[6] := '.mpg';
  VideoExts[7] := '.mpeg';
  for I := 0 to GetArrayLength(VideoExts) - 1 do
    RegDeleteValue(HKCU, 'Software\Classes\' + VideoExts[I] + '\OpenWithProgids', 'Flick.Video');

  AudioExts[0] := '.mp3';
  AudioExts[1] := '.flac';
  AudioExts[2] := '.m4a';
  AudioExts[3] := '.wav';
  for I := 0 to GetArrayLength(AudioExts) - 1 do
    RegDeleteValue(HKCU, 'Software\Classes\' + AudioExts[I] + '\OpenWithProgids', 'Flick.Audio');

  RegDeleteValue(HKCU, 'Software\Classes\.torrent\OpenWithProgids', 'Flick.Torrent');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and (not WizardIsTaskSelected('associatefiles')) then
  begin
    RemoveFlickAssociations;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usUninstall) and FlickProtocolOwnedByThisInstall then
  begin
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\flick');
  end;
end;
