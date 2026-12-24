@echo off
rem A lancer UNE SEULE FOIS : cree la cle de signature et le depot GitHub
rem erwanyves/gravcraft, y envoie le code et enregistre la cle dans les secrets du depot.
setlocal
cd /d "%~dp0"
set REPO=erwanyves/gravcraft
set CLE=%USERPROFILE%\.gravcraft-cles\gravcraft.key

where git >nul 2>&1 || (echo Git est introuvable : winget install Git.Git & goto echec)
where cargo >nul 2>&1 || (echo Rust est introuvable : https://rustup.rs & goto echec)
where gh >nul 2>&1 || (echo GitHub CLI est introuvable : winget install GitHub.cli & goto echec)
gh auth status >nul 2>&1 || gh auth login || goto echec

rem Workflows deposes hors de .github par Claude : on les range.
if exist workflows-a-deplacer\release.yml (
  if not exist .github\workflows mkdir .github\workflows
  move /y workflows-a-deplacer\*.yml .github\workflows\ >nul
  rmdir workflows-a-deplacer
)

rem Cle de signature des mises a jour : creee une seule fois, gardee HORS du projet.
if exist "%CLE%" goto cle_ok
cargo packager --version 2>nul | findstr /c:"0.11.8" >nul && goto packager_ok
echo Installation de cargo-packager 0.11.8 (quelques minutes)...
cargo install cargo-packager --version 0.11.8 --locked --force || goto echec
:packager_ok
if not exist "%USERPROFILE%\.gravcraft-cles" mkdir "%USERPROFILE%\.gravcraft-cles"
echo.
echo Creation de la cle de signature. Choisissez un MOT DE PASSE et gardez-le :
echo sans lui, plus aucune mise a jour ne pourra etre signee.
cargo packager signer generate --path "%CLE%" || goto echec
:cle_ok
if not exist "%CLE%" (echo Cle privee introuvable : %CLE% & goto echec)
if not exist "%CLE%.pub" (echo Cle publique introuvable : %CLE%.pub & goto echec)
copy /y "%CLE%.pub" assets\gravcraft.key.pub >nul || goto echec
echo Cle de signature : %CLE%  (a sauvegarder en lieu sur, jamais dans le projet)

rem Depot public ou prive.
echo.
echo   1 = depot PUBLIC : tout le monde voit le code, les mises a jour automatiques marchent
echo   2 = depot PRIVE  : vous seul le voyez, mises a jour automatiques impossibles
choice /c 12 /n /m "Votre choix (1 ou 2) : "
if errorlevel 2 (set VISIBILITE=--private) else (set VISIBILITE=--public)

rem Identite Git : celle du compte GitHub si aucune n'est configuree.
git config --global user.name >nul 2>&1 && goto identite_ok
for /f "delims=" %%i in ('gh api user --jq .id') do set GHID=%%i
for /f "delims=" %%n in ('gh api user --jq .login') do set GHLOGIN=%%n
git config --global user.name "%GHLOGIN%"
git config --global user.email "%GHID%+%GHLOGIN%@users.noreply.github.com"
:identite_ok

if not exist .git git init -b main || goto echec
git add -A || goto echec
git diff --cached --quiet || git commit -m "GravCraft : premiere version" || goto echec
gh repo create %REPO% %VISIBILITE% --source . --remote origin --push --description "SVG and DXF to GRBL laser G-code (Windows, macOS, Linux)" || goto echec

echo.
echo Envoi de la cle de signature dans les secrets du depot...
gh secret set CARGO_PACKAGER_SIGN_PRIVATE_KEY --repo %REPO% < "%CLE%" || goto echec
echo.
echo Tapez maintenant le MOT DE PASSE de la cle, puis Entree :
gh secret set CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD --repo %REPO% || goto echec

echo.
echo *** Depot pret : https://github.com/%REPO% ***
echo Premiere version : publier.bat 0.1.0
goto fin
:echec
echo.
echo *** ECHEC : lisez le message ci-dessus. ***
:fin
pause
