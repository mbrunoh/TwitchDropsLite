@echo off
setlocal
cd /d "%~dp0"
title Build - RubinOT Live Coins

echo ==================================================
echo   RubinOT Live Coins - gerando o executavel (.exe)
echo ==================================================
echo.

rem --- encontra o Python (prefere 3.12 / 3.13 por compatibilidade) ---
set "PY="
for %%V in (3.12 3.13 3.11) do (
    if not defined PY (
        py -%%V -c "import sys" >nul 2>&1 && set "PY=py -%%V"
    )
)
if not defined PY (
    python -c "import sys" >nul 2>&1 && set "PY=python"
)
if not defined PY (
    echo [ERRO] Python nao encontrado.
    echo Instale o Python 3.12 em https://www.python.org/downloads/
    echo e marque a opcao "Add python.exe to PATH" na instalacao.
    echo Depois rode este build.bat de novo.
    pause
    exit /b 1
)
echo Usando: %PY%
%PY% --version

rem --- ambiente virtual isolado ---
if not exist ".venv\Scripts\python.exe" (
    echo.
    echo Criando ambiente virtual...
    %PY% -m venv .venv || goto :erro
)
set "VPY=.venv\Scripts\python.exe"

echo.
echo Instalando dependencias...
"%VPY%" -m pip install --upgrade pip >nul
"%VPY%" -m pip install "requests>=2.31" "pystray>=0.19.5" "Pillow>=10.0" "websocket-client>=1.6" "customtkinter>=5.2" "pywebview>=5.0" "pyinstaller>=6.0" || goto :erro
echo.
echo Gerando icone...
if not exist assets mkdir assets
"%VPY%" src\icon.py assets\icon.ico || goto :erro

echo.
echo Empacotando com PyInstaller (pode levar 1-2 minutos)...
"%VPY%" -m PyInstaller --noconfirm --clean --onefile --windowed ^
    --name RubinOTLiveCoins ^
    --icon assets\icon.ico ^
    --paths src ^
    --hidden-import pystray._win32 ^
    --collect-data customtkinter ^
    --collect-all webview ^
    src\main.py || goto :erro

echo.
echo ==================================================
echo   PRONTO!  Executavel em:  dist\RubinOTLiveCoins.exe
echo ==================================================
echo Voce pode mover o .exe para onde quiser (ex.: C:\Programas\RubinOTLiveCoins\).
echo Se mover depois de configurar o "iniciar com o Windows", abra o .exe uma vez
echo no novo lugar para atualizar o atalho de inicializacao.
echo.
start "" explorer "dist"
pause
exit /b 0

:erro
echo.
echo [ERRO] O build falhou. Veja as mensagens acima.
pause
exit /b 1
