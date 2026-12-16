@echo off
setlocal
if "%2"=="list" goto list
if "%2"=="export" goto export
if "%2"=="markdown" goto md
exit /b 1
:list
type "%~dp0threads.json"
exit /b 0
:export
if not exist "%~dp0export-%3.json" exit /b 1
type "%~dp0export-%3.json"
exit /b 0
:md
if not exist "%~dp0md-%3.md" exit /b 1
type "%~dp0md-%3.md"
exit /b 0
