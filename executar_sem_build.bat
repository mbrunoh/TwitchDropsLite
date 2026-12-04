@echo off
rem Roda o app direto do codigo (precisa ter rodado build.bat antes, para criar o .venv).
cd /d "%~dp0"
if not exist ".venv\Scripts\pythonw.exe" (
    echo Rode o build.bat primeiro.
    pause
    exit /b 1
)
echo Verificando dependencias...
".venv\Scripts\python.exe" -m pip install -q "requests>=2.31" "pystray>=0.19.5" "Pillow>=10.0" "websocket-client>=1.6" "customtkinter>=5.2"
start "" ".venv\Scripts\pythonw.exe" src\main.py
