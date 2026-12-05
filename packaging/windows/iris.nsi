; Instalador de Iris para Windows (por usuario, sin permisos de administrador).
; makensis -DVERSION=x.y.z -DEXE=<iris.exe> -DICON=<icon.ico> -DOUT=<instalador.exe> packaging/windows/iris.nsi
; Todas las rutas, absolutas.
Unicode true
!include "MUI2.nsh"

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Iris"

Name "Iris"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Iris"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\iris.exe"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Spanish"

Section
  SetOutPath "$INSTDIR"
  File "/oname=iris.exe" "${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Iris.lnk" "$INSTDIR\iris.exe"
  CreateShortcut "$DESKTOP\Iris.lnk" "$INSTDIR\iris.exe"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Iris"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\iris.exe"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ; Abrir un .iris (configuración compartida) lo pasa a Iris.
  WriteRegStr HKCU "Software\Classes\.iris" "" "Iris.Config"
  WriteRegStr HKCU "Software\Classes\Iris.Config" "" "Configuración de Iris"
  WriteRegStr HKCU "Software\Classes\Iris.Config\DefaultIcon" "" "$INSTDIR\iris.exe,0"
  WriteRegStr HKCU "Software\Classes\Iris.Config\shell\open\command" "" '"$INSTDIR\iris.exe" "%1"'
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

; No toca los datos del usuario (%APPDATA%\Iris).
Section "Uninstall"
  Delete "$INSTDIR\iris.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Iris.lnk"
  Delete "$DESKTOP\Iris.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "Software\Classes\.iris"
  DeleteRegKey HKCU "Software\Classes\Iris.Config"
SectionEnd
