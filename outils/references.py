"""Produit tests/donnees/reference.json avec le noyau PYTHON, qui fait foi.

Usage : python outils/references.py <dossier contenant laserburn_noyau>
À relancer seulement si le noyau Python change ; `cargo test` vérifie ensuite
que le noyau Rust rend exactement le même G-code et les mêmes refus.
"""
import json
import math
import os
import random
import sys

sys.path.insert(0, sys.argv[1])
from laserburn_noyau.geometrie import chainer                    # noqa: E402
from laserburn_noyau.gcode import MACHINE_DEFAUT                 # noqa: E402
from laserburn_noyau.lecteur_gcode import controler, lire        # noqa: E402
from laserburn_noyau.programme import produire                   # noqa: E402

h = random.Random(20261223)


def cercle(x, y, r, n=24):
    p = [(x + r * math.cos(2 * math.pi * i / n),
          y + r * math.sin(2 * math.pi * i / n)) for i in range(n)]
    return p + [p[0]]


def rectangle(x, y, l, H):
    return [(x, y), (x + l, y), (x + l, y + H), (x, y + H), (x, y)]


def segments(pl):
    s = [[a, b] if h.random() < .5 else [b, a] for a, b in zip(pl, pl[1:])]
    h.shuffle(s)
    return s


def hasard(n):
    r = []
    for _ in range(n):
        x, y, g = h.uniform(40, 360), h.uniform(40, 360), h.random()
        if g < .3:
            r.append(cercle(x, y, h.uniform(1, 30)))
        elif g < .6:
            r.extend(segments(rectangle(x, y, h.uniform(1, 38), h.uniform(1, 38))))
        else:
            r.append([(x + h.uniform(-39, 39), y + h.uniform(-39, 39))
                      for _ in range(h.randint(2, 9))])
    return r


def calque(couleur, **k):
    return dict({'couleur': couleur, 'vitesse': 1000.0, 'puissance': 20.0,
                 'passes': 1, 'actif': True, 'air': False}, **k)


R, B = '#FF0000', '#0000FF'
plaque = [rectangle(5, 5, 110, 70)] + [cercle(x, y, 3) for x in (14, 106) for y in (14, 66)]
cas = [
    ('plaque', [calque(B, puissance=12.5, air=True), calque(R, passes=3, vitesse=333.0)],
     {R: plaque, B: [[(30, 40), (60, 20), (90, 40)]]}, {}),
    ('T', [calque(R)], {R: [[(0, 0), (10, 0)], [(10, 0), (20, 0)], [(10, 0), (10, 10)]]}, {}),
    ('murs', [calque(R)], {R: segments(rectangle(10, 10, 20, 20)) + segments(rectangle(30, 10, 20, 20))}, {}),
    ('imbriques', [calque(R)], {R: [cercle(100, 100, r) for r in (50, 10, 30, 20, 40)]}, {'mode_puissance': 'M3', 'annuler_g92': True, 's_max': 255}),
    ('hors zone', [calque(R)], {R: [[(0, 0), (400.01, 0)]]}, {}),
    ('hors zone negatif', [calque(R)], {R: [[(-0.5, 0), (4, 0)]]}, {}),
    ('hors zone inactif', [calque(R, actif=False), calque(B)], {R: [[(0, 0), (900, 0)]], B: [[(0, 0), (9, 9)]]}, {}),
    ('rien', [calque(R, actif=False)], {R: [[(0, 0), (4, 0)]]}, {}),
    ('puissance', [calque(R, puissance=101.0)], {R: [[(0, 0), (4, 0)]]}, {}),
    ('vitesse', [calque(R, vitesse=0.0)], {R: [[(0, 0), (4, 0)]]}, {}),
    ('passes', [calque(R, passes=101)], {R: [[(0, 0), (4, 0)]]}, {}),
    ('machine', [calque(R)], {R: [[(0, 0), (4, 0)]]}, {'s_max': 0}),
    ('minuscule', [calque(R)], {R: [[(1, 1), (1.0001, 1), (1.0004, 1), (1.0008, 1)]]}, {}),
    ('presque joint', [calque(R)], {R: [[(1, 1), (5, 1)], [(5.009, 1), (9, 1)], [(9.02, 1), (12, 1)]]}, {}),
]
for i in range(30):
    cas.append(('hasard %d' % i, [calque(R, puissance=round(h.uniform(1, 100), 1), passes=h.randint(1, 3)), calque(B)],
                {R: hasard(h.randint(1, 40)), B: hasard(h.randint(0, 15))},
                {'s_max': h.choice([255, 1000, 10000])}))

programmes = []
for nom, calques, pls, m in cas:
    machine = dict(MACHINE_DEFAUT, **m)
    r = produire(calques, {c: chainer(p) for c, p in pls.items()}, machine)
    programmes.append({
        'nom': nom, 'calques': calques, 'polylignes': pls,
        'machine': {k: machine[k] for k in ('s_max', 'largeur', 'hauteur', 'vitesse_deplacement', 'mode_puissance', 'annuler_g92')},
        'lignes': r['lignes'], 'erreurs': sorted(e[0] for e in r['erreurs']),
        'avertissements': [[a[0], a[1]['couleur'], str(a[1]['jonctions'])] for a in r['avertissements']],
        'stats': r['stats']})

DEBUT = ['G21 G90 G54', 'M5']
mauvais = [
    ['M4', 'G1 X1 Y1 F100'], ['M4 S0', 'G0 X1 S100', 'M5'], ['M4 S0', 'G1 X5 S500', 'M5'],
    ['M4 S0', 'G1 X5 S5000 F100', 'M5'], ['M4 S0', 'G1 X500 S5 F100', 'M5'],
    ['M4 S0', 'G1 X5 S5 F100', 'M8', 'M5', 'M9'], ['M3 S0', 'G1 X5 S5 F100'],
    ['M8', 'G0 X1 Y1 S0'], ['G91', 'G0 X1'], ['G20'], ['G2 X1 Y1 I1'], ['X5 Y5'],
    ['G0 X-1 S0'], ['M4 S0', 'G1 X1 F100', 'M5', 'M9'], ['(M4 S5) G0 X1 S0 ; M3 S9', 'N5 G0 X2 Y3 S0', '$H'],
    ['M4 S0', 'G1 X1 S10 F100', 'X2', 'G0 X3', 'X4', 'M5'],
]
lectures = []
for p in mauvais:
    p = (DEBUT + p) if p[0] != 'X5 Y5' else p
    for grbl in (False, True):
        l = lire(p)
        lectures.append({'lignes': p, 'mode_laser': grbl, 'erreurs': len(l['erreurs']),
                         'mouvements': len(l['mouvements']),
                         'defauts': sorted(['controle_' + c, str(a['ligne']), str(a['nombre'])]
                                           for c, a in controler(l, MACHINE_DEFAUT, grbl))})

sortie = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'tests', 'donnees', 'reference.json')
with open(sortie, 'w', encoding='utf-8', newline='\n') as f:
    json.dump({'programmes': programmes, 'lectures': lectures}, f, ensure_ascii=False)
print(len(programmes), 'programmes,', len(lectures), 'lectures,', sum(1 for p in programmes if p['erreurs']), 'refus')
