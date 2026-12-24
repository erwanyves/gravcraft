# Verifie le mot de passe de la cle de signature SUR CE PC, puis l'enregistre dans les
# secrets du depot GitHub. Le mot de passe n'est ni affiche, ni ecrit dans un fichier.
# Sortie : 0 = secrets corriges ; 10 = cle neuve (la version est a renvoyer) ; 1 = echec.
param([string]$Cle = (Join-Path $env:USERPROFILE '.gravcraft-cles\gravcraft.key'), [string]$Depot = 'erwanyves/gravcraft')
$ErrorActionPreference = 'Stop'
$racine = Split-Path $PSScriptRoot -Parent
$OutputEncoding = New-Object Text.UTF8Encoding($false)
$variable = 'CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD'

function Demander([string]$invite) {
  $s = Read-Host $invite -AsSecureString
  (New-Object Net.NetworkCredential('', $s)).Password
}

# Signe un fichier d'essai : vrai si le mot de passe ouvre la cle.
function Tester([string]$mot) {
  $essai = Join-Path ([IO.Path]::GetTempPath()) 'gravcraft-essai-signature.txt'
  [IO.File]::WriteAllText($essai, 'essai')
  Remove-Item "$essai.sig" -ErrorAction SilentlyContinue
  Set-Item "env:$variable" $mot
  try {
    cargo packager signer sign --private-key $Cle $essai | Out-Null
    return ($LASTEXITCODE -eq 0) -and (Test-Path "$essai.sig")
  } finally {
    Remove-Item "env:$variable" -ErrorAction SilentlyContinue
    Remove-Item $essai, "$essai.sig" -ErrorAction SilentlyContinue
  }
}

function Envoyer([string]$mot) {
  Write-Host 'Envoi de la cle et de son mot de passe dans les secrets du depot...'
  [IO.File]::ReadAllText($Cle).Trim() | gh secret set CARGO_PACKAGER_SIGN_PRIVATE_KEY --repo $Depot
  if ($LASTEXITCODE -ne 0) { throw 'secret de la cle refuse par GitHub' }
  $mot | gh secret set $variable --repo $Depot
  if ($LASTEXITCODE -ne 0) { throw 'secret du mot de passe refuse par GitHub' }
}

if (-not (Test-Path $Cle)) { Write-Host "Cle privee introuvable : $Cle"; exit 1 }
Write-Host 'La frappe reste masquee. Entree seule = mot de passe oublie.'
for ($i = 1; $i -le 5; $i++) {
  $mot = Demander "Mot de passe de la cle (essai $i sur 5)"
  if (-not $mot) { break }
  if (Tester $mot) {
    Write-Host 'Mot de passe correct.'
    Envoyer $mot
    exit 0
  }
  Write-Host 'Ce mot de passe n''ouvre pas la cle.'
}

# Changer de cle n'est sans consequence que si aucune version n'est publiee : les
# programmes deja installes refuseraient toute mise a jour signee par une autre cle.
$versions = gh release list --repo $Depot --limit 1
if ($LASTEXITCODE -ne 0) { Write-Host 'Impossible de lire les versions publiees.'; exit 1 }
if ($versions) { Write-Host 'Une version est deja publiee : la cle ne peut plus etre changee.'; exit 1 }
Write-Host ''
Write-Host 'Aucune version n''est publiee : une cle neuve peut remplacer celle-ci sans consequence.'
if ((Read-Host 'Creer une cle neuve ? (o/n)') -ne 'o') { exit 1 }
$mot = Demander 'Nouveau mot de passe'
if (-not $mot) { Write-Host 'Mot de passe vide : rien n''est change.'; exit 1 }
if ((Demander 'Le meme, encore une fois') -cne $mot) { Write-Host 'Les deux saisies different : rien n''est change.'; exit 1 }
$date = Get-Date -Format 'yyyyMMdd-HHmmss'
Move-Item $Cle "$Cle.ancienne-$date"
if (Test-Path "$Cle.pub") { Move-Item "$Cle.pub" "$Cle.pub.ancienne-$date" }
Set-Item "env:$variable" $mot
try { cargo packager signer generate --ci --path $Cle } finally { Remove-Item "env:$variable" -ErrorAction SilentlyContinue }
if (-not (Tester $mot)) { Write-Host 'La cle neuve ne signe pas.'; exit 1 }
Envoyer $mot
Copy-Item "$Cle.pub" (Join-Path $racine 'assets/gravcraft.key.pub') -Force
Write-Host "Cle neuve en place : $Cle  (a sauvegarder avec son mot de passe)"
exit 10
