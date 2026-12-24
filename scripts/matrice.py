"""Choisit les systèmes à construire d'après publication.json (cases de « Publier GravCraft »).

Usage : python scripts/matrice.py publication.json [macos,linux]   -> écrit « matrice=[...] » pour $GITHUB_OUTPUT
Le second argument, s'il n'est pas vide, remplace les cases de publication.json
(lancement manuel, par exemple pour compléter une version avec macOS).
"""
import json
import pathlib
import sys

# système -> machine GitHub et formats cargo-packager
SYSTEMES = {
    "windows": {"os": "windows-latest", "formats": "nsis"},
    # Apple Silicon ; « app » sert aux mises à jour. GitHub manque parfois de ces machines
    # (« job was not acquired ») : décocher macOS pour publier sans lui.
    "macos": {"os": "macos-latest", "formats": "dmg,app"},
    # glibc ancienne = compatible avec plus de distributions
    "linux": {"os": "ubuntu-22.04", "formats": "deb,appimage"},
}

fichier = pathlib.Path(sys.argv[1])
choix = json.loads(fichier.read_text(encoding="utf-8")) if fichier.is_file() else {}
demande = sys.argv[2].strip().lower() if len(sys.argv) > 2 else ""
if demande:
    noms = {n.strip() for n in demande.split(",") if n.strip()}
    choix = {nom: nom in noms for nom in SYSTEMES} | {n: True for n in noms}
inconnus = set(choix) - set(SYSTEMES)
if inconnus:
    sys.exit(f"système inconnu dans {fichier.name} : {', '.join(sorted(inconnus))}")
# Sans fichier : Windows et Linux.
matrice = [m for nom, m in SYSTEMES.items() if choix.get(nom, nom != "macos")]
if not matrice:
    sys.exit(f"aucun système coché dans {fichier.name}")
print(f"matrice={json.dumps(matrice)}")
print("systèmes : " + ", ".join(m["os"] for m in matrice), file=sys.stderr)
