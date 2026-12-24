"""Produit les dessins de tests/donnees et import.json avec l'application
PYTHON 0.1 (ezdxf, svgelements), pour vérifier l'import Rust.
Deux cas y sont évités, où ces bibliothèques se trompent : un bloc cisaillé
(ezdxf l'approche) et la commande SVG S après T (svgelements).

Usage : python outils/references_import.py <dossier de la version Python>
"""
import json
import os
import sys

import ezdxf

sys.path.insert(0, sys.argv[1])
from laserburn_app.importation import importer                   # noqa: E402
from laserburn_noyau.geometrie import boite, chainer, longueur   # noqa: E402

D = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'tests', 'donnees')
fichiers = {}


def dxf(nom, dessiner, unite=4, version='R2010'):
    doc = ezdxf.new(version)
    doc.header['$INSUNITS'] = unite
    dessiner(doc, doc.modelspace())
    # Dates et identifiants changeants : hors du dépôt.
    ezdxf.options.write_fixed_meta_data_for_testing = True
    doc.saveas(os.path.join(D, nom + '.dxf'))
    fichiers[nom + '.dxf'] = None


def entites(doc, m):
    doc.layers.add('Decoupe', color=1)
    doc.layers.add('Vrai', true_color=0x336699)
    m.add_line((0, 0), (10, 0), dxfattribs={'layer': 'DECOUPE'})
    m.add_line((10, 0), (10, 5), dxfattribs={'layer': 'Decoupe'})
    m.add_circle((20, 20), 5, dxfattribs={'color': 5})
    m.add_arc((50, 20), 8, 300, 45, dxfattribs={'color': 3})
    m.add_arc((50, 50), 8, 10, 200, dxfattribs={'color': 30, 'extrusion': (0, 0, -1)})
    m.add_lwpolyline([(0, 60, 1), (10, 60, -0.4), (25, 70, 0), (5, 80, 0.2)], format='xyb', close=True,
                     dxfattribs={'true_color': 0x123456})
    m.add_polyline2d([(60, 0, 0.5), (80, 0, 0), (80, 20, -0.3)], format='xyb', close=True, dxfattribs={'color': 6})
    m.add_polyline3d([(90, 0, 3), (95, 5, 3), (99, 0, 3)], dxfattribs={'layer': 'Vrai'})
    m.add_open_spline([(0, 0), (5, 19), (19, 20), (25, 3), (40, 10)], dxfattribs={'color': 2})
    m.add_rational_spline([(100, 0), (120, 0), (120, 20), (100, 20)], [1, 3, 1, 2], dxfattribs={'color': 4})
    m.add_ellipse((50, 90), (10, 4), 0.5, dxfattribs={'color': 8})
    m.add_ellipse((90, 90), (-10, 4), 0.3, 1, 4, dxfattribs={'color': 9})
    m.add_ellipse((130, 90), (10, 0), 0.3, 1, 4, dxfattribs={'color': 11, 'extrusion': (0, 0, -1)})


def blocs(doc, m):
    doc.layers.add('V', color=3)
    doc.layers.add('Cache', color=2).off()
    doc.layers.add('Gele', color=2).freeze()
    a = doc.blocks.new('Piece', base_point=(1, 1))
    a.add_line((0, 0), (4, 0), dxfattribs={'color': 0})
    a.add_circle((2, 2), 1)
    a.add_lwpolyline([(0, 0, 0.7), (3, 1)], format='xyb', dxfattribs={'color': 30})
    a.add_line((0, 0), (9, 9), dxfattribs={'layer': 'Cache'})
    b = doc.blocks.new('Ensemble')
    b.add_blockref('Piece', (5, 0), dxfattribs={'rotation': 30, 'xscale': 2, 'yscale': -1, 'color': 0})
    b.add_blockref('Piece', (0, 9))
    m.add_blockref('Ensemble', (50, 50), dxfattribs={'layer': 'V', 'color': 1, 'xscale': 2, 'yscale': 2, 'rotation': -20,
                                                     'column_count': 3, 'row_count': 2, 'column_spacing': 40, 'row_spacing': 60})
    m.add_blockref('Piece', (-20, 0), dxfattribs={'extrusion': (0, 0, -1), 'color': 5})
    m.add_line((0, 0), (9, 9), dxfattribs={'layer': 'Gele'})
    m.add_line((0, 0), (9, 9), dxfattribs={'invisible': 1})


