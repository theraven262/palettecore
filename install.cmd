@echo off
rem Runs install.ps1, which installs every palettecore tool with cargo,
rem without changing PowerShell's script policy. Arguments are passed on.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" %*
if errorlevel 1 pause
