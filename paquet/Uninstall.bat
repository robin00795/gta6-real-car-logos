@echo off
chcp 65001 >nul
set "EXE=%~dp0logos-installer.exe"
if not exist "%EXE%" set "EXE=%~dp0logos-installeur.exe"
if not exist "%EXE%" goto missing
"%EXE%" --undo %*
pause
exit /b
:missing
echo 当前是源码目录，尚未编译生成 logos-installer.exe（或 logos-installeur.exe）。
echo This is the source code, not the mod.
echo Download the release zip here, unzip it, then run Uninstall.bat:
echo https://github.com/robin00795/gta6-real-car-logos/releases/latest
pause
