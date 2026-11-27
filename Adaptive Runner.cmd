@echo off
setlocal
chcp 65001 >nul
title Adaptive Runner
cd /d "%~dp0"
echo Adaptive Runner

if exist ".venv\Scripts\python.exe" goto use_venv
where py >nul 2>&1
if not errorlevel 1 goto use_py
where python >nul 2>&1
if not errorlevel 1 goto use_python
echo Python was not found. Check the repository .venv or install py or python.
goto pause_and_exit

:use_venv
call ".venv\Scripts\python.exe" -m adaptive_runner.consumer
if errorlevel 1 goto startup_failed
exit /b 0

:use_py
call py -3 -m adaptive_runner.consumer
if errorlevel 1 goto startup_failed
exit /b 0

:use_python
call python -m adaptive_runner.consumer
if errorlevel 1 goto startup_failed
exit /b 0

:startup_failed
echo Startup failed. Check the error above, the consumer profile, and Python dependencies.

:pause_and_exit
pause
exit /b 2
