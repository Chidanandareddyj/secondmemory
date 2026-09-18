@echo off
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
set MSVC=C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207
set KITS=C:\Program Files (x86)\Windows Kits\10
set LIB=%MSVC%\lib\x64;%KITS%\Lib\10.0.26100.0\um\x64;%KITS%\Lib\10.0.26100.0\ucrt\x64;%LIB%
cd /d C:\Users\jlcre\Documents\secondmemory\src-tauri
cargo test %*
