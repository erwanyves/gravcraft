@echo off
rem Compile GravCraft (version finale) et enregistre le resultat dans compilation.log
cd /d "%~dp0"
echo Compilation de GravCraft en cours, patientez...
echo ===== %date% %time% ===== > compilation.log
cargo build --release >> compilation.log 2>&1
if errorlevel 1 (
  echo ECHEC >> compilation.log
  echo.
  echo *** La compilation a echoue. Claude lira compilation.log. ***
) else (
  echo SUCCES >> compilation.log
  echo.
  echo *** Compilation reussie : target\release\gravcraft.exe ***
)
pause
