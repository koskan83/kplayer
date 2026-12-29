; Installs kplayer for the user who runs it; no administrator is needed. Built by build.ps1.
Unicode true
ManifestDPIAware true
!include MUI2.nsh
!include FileFunc.nsh
!include Sections.nsh

; Started by kplayer itself, with /S /UPDATE: waits for it to end, and opens it again.
Var Updating

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\kplayer"
!define EXE "kplayer-desktop.exe"

Name "kplayer"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\kplayer"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "kplayer"
VIAddVersionKey "FileDescription" "kplayer setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "GPL-3.0"

!define MUI_ICON "..\crates\kplayer-desktop\kplayer.ico"
!define MUI_UNICON "..\crates\kplayer-desktop\kplayer.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Greek"

; A program that is running cannot be replaced or deleted.
!macro WaitUntilClosed
  StrCpy $1 0
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\${EXE}"
      ${Break}
    ${EndIf}
    ClearErrors
    FileOpen $0 "$INSTDIR\${EXE}" a
    ${IfNot} ${Errors}
      FileClose $0
      ${Break}
    ${EndIf}
    ${If} $Updating == 1
    ${AndIf} $1 < 60
      IntOp $1 $1 + 1
      Sleep 500
      ${Continue}
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Το kplayer είναι ανοιχτό. Κλείσε το και πάτησε «Επανάληψη»." /SD IDCANCEL IDRETRY +2
    Abort
  ${Loop}
!macroend

Section "kplayer" Main
  SectionIn RO
  !insertmacro WaitUntilClosed
  SetOutPath "$INSTDIR"
  File "${PROGRAM}"
  File "..\vendor\mpv\libmpv-2.dll"
  File /oname=LICENSE.txt "..\LICENSE"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\kplayer.lnk" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "kplayer"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "koskan"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0

  ; The pages of YouTube, Netflix and others need it. Windows 11 has it.
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${EndIf}
  ${If} $0 == ""
    MessageBox MB_OK|MB_ICONINFORMATION "Λείπει το WebView2 της Microsoft. Τα βίντεο θα παίζουν, αλλά οι σελίδες (YouTube, Netflix κ.ά.) θα ανοίγουν μόνο αφού το εγκαταστήσεις από το microsoft.com." /SD IDOK
  ${EndIf}
SectionEnd

Section "Συντόμευση στην επιφάνεια εργασίας" Desktop
  CreateShortcut "$DESKTOP\kplayer.lnk" "$INSTDIR\${EXE}"
SectionEnd

Section "-open"
  ${If} $Updating == 1
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
SectionEnd

Function .onInit
  StrCpy $Updating 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Updating 1
    ; One that the user has deleted does not come back.
    ${IfNot} ${FileExists} "$DESKTOP\kplayer.lnk"
      !insertmacro UnselectSection ${Desktop}
    ${EndIf}
  ${EndIf}
FunctionEnd

; Settings, saved positions and keys stay, for the next time.
Section "Uninstall"
  !insertmacro WaitUntilClosed
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\libmpv-2.dll"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\kplayer.lnk"
  Delete "$DESKTOP\kplayer.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"

  ; What register.rs has written, unless it leads to a copy of the program somewhere else.
  ReadRegStr $0 HKCU "Software\Classes\kplayer.video\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\${EXE}" "%1"'
    StrCpy $1 0
    ${Do}
      EnumRegValue $2 HKCU "Software\kplayer\Capabilities\FileAssociations" $1
      ${If} $2 == ""
        ${Break}
      ${EndIf}
      DeleteRegValue HKCU "Software\Classes\$2\OpenWithProgids" "kplayer.video"
      IntOp $1 $1 + 1
    ${Loop}
    DeleteRegKey HKCU "Software\Classes\kplayer.video"
    DeleteRegKey HKCU "Software\Classes\Applications\${EXE}"
    DeleteRegKey HKCU "Software\kplayer\Capabilities"
    DeleteRegKey /ifempty HKCU "Software\kplayer"
    DeleteRegValue HKCU "Software\RegisteredApplications" "kplayer"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ${EndIf}
SectionEnd
