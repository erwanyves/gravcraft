# Ajoute « version<TAB>notes » en tete de historique.txt (affiche dans l'aide de GravCraft),
# puis regenere CHANGELOG.md (le meme historique en anglais, affiche sur GitHub).
param([Parameter(Mandatory = $true)][string]$Version, [string]$Notes = '')
$ErrorActionPreference = 'Stop'
$root = Join-Path $PSScriptRoot '..'
$path = Join-Path $root 'historique.txt'
$old = @()
if (Test-Path $path) { $old = [IO.File]::ReadAllLines($path, [Text.Encoding]::UTF8) }
$notes = ($Notes -split '\s+' | Where-Object { $_ }) -join ' '
# Ligne deja traduite pour cette version (« en: ...<TAB>fr: ... ») : on la garde.
$translated = $old | Where-Object { ($_.Split("`t")[0].Trim() -eq $Version) -and ($_ -match "`ten: ") } | Select-Object -First 1
$first = if ($translated) { $translated.TrimEnd() } else { "$Version`t$notes" }
$lines = @($first) + ($old | Where-Object { $_.Trim() -and ($_.Split("`t")[0].Trim() -ne $Version) })
$utf8 = New-Object Text.UTF8Encoding($false)
[IO.File]::WriteAllText($path, (($lines -join "`n") + "`n"), $utf8)

# CHANGELOG.md : meme format que « Publier GravCraft » (outils/publier, fonction changelog).
$repo = 'https://github.com/erwanyves/gravcraft'
$dates = @{}
git -C $root for-each-ref 'refs/tags/v*' '--format=%(refname:short) %(creatordate:short)' | ForEach-Object {
  $p = $_.Split(' ')
  if ($p.Count -ge 2) { $dates[$p[0].Substring(1)] = $p[1].Trim() }
}
$dates[$Version] = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd')
$dash = [string][char]0x2013
$out = "# Changelog`n`nAll versions of GravCraft, newest first. Installers are on the [Releases]($repo/releases) page.`n`n" +
  "<!-- Generated from historique.txt by `"Publier GravCraft`" (or publier.bat) at each release: do not edit by hand. -->`n"
foreach ($line in $lines) {
  $fields = $line.Split("`t")
  $v = $fields[0].Trim()
  if (-not $v -or $fields.Count -lt 2) { continue }
  $english = $null
  $plain = $null
  foreach ($f in $fields[1..($fields.Count - 1)]) {
    $f = $f.Trim()
    if (-not $f) { continue }
    if ($f.StartsWith('en: ')) { $english = $f.Substring(4).Trim(); break }
    if (-not ($f -cmatch '^(fr|de|es|it): ') -and -not $plain) { $plain = $f }
  }
  $label = if ($english) { $english } elseif ($plain) { $plain } else { '' }
  $title = "## [$v]($repo/releases/tag/v$v)"
  if ($dates.ContainsKey($v)) { $title += " $dash " + $dates[$v] }
  $out += "`n$title`n`n$label`n"
}
[IO.File]::WriteAllText((Join-Path $root 'CHANGELOG.md'), $out, $utf8)
