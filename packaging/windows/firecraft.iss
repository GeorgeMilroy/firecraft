; The Windows installer of FireCraft (REL-010), for Inno Setup 6.7.1.
;
; Compile it only through `cargo xtask package windows`, which builds the apps, stages them with
; the notices in one folder and passes these definitions to the compiler:
;   AppVersion          the workspace version, X.Y.Z
;   SourceDir           the staging folder
;   OutputDir           target/package/out
;   OutputBaseFilename  FireCraft-<version>-windows-x64-setup
;   IconFile            apps/firecraft/assets/icon/firecraft.ico
;
; It installs for the current user only and never asks for administrator rights (REL-012): with
; `PrivilegesRequired=lowest` Setup always runs in non-administrative install mode, `{autopf}` is
; the user's own programs folder (%LOCALAPPDATA%\Programs) and the uninstall entry is written
; under HKEY_CURRENT_USER. `AppId` is the application identifier (PRD-040), so that a later
; version finds and updates the same installation. The installer is not signed (SEC-085 is due
; at 1.0).

#if Ver < EncodeVer(6, 7, 1, 0) || Ver >= EncodeVer(6, 7, 2, 0)
  #error Compile this script with Inno Setup 6.7.1, the version .github/actions/install-tools pins
#endif
#ifndef AppVersion
  #error AppVersion is not defined: compile this script through `cargo xtask package windows`
#endif
#ifndef SourceDir
  #error SourceDir is not defined: compile this script through `cargo xtask package windows`
#endif
#ifndef OutputDir
  #error OutputDir is not defined: compile this script through `cargo xtask package windows`
#endif
#ifndef OutputBaseFilename
  #error OutputBaseFilename is not defined: compile this script through `cargo xtask package windows`
#endif
#ifndef IconFile
  #error IconFile is not defined: compile this script through `cargo xtask package windows`
#endif

[Setup]
AppId=io.github.georgemilroy.firecraft
AppName=FireCraft
AppVersion={#AppVersion}
AppVerName=FireCraft {#AppVersion}
AppPublisher=The FireCraft contributors
AppPublisherURL=https://github.com/GeorgeMilroy/firecraft
AppSupportURL=https://github.com/GeorgeMilroy/firecraft/issues
AppUpdatesURL=https://github.com/GeorgeMilroy/firecraft/releases
AppCopyright=Copyright the FireCraft contributors
VersionInfoVersion={#AppVersion}
VersionInfoProductName=FireCraft
VersionInfoProductVersion={#AppVersion}
VersionInfoDescription=FireCraft Setup
PrivilegesRequired=lowest
DefaultDirName={autopf}\FireCraft
DisableProgramGroupPage=yes
DisableWelcomePage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 22H2 is the oldest Windows of tier 1 (spec 001, section 7).
MinVersion=10.0.19045
SourceDir={#SourceDir}
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\firecraft.exe
UninstallDisplayName=FireCraft
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; The running app is closed before its files are replaced, and not restarted by Setup.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "firecraft.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "firecraft-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\FireCraft"; Filename: "{app}\firecraft.exe"
Name: "{autodesktop}\FireCraft"; Filename: "{app}\firecraft.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\firecraft.exe"; Description: "{cm:LaunchProgram,FireCraft}"; Flags: nowait postinstall skipifsilent
