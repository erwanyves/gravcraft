@echo off
rem A lancer si GitHub refuse de signer ("Wrong password for that key") :
rem verifie le mot de passe de la cle sur ce PC, corrige les secrets du depot,
rem puis relance la construction qui a echoue.
setlocal
cd /d "%~dp0"
set VERSION=
for /f "tokens=2 delims==" %%v in ('findstr /b /c:"version = " Cargo.toml') do if not defined VERSION set VERSION=%%~v
set VERSION=%VERSION: =%
set VERSION=%VERSION:"=%

powershell -NoProfile -ExecutionPolicy Bypass -File scripts\cle_signature.ps1
if errorlevel 11 goto echec
if errorlevel 10 goto cle_neuve
if errorlevel 1 goto echec

echo.
echo Relance de la construction...
set RUN=
for /f %%i in ('gh run list --repo erwanyves/gravcraft --workflow release.yml --limit 1 --json databaseId --jq .[].databaseId') do set RUN=%%i
if "%RUN%"=="" (echo Aucune construction a relancer. & goto echec)
gh run rerun %RUN% --failed --repo erwanyves/gravcraft || goto echec
echo.
echo *** Construction relancee : https://github.com/erwanyves/gravcraft/actions ***
start "" https://github.com/erwanyves/gravcraft/actions
goto fin

:cle_neuve
rem La cle publique est dans le programme : il faut renvoyer le code.
echo.
call republier.bat %VERSION%
exit /b

:echec
echo.
echo *** ECHEC : lisez le message ci-dessus. ***
:fin
pause
