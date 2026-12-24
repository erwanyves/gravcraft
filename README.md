# GravCraft

Cut and engrave with a GRBL diode laser: open an SVG or DXF drawing, set one layer per color, check the path, export the G-code. Native application for Windows, macOS and Linux, in English and French.

![GravCraft](assets/apercu.png)

## Features

- **SVG and DXF import** at real size, with a clear message for anything that cannot be converted (texts, images…).
- **Placement**: drag, resize, rotate, flip or align the drawing, with the mouse or exact values.
- **One layer per color**, plus your own layers: select outlines and move them from one layer to another. For each layer: power, speed, passes, order, laser mode (M4 dynamic or M3 constant), output on or off.
- **Checked G-code**: every program is read back before it is shown or saved. GravCraft refuses to export if the beam could stay on during a rapid move or if the job leaves the work area.
- **Preview of the real path**, read from the G-code itself, with a player to follow the job. The estimated time follows GRBL's own planner, using your machine's accelerations.
- **Projects**: one `.gravcraft` file holds the drawing, the layers, the machine and your notes. Reopened, it gives back exactly the same G-code. Unsaved work is recovered after a crash.
- **Material library**, default layer settings, and several machines.

GravCraft does not drive the laser: send the exported file with your usual GRBL sender. **Never leave a running laser unattended, and always wear suitable eye protection.**

## Build

Install [Rust](https://rustup.rs), then:

```
cargo run --release
```

On Linux: `sudo apt install libgtk-3-dev libxkbcommon-dev libgl1-mesa-dev`.

On Windows, `compiler.bat` builds the application and `creer-installeur.bat` builds its installer.

## Publier (en français)

| Fichier | Rôle |
| --- | --- |
| `compiler.bat` | Compile `target\release\gravcraft.exe` |
| `creer-installeur.bat` | Construit l'installeur Windows dans `dist` |
| `premiere-publication.bat` | Une seule fois : clé de signature, dépôt GitHub, secrets |
| `publier.bat 0.2.0 "Ce qui change"` | Tests, version, envoi ; GitHub construit les installeurs |
| `compiler-publier.bat` | Compile « Publier GravCraft.exe », la même chose avec une fenêtre |
| `republier.bat 0.2.0` | Relance la construction d'une version qui a échoué |

Les cases Windows, Linux et macOS sont dans `publication.json`.

## License

LGPL-2.1-only, see [LICENSE](LICENSE).
