@echo off
rem Publie une nouvelle version de GravCraft.  Usage :  publier.bat 0.2.0 "Ce qui change"
rem Met la version dans Cargo.toml, lance les tests, envoie le code et le tag sur GitHub.
rem GitHub Actions construit ensuite les installeurs signes et la Release (20 min environ).
setlocal
cd /d "%~dp0"
set VERSION=%~1
set NOTES=%~2
if "%VERSION%"=="" (echo Usage : publier.bat 0.2.0 "Ce qui change" & goto echec)
if "%NOTES%"=="" set NOTES=GravCraft %VERSION%
echo %VERSION%| findstr /r "^[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*$" >nul || (echo Version invalide : %VERSION%  ^(exemple : 0.2.0^) & goto echec)
git rev-parse -q --verify "refs/tags/v%VERSION%" >nul && (echo La version v%VERSION% existe deja. & goto echec)

rem Workflows GitHub deposes hors de .github (Claude ne peut pas ecrire dans .github) : on les range.
if exist workflows-a-deplacer\*.yml (
  if not exist .github\workflows mkdir .github\workflows
  move /y workflows-a-deplacer\*.yml .github\workflows\ >nul
)

echo [1/4] Version %VERSION% dans Cargo.toml
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\set_version.ps1 %VERSION% || goto echec
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ajouter_historique.ps1 %VERSION% "%NOTES%" || goto annuler

echo [2/4] Tests (quelques minutes)
cargo test --release > publier.log 2>&1 || (echo Les tests echouent : rien n'est publie. Voir publier.log & goto annuler)

echo [3/4] Enregistrement de la version
git add -A || goto echec
git diff --cached --quiet || git commit -q -m "GravCraft %VERSION%" || goto echec
git tag -a "v%VERSION%" -m "%NOTES%" || goto echec

echo [4/4] Envoi sur GitHub
git push -q origin main || goto echec
git push -q origin "v%VERSION%" || goto echec

echo.
echo *** GravCraft %VERSION% envoye. Construction en cours : ***
echo https://github.com/erwanyves/gravcraft/actions
start "" https://github.com/erwanyves/gravcraft/actions
goto fin
:annuler
git checkout -- Cargo.toml Cargo.lock historique.txt CHANGELOG.md 2>nul
:echec
echo.
echo *** ECHEC : rien n'a ete publie. ***
:fin
pause