def ecartes(doc, m):
    m.add_text('x')
    m.add_mtext('y')
    m.add_point((0, 0))
    h = m.add_hatch()
    h.paths.add_polyline_path([(0, 0), (9, 0), (9, 9)])
    m.add_line((0, 0, 0), (1, 0, 5))
    m.add_line((0, 0, 7), (30, 0, 7))
    doc.paperspace().add_line((0, 0), (300, 300))


dxf('entites', entites)
dxf('entites_r12', lambda d, m: (m.add_polyline2d([(0, 0, 1), (10, 0, 0), (10, 9, 0)], format='xyb', dxfattribs={'color': 1}),
                                 m.add_circle((5, 5), 2, dxfattribs={'color': 5})), version='R12')
dxf('blocs', blocs)
dxf('ecartes', ecartes)
dxf('pouces', lambda d, m: m.add_circle((2, 2), 1), 1)
dxf('sans_unite', lambda d, m: m.add_circle((2, 2), 1), 0)

SVG = '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" %s>%s</svg>\n'
MM = 'width="120mm" height="80mm" viewBox="0 0 120 80"'
for nom, tete, corps in (
    ('courbes', MM, '''<g fill="none">
<g transform="translate(60 40) rotate(20) scale(3,-1.5)" stroke="red"><path d="M1 2 A9 4 30 1 0 12 9 C1 2 30 4 7 7 Q9 20 3 3 T5 5 C 5 9 8 1 2 9 A5 5 0 0 1 8 8"/></g>
<g transform="skewX(30)" stroke="blue"><circle cx="15" cy="16" r="4"/><ellipse cx="25" cy="6" rx="9" ry="3"/><rect y="50" width="20" height="12" rx="5" ry="2"/></g>
<path stroke="lime" d="m5 70 h10 v5 z l-5 5 M50 50 l3 3 3 -3"/><polygon stroke="#808000" points="100,10 110,10 105,20"/></g>'''),
    ('styles', 'width="10cm" height="50mm" viewBox="0 0 100 50"', '''<style>.a{stroke:#00f;fill:none} rect.b{fill:#ABCDEF}</style>
<defs><rect id="r" width="5" height="5" stroke="red"/><linearGradient id="g"><stop stop-color="red"/><stop offset="1"/></linearGradient></defs>
<symbol id="s" overflow="visible"><circle cx="3" cy="3" r="3" stroke="lime"/></symbol>
<use xlink:href="#r" x="10" y="10" transform="scale(2)"/><use xlink:href="#s" x="60" y="10"/>
<path class="a" d="M0 0 L50 40"/><rect class="b" x="70" y="30" width="8" height="8"/>
<rect x="1" y="30" width="3" height="3" fill="none" stroke="url(#g)"/><g style="stroke:purple;fill:none"><line x1="80" x2="90" y1="5" y2="9"/></g>'''),
    ('ecartes', MM, '''<text x="1" y="9">a</text><image width="3" height="3" xlink:href="absent.png"/>
<g visibility="hidden"><rect width="3" height="3"/></g><rect width="3" height="3" fill="none"/><rect display="none" width="50" height="50"/>
<clipPath id="c"><rect width="9" height="9"/></clipPath><mask id="k"><rect width="9" height="9" fill="white"/></mask>
<rect width="40" height="40" stroke="red" clip-path="url(#c)"/>'''),
    ('sans_unite', 'width="200" height="100"', '<path stroke="red" d="M0 0H96V96"/>'),
    ('pleine_zone', 'width="400mm" height="400mm" viewBox="0 0 400 400"', '<rect width="400" height="400" stroke="red"/>'),
):
    with open(os.path.join(D, nom + '.svg'), 'w', encoding='utf-8', newline='\n') as f:
        f.write(SVG % (tete, corps))
    fichiers[nom + '.svg'] = None

for nom in fichiers:
    r = importer(os.path.join(D, nom), 0.001)
    par = {}
    for c, p in r['traces']:
        par.setdefault(c, []).extend(p)
    fichiers[nom] = {
        'messages': sorted(m[0] for m in r['messages']),
        'couleurs': {c: {'polylignes': len(p), 'boite': boite(p), 'longueur': sum(map(longueur, p)),
                         'trajets': len(chainer(p))} for c, p in par.items()},
        'details': [m[1].get('details') or m[1].get('nombre') for m in r['messages']]}
with open(os.path.join(D, 'import.json'), 'w', encoding='utf-8', newline='\n') as f:
    json.dump(fichiers, f, ensure_ascii=False, indent=1)
for n, v in fichiers.items():
    print(n, v['messages'], v['details'], {c: x['polylignes'] for c, x in v['couleurs'].items()})
