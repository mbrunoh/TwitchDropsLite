@echo off
rem Gera rust\dist\TwitchDropsLite.exe (versão Rust).
cd /d "%~dp0"
cargo build --release || exit /b 1
if not exist dist mkdir dist
copy /y target\release\twitch_drops_lite.exe dist\TwitchDropsLite.exe >nul || exit /b 1
echo Pronto: %~dp0dist\TwitchDropsLite.exe
