"""Notes des Releases GitHub, en anglais, tirées de historique.txt.

Usage :
  python scripts/notes_releases.py historique.txt v0.14.0
      affiche le libellé anglais de cette version (rien si elle n'y est pas) ;
  python scripts/notes_releases.py historique.txt --sync
      met ces libellés dans les notes de toutes les Releases déjà publiées
      (commande gh, variables GH_TOKEN et GITHUB_REPOSITORY), si elles diffèrent.
"""
import json
import os
import subprocess
import sys
import tempfile

LANGS = ("en", "fr", "de", "es", "it")


def english(fields):
    """Libellé « en: … », sinon le premier champ sans langue (comme GravCraft)."""
    plain = None
    for field in (f.strip() for f in fields):
        if not field:
            continue
        code, sep, text = field.partition(": ")
        if sep and code == "en":
            return text.strip()
        if not (sep and code in LANGS) and plain is None:
            plain = field
    return plain or ""


def versions(path):
    """[(version, libellé anglais)], la plus récente en tête."""
    out = []
    with open(path, encoding="utf-8-sig") as f:
        for line in f:
            parts = line.rstrip("\r\n").split("\t")
            if len(parts) >= 2 and parts[0].strip():
                out.append((parts[0].strip(), english(parts[1:])))
    return out


def gh(*args):
    return subprocess.run(["gh", *args], capture_output=True, text=True)


def sync(history):
    repo = os.environ["GITHUB_REPOSITORY"]
    rows = versions(history)
    changed = 0
    for i, (version, label) in enumerate(rows):
        tag = f"v{version}"
        shown = gh("release", "view", tag, "--json", "body")
        if shown.returncode != 0:
            print(f"{tag} : pas de Release, ignorée")
            continue
        body = label
        if i + 1 < len(rows):
            previous = f"v{rows[i + 1][0]}"
            body += f"\n\n**Full Changelog**: https://github.com/{repo}/compare/{previous}...{tag}"
        if json.loads(shown.stdout).get("body", "").strip() == body.strip():
            continue
        with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".md", delete=False) as f:
            f.write(body + "\n")
        done = gh("release", "edit", tag, "--notes-file", f.name)
        os.unlink(f.name)
        if done.returncode != 0:
            sys.exit(f"{tag} : {done.stderr.strip()}")
        print(f"{tag} : notes mises à jour")
        changed += 1
    print(f"{changed} Release(s) mise(s) à jour")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    history, what = sys.argv[1], sys.argv[2]
    if what == "--sync":
        sync(history)
    else:
        wanted = what.lstrip("v")
        print(next((label for version, label in versions(history) if version == wanted), ""))
