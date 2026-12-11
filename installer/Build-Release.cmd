@echo off
cd /d "%~dp0\.."

if not exist "Cargo.toml" goto :no_cargo_toml
if exist "%USERPROFILE%\.cargo\bin" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"

echo [1/4] Rust (cargo) kontrol ediliyor...
where cargo >nul 2>&1
if errorlevel 1 goto :no_rust

echo [2/4] NOVA Download Manager cekirdek uygulamalari derleniyor...
cargo build --release -p nova-app -p nova-agent -p nova-bridge
if errorlevel 1 goto :build_err

echo [3/4] target\payload.zip hazirlaniyor...
if exist "target\payload_stage" rmdir /s /q "target\payload_stage"
mkdir "target\payload_stage"
mkdir "target\payload_stage\extensions"

copy /Y "target\release\nova.exe" "target\payload_stage\" >nul
copy /Y "target\release\nova-agent.exe" "target\payload_stage\" >nul
copy /Y "target\release\nova-bridge.exe" "target\payload_stage\" >nul
xcopy /E /I /Q /Y "extensions\chromium" "target\payload_stage\extensions\chromium" >nul
xcopy /E /I /Q /Y "extensions\firefox" "target\payload_stage\extensions\firefox" >nul

if exist "target\payload.zip" del /F /Q "target\payload.zip"
powershell -NoProfile -Command "Compress-Archive -Path 'target\payload_stage\*' -DestinationPath 'target\payload.zip' -CompressionLevel Optimal -Force"
if errorlevel 1 goto :zip_err

echo [4/4] Tek dosyalik kurulum NOVA-Download-Manager-Setup.exe derleniyor...
cargo build --release -p nova-installer
if errorlevel 1 goto :installer_err

if not exist "release" mkdir "release"
copy /Y "target\release\nova-installer.exe" "release\NOVA-Download-Manager-Setup.exe" >nul
rmdir /s /q "target\payload_stage"

echo.
echo ============================================================
echo BASARILI! Kurulum dosyasi hazir:
echo   %CD%\release\NOVA-Download-Manager-Setup.exe
echo ============================================================
echo.
if "%CI%"=="" pause
exit /b 0

:no_cargo_toml
echo HATA: Cargo.toml bulunamadi!
echo Lutfen once ZIP arsivini bir klasore cikarin ve oyle calistirin.
if "%CI%"=="" pause
exit /b 1

:no_rust
echo HATA: Rust (cargo) bulunamadi!
echo Lutfen https://rustup.rs adresinden Rust ve Visual Studio C++ Build Tools kurun.
if "%CI%"=="" pause
exit /b 1

:build_err
echo.
echo HATA: Cekirdek derlemesi basarisiz oldu. Yukaridaki hata mesajini inceleyin.
if "%CI%"=="" pause
exit /b 1

:zip_err
echo.
echo HATA: payload.zip olusturulamadi.
if "%CI%"=="" pause
exit /b 1

:installer_err
echo.
echo HATA: Kurucu (nova-installer) derlenemedi.
if "%CI%"=="" pause
exit /b 1
