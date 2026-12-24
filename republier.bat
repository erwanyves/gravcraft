@echo off
rem Relance la publication d'une version deja taguee (par exemple apres une modification des workflows).
rem Usage :  republier.bat 0.2.0
rem Enregistre les changements en cours, deplace le tag vX.Y.Z sur ce nouveau commit
rem (en gardant ses notes de version) et le renvoie sur GitHub, ce qui relance la construction.
rem A n'utiliser que si la Release de cette version n'existe pas encore sur GitHub.
setlocal
cd /d "%~dp0"
set VERSION=%~1
if "%VERSION%"=="" (echo Usage : republier.bat 0.2.0 & goto echec)
git rev-parse -q --verify "refs/tags/v%VERSION%" >nul || (echo Le tag v%VERSION% n'existe pas : utiliser publier.bat. & goto echec)

echo [1/3] Enregistrement des changements
git add -A || goto echec
git diff --cached --quiet || git commit -q -m "Nouvelle construction de la version %VERSION%" || goto echec

echo [2/3] Tag v%VERSION% deplace sur ce commit (memes notes de version)
git for-each-ref "refs/tags/v%VERSION%" --format="%%(contents)" > "%TEMP%\gravcraft-notes.txt" || goto echec
git tag -f -a "v%VERSION%" -F "%TEMP%\gravcraft-notes.txt" || goto echec

echo [3/3] Envoi sur GitHub
git push -q origin main || goto echec
git push -q -f origin "v%VERSION%" || goto echec

echo.
echo *** v%VERSION% renvoye. Construction en cours : ***
echo https://github.com/erwanyves/gravcraft/actions
start "" https://github.com/erwanyves/gravcraft/actions
goto fin
:echec
echo.
echo *** ECHEC : rien n'a ete renvoye. ***
:fin
pause
