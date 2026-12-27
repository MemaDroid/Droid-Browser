@echo off
chcp 65001 >nul
cd /d "%~dp0"
if not exist Cargo.toml (
  echo Сначала распакуйте весь архив: правая кнопка, "Извлечь всё".
  pause
  exit /b 1
)
cargo build --release
if errorlevel 1 (pause & exit /b 1)
start "" target\release\droid-browser.exe
