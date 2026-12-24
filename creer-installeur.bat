@echo off
rem Construit l'installeur Windows de GravCraft (dist\*.exe) et enregistre le resultat dans installeur.log
chcp 65001 > nul
cd /d "%~dp0"
echo Construction de l'installeur GravCraft, patientez (5 a 10 minutes la premiere fois)...
echo ===== %date% %time% ===== > installeur.log
cargo packager --version 2>nul | findstr /c:"0.11.8" > nul
if errorlevel 1 (
  echo Installation de cargo-packager 0.11.8...
  echo --- cargo install cargo-packager >> installeur.log
  cargo install cargo-packager --version 0.11.8 --locked --force >> installeur.log 2>&1
  if errorlevel 1 goto echec
)
echo --- cargo packager >> installeur.log
cargo packager --release --formats nsis >> installeur.log 2>&1
if errorlevel 1 goto echec
echo SUCCES >> installeur.log
dir /b dist\*.exe >> installeur.log
echo.
echo *** Installeur cree dans le dossier dist ***
explorer dist
goto fin
:echec
echo ECHEC >> installeur.log
echo.
echo *** La construction a echoue. Claude lira installeur.log. ***
:fin
pause
