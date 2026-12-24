# GravCraft : règles pour les modifications

Application Rust (eframe/egui 0.32) pour lasers à diode sous GRBL. Yves compile avec `compiler.bat` (résultat dans `compilation.log`) et publie avec `publier.bat <version> "<notes>"` ou « Publier GravCraft.exe ». Le flux est celui de Papier. Les commentaires du code sont en français, le README est en anglais.

## Sécurité du G-code (obligatoire)

- `noyau::programme::produire` est la seule façon d'obtenir un programme : il génère le G-code puis le RELIT, et refuse au moindre doute (faisceau allumé pendant un déplacement rapide, sortie de zone, unité ou mode absents). Ne jamais écrire un fichier sans passer par lui.
- L'aperçu montre le parcours relu dans le G-code, pas le dessin d'origine.
- Un calcul périmé (dessin ou réglage modifié depuis) n'est ni affiché ni exporté.
- Le noyau est un portage du noyau Python de l'atelier FreeCAD. `tests/reference.rs` compare les programmes ligne à ligne ; les données viennent de `outils/references.py` et `outils/references_import.py`. Tout changement voulu du G-code se décide avec Yves, puis se reporte des deux côtés.

## Projets (`src/projet.rs`)

- Critère de la 0.2 : un projet rouvert redonne exactement le même G-code. Tout ce qui influe sur le G-code doit donc être dans le fichier (et dans `Etat` et `Instantane` de `app.rs`), et `projet_rouvert_meme_gcode` doit le couvrir.
- Tout champ lu est vérifié : la couleur d'un calque finit dans un commentaire du G-code. Un champ absent se refuse, il ne se remplace pas en silence.
- Changement que les versions précédentes liraient mal : augmenter `VERSION`, et continuer à lire les anciens fichiers.
- La fenêtre doit TOUJOURS pouvoir se fermer : la question « enregistrer ? » cède à la seconde demande de fermeture, avec une copie de secours.
- La durée (`noyau/duree.rs`) suit le planificateur de GRBL 1.1. Elle n'existe pas dans le noyau Python ; `Statistiques::duree`, sans accélérations, reste pour la comparaison.

## Langues

Textes dans `src/locales/fr.json` et `src/locales/en.json` : mêmes clés, mêmes `{noms}`. `GRAVCRAFT_LANG=en` force une langue.

## Historique des versions

`historique.txt`, une ligne par version, la plus récente en tête, champs séparés par des tabulations :

```
0.2.0<TAB>en: …<TAB>fr: …
```

Ajouter la ligne traduite avant de proposer une publication ; toujours fournir le champ `en:`. `CHANGELOG.md` est généré : ne pas le modifier à la main.

## Mises à jour signées

Clé privée dans `%USERPROFILE%\.gravcraft-cles\gravcraft.key`, jamais dans le projet. Clé publique dans `assets/gravcraft.key.pub`, déposée par `premiere-publication.bat` ; sans elle, `build.rs` désactive la recherche de mises à jour. Garder cargo-packager en 0.11.8 (modèle NSIS lié à cette version).

## Vérifier sans Windows

`cargo test` sous Linux, puis `cargo build --release --target x86_64-pc-windows-gnu` (avec `gcc-mingw-w64-x86-64`).

## Nom de l'application

GravCraft, choisi par Yves le 23 décembre 2026 ; tout s'appelait LaserBurn avant. L'atelier FreeCAD est dans `FreeCAD\v26-3\Mod\GravCraft`, son noyau Python s'appelle `gravcraft_noyau`. `version-python\`, archive de la première version, garde les anciens noms : `outils/references*.py` s'en servent. Après la première version publiée, ne plus changer l'identifiant `be.yvesg.gravcraft`, le nom du produit ni l'adresse du dépôt : les mises à jour en dépendent.
