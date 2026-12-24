//! Import SVG et DXF, comparé à celui de l'application Python 0.1
//! (tests/donnees/import.json, produit par outils/references_import.py).

use gravcraft::noyau::calques::Coupe;
use gravcraft::document::Document;
use gravcraft::import::importer;
use gravcraft::noyau::geometrie::{boite, chainer, longueur, Trajet};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn donnee(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/donnees").join(nom)
}

fn temporaire(nom: &str, contenu: &[u8]) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("gravcraft-{}-{nom}", std::process::id()));
    std::fs::write(&chemin, contenu).unwrap();
    chemin
}

#[test]
fn meme_geometrie_que_l_import_python() {
    let reference: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("donnees/import.json")).unwrap();
    let mut ecarts = Vec::new();
    for (nom, attendu) in &reference {
        let r = importer(&donnee(nom), 0.001, 1.0).unwrap();
        let mut messages: Vec<_> = r.messages.iter().map(|m| m.cle).collect();
        messages.sort();
        if serde_json::to_value(&messages).unwrap() != attendu["messages"] {
            ecarts.push(format!("{nom} : messages {messages:?}, attendus {}", attendu["messages"]));
        }
        let mut par: BTreeMap<String, Vec<Trajet>> = BTreeMap::new();
        for (c, p) in r.traces {
            par.entry(c).or_default().extend(p);
        }
        let couleurs = attendu["couleurs"].as_object().unwrap();
        if par.keys().collect::<Vec<_>>() != couleurs.keys().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>() {
            ecarts.push(format!("{nom} : couleurs {:?}, attendues {:?}", par.keys(), couleurs.keys()));
            continue;
        }
        for (c, p) in &par {
            let a = &couleurs[c];
            let b = boite(p).unwrap();
            let v: Vec<f64> = serde_json::from_value(a["boite"].clone()).unwrap();
            let proche = |x: f64, y: f64, tol: f64| (x - y).abs() <= tol;
            let l: f64 = p.iter().map(|t| longueur(t)).sum();
            let la = a["longueur"].as_f64().unwrap();
            if !([b.0, b.1, b.2, b.3].iter().zip(&v).all(|(x, y)| proche(*x, *y, 0.01)) && proche(l, la, 0.02 + la * 2e-4))
                || p.len() as u64 != a["polylignes"].as_u64().unwrap()
                || chainer(p).len() as u64 != a["trajets"].as_u64().unwrap()
            {
                ecarts.push(format!("{nom} {c} : {} polylignes, {b:?}, {l:.3} ; attendu {a}", p.len()));
            }
        }
    }
    assert!(ecarts.is_empty(), "\n{}", ecarts.join("\n"));
}

#[test]
fn fichiers_refuses() {
    for (nom, contenu, cle) in [
        ("a.svg", "<svg", "import_illisible"),
        ("b.svg", "<html/>", "import_pas_svg"),
        ("a.dxf", "nimporte quoi", "import_illisible"),
        ("b.dxf", "", "import_illisible"),
        ("c.dxf", "AutoCAD Binary DXF\r\n\u{1a}\0", "dxf_binaire"),
        ("d.dxf", "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\nabc\n0\nENDSEC\n0\nEOF\n", "import_illisible"),
        ("e.dxf", "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\nnan\n11\n5\n0\nENDSEC\n0\nEOF\n", "import_non_fini"),
        ("a.png", "", "import_format"),
    ] {
        let chemin = temporaire(nom, contenu.as_bytes());
        assert_eq!(importer(&chemin, 0.01, 1.0).unwrap_err().cle, cle, "{nom}");
        std::fs::remove_file(chemin).unwrap();
    }
    assert_eq!(importer(Path::new("absent.svg"), 0.01, 1.0).unwrap_err().cle, "import_illisible");
}

#[test]
fn dxf_tronque_signale() {
    let entier = std::fs::read_to_string(donnee("entites.dxf")).unwrap();
    let coupe = entier.rfind("ELLIPSE").unwrap();
    let chemin = temporaire("tronque.dxf", entier[..coupe].as_bytes());
    let r = importer(&chemin, 0.01, 1.0).unwrap();
    std::fs::remove_file(chemin).unwrap();
    assert!(r.messages.iter().any(|m| m.cle == "dxf_tronque"));
}

