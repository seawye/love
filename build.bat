@echo off
chcp 65001 >nul
setlocal enabledelayedexpansion
title Love — Сборка и упаковка love-setup.exe

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
set "TOOLS=%TEMP%\love-build-tools"

echo ================================================
echo   Love — Автоматическая сборка love-setup.exe
echo ================================================
echo.

:: 1. Поиск rc.exe из Windows SDK
set "RC_PATH="
for /f "delims=" %%F in ('powershell -NoProfile -Command "(Get-ChildItem -Path 'C:\Program Files (x86)\Windows Kits\10\bin' -Filter 'rc.exe' -Recurse -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match '\\x64\\rc\.exe$' } | Sort-Object FullName -Descending | Select-Object -First 1).FullName"') do (
    set "RC_PATH=%%F"
)
if "%RC_PATH%"=="" (
    echo [ОШИБКА] Не найден rc.exe в Windows SDK!
    pause
    exit /b 1
)
for %%I in ("%RC_PATH%") do set "RC_DIR=%%~dpI"
echo [OK] rc.exe: %RC_PATH%

:: 2. Проверка/подключение портативных cmake, nasm, libclang
if not exist "%TOOLS%\cmake-3.31.6-windows-x86_64\bin\cmake.exe" (
    echo [INFO] Скачиваю портативный cmake...
    powershell -NoProfile -Command "New-Item -ItemType Directory -Force -Path '%TOOLS%' | Out-Null; curl.exe -L -sS -o '%TOOLS%\cmake.zip' 'https://github.com/Kitware/CMake/releases/download/v3.31.6/cmake-3.31.6-windows-x86_64.zip'; tar.exe -xf '%TOOLS%\cmake.zip' -C '%TOOLS%'"
)
if not exist "%TOOLS%\nasm-2.16.03\nasm.exe" (
    echo [INFO] Скачиваю портативный nasm...
    powershell -NoProfile -Command "curl.exe -L -sS -o '%TOOLS%\nasm.zip' 'https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/win64/nasm-2.16.03-win64.zip'; tar.exe -xf '%TOOLS%\nasm.zip' -C '%TOOLS%'"
)
if not exist "%TOOLS%\libclang\clang\native\libclang.dll" (
    echo [INFO] Скачиваю портативный libclang...
    python -m pip install --no-deps --target "%TOOLS%\libclang" libclang
)

set "PATH=%RC_DIR%;%TOOLS%\cmake-3.31.6-windows-x86_64\bin;%TOOLS%\nasm-2.16.03;%PATH%"
set "RC=%RC_PATH%"
set "LIBCLANG_PATH=%TOOLS%\libclang\clang\native"

cd /d "%ROOT%"

:: 3. Сборка love.exe и dc-setup
echo.
echo [1/2] Сборка love.exe и dc-setup (release)...
cargo build --release -p love -p dc-setup
if errorlevel 1 (
    echo.
    echo [ОШИБКА] Сборка не удалась!
    pause
    exit /b 1
)

:: 4. Упаковка dist\love-setup.exe
echo.
echo [2/2] Упаковка dist\love-setup.exe...
if not exist "%ROOT%\target\dist\release" mkdir "%ROOT%\target\dist\release"
copy /Y "%ROOT%\target\release\love.exe" "%ROOT%\target\dist\release\love.exe" >nul
copy /Y "%ROOT%\target\release\love-setup.exe" "%ROOT%\target\dist\release\love-setup.exe" >nul

set "LOVE_PACKAGE_SKIP_BUILD=1"
set "LOVE_RELEASE_KEYS=%TEMP%\love-release-keys"
set "LOVE_DIST_DIR=%ROOT%\dist"

cargo xtask package --allow-dirty
if errorlevel 1 (
    echo.
    echo [ОШИБКА] Упаковка не удалась!
    pause
    exit /b 1
)

echo.
echo ================================================
echo   ГОТОВО! Установщик: %ROOT%\dist\love-setup.exe
echo ================================================
explorer "%ROOT%\dist"
pause
