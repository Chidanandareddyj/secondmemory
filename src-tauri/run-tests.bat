@echo off
setlocal
cd /d "%~dp0"
if defined VSCMD_VER goto test
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%VSWHERE%" goto test
for /f "usebackq tokens=*" %%i in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSROOT=%%i"
if defined VSROOT call "%VSROOT%\VC\Auxiliary\Build\vcvars64.bat" >nul
:test
cargo test %*
exit /b %errorlevel%