#[test]
fn bloc_qui_se_contient_ne_boucle_pas() {
    let b = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n0\nLINE\n11\n1\n0\nINSERT\n2\nA\n0\nENDBLK\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nA\n0\nENDSEC\n0\nEOF\n";
    let chemin = temporaire("boucle.dxf", b.as_bytes());
    let r = importer(&chemin, 0.01, 1.0).unwrap();
    std::fs::remove_file(chemin).unwrap();
    assert!(r.messages.iter().any(|m| m.cle == "dxf_ecartes"));
}

#[test]
fn trace_svg_mal_forme_signale() {
    let chemin = temporaire(
        "mal.svg",
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="9mm" height="9mm"><path stroke="red" d="M0 0 L5 5 L oups"/></svg>"#,
    );
    let r = importer(&chemin, 0.01, 1.0).unwrap();
    std::fs::remove_file(chemin).unwrap();
    assert!(r.messages.iter().any(|m| m.cle == "svg_partiel"), "{:?}", r.messages);
}

#[test]
fn echelle_position_et_zone() {
    let zone = (400.0, 400.0);
    // Aux dimensions exactes de la zone : accepté, sans déplacement.
    let d = Document::ouvrir(&donnee("pleine_zone.svg"), zone, &Coupe::default()).unwrap();
    assert!(d.dans_zone(zone) && d.messages.is_empty(), "{:?}", d.messages);

    let mut d = Document::ouvrir(&donnee("sans_unite.dxf"), zone, &Coupe::default()).unwrap();
    assert!(d.sans_unite);
    let points = |d: &Document| d.trajets().values().flatten().map(Vec::len).sum::<usize>();
    let n = points(&d);
    d.calques[0].vitesse = 123.0;
    d.position = (7.0, 8.0);
    d.recharger(10.0, 25.4).unwrap();
    assert!((d.taille.0 - 508.0).abs() < 0.03, "{:?}", d.taille);
    assert!(points(&d) > 4 * n); // courbe recalculée, pas étirée
    assert_eq!((d.position, d.calques[0].vitesse), ((7.0, 8.0), 123.0));
    assert!(!d.dans_zone(zone));

    // Fichier disparu : le document reste tel qu'il était.
    d.chemin = "absent.dxf".into();
    let avant = d.clone();
    assert!(d.relire(&Coupe::default()).is_err());
    assert_eq!(d, avant);

    // Hors zone : ramené à l'origine, et dit.
    let d = Document::ouvrir(&donnee("sans_unite.dxf"), (2.5, 2.5), &Coupe::default()).unwrap();
    assert_eq!(d.position, (0.0, 0.0));
    assert!(d.messages.iter().any(|m| m.cle == "dessin_deplace"));
}

/// Bloc tourné dans un bloc étiré : la forme est cisaillée. Attendu calculé
/// par produit de matrices.
#[test]
fn bloc_cisaille_exact() {
    let b = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nP\n10\n1\n20\n1\n0\nLINE\n10\n0\n20\n0\n11\n4\n21\n0\n0\nENDBLK\n\
             0\nBLOCK\n2\nE\n0\nINSERT\n2\nP\n10\n5\n50\n30\n41\n2\n42\n-1\n0\nENDBLK\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nE\n10\n50\n20\n50\n50\n-20\n41\n3\n42\n2\n70\n3\n71\n2\n44\n40\n45\n60\n0\nENDSEC\n0\nEOF\n";
    let chemin = temporaire("cisaille.dxf", b.as_bytes());
    let r = importer(&chemin, 0.01, 1.0).unwrap();
    std::fs::remove_file(chemin).unwrap();
    let pls: Vec<Trajet> = r.traces.into_iter().flat_map(|t| t.1).collect();
    let b = boite(&pls).unwrap();
    for (x, y) in [(b.0, 57.71142), (b.1, 19.54652), (b.2, 175.67534), (b.3, 103.69847)] {
        assert!((x - y).abs() < 2e-4, "{b:?}");
    }
    assert!((pls.iter().map(|t| longueur(t)).sum::<f64>() - 133.62634).abs() < 1e-3);
}
