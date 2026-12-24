@echo off
rem Compile l'outil de publication et place "Publier GravCraft.exe" dans ce dossier.
rem A relancer seulement quand l'outil (outils\publier) a ete modifie.
cd /d "%~dp0outils\publier"
echo Compilation de l'outil de publication, patientez...
cargo build --release > "%~dp0compilation-publier.log" 2>&1
if errorlevel 1 (
  echo.
  echo *** ECHEC : Claude lira compilation-publier.log ***
  pause
  exit /b 1
)
copy /y target\release\publier.exe "%~dp0Publier GravCraft.exe" >nul
echo.
echo *** Pret : "Publier GravCraft.exe" est dans le dossier gravcraft. ***
pause
