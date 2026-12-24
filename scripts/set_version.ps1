# Met la version de GravCraft dans Cargo.toml (premiere ligne « version = ... »).
param([Parameter(Mandatory = $true)][string]$Version)
$ErrorActionPreference = 'Stop'
$path = Join-Path $PSScriptRoot '..\Cargo.toml'
$text = [IO.File]::ReadAllText($path)
$pattern = [regex]'(?m)^version = "[^"]*"'
if (-not $pattern.IsMatch($text)) { throw 'Ligne version introuvable dans Cargo.toml' }
[IO.File]::WriteAllText($path, $pattern.Replace($text, "version = `"$Version`"", 1))
