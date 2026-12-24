//! Le noyau Rust rend exactement le G-code et les refus du noyau Python
//! (tests/donnees/reference.json, produit par outils/references.py).

use gravcraft::noyau::calques::Calque;
use gravcraft::noyau::gcode::Machine;
use gravcraft::noyau::geometrie::{chainer, Trajet};
use gravcraft::noyau::{lecteur, programme::produire};
use serde_json::Value;
use std::collections::HashMap;

fn donnees() -> Value {
    serde_json::from_str(include_str!("donnees/reference.json")).unwrap()
}

fn textes(v: &Value) -> Vec<String> {
    serde_json::from_value(v.clone()).unwrap()
}

#[test]
fn meme_gcode_que_le_noyau_python() {
    let d = donnees();
    let cas = d["programmes"].as_array().unwrap();
    assert!(cas.len() > 40);
    for c in cas {
        let nom = &c["nom"];
        let calques: Vec<Calque> = c["calques"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Calque {
                couleur: c["couleur"].as_str().unwrap().into(),
                nom: String::new(),
                vitesse: c["vitesse"].as_f64().unwrap(),
                puissance: c["puissance"].as_f64().unwrap(),
                passes: c["passes"].as_u64().unwrap() as u32,
                actif: c["actif"].as_bool().unwrap(),
                air: c["air"].as_bool().unwrap(),
                present: true,
            })
            .collect();
        let polylignes: HashMap<String, Vec<Trajet>> = serde_json::from_value(c["polylignes"].clone()).unwrap();
        let trajets = polylignes.iter().map(|(k, v)| (k.clone(), chainer(v))).collect();
        let machine: Machine = serde_json::from_value(c["machine"].clone()).unwrap();
        match produire(&calques, &trajets, &machine) {
            Ok(p) => {
                let mut attendu = textes(&c["lignes"]);
                // Seule différence voulue : le nom du programme dans le commentaire de tête.
                attendu[0] = attendu[0].replace("LaserBurn", "GravCraft");
                for (i, (a, b)) in p.lignes.iter().zip(&attendu).enumerate() {
                    assert_eq!(a, b, "{nom}, ligne {}", i + 1);
                }
                assert_eq!(p.lignes.len(), attendu.len(), "{nom}");
                for (cle, v) in [("coupe", p.stats.coupe), ("deplacement", p.stats.deplacement), ("duree", p.stats.duree)] {
                    assert!((c["stats"][cle].as_f64().unwrap() - v).abs() < 1e-6, "{nom} {cle}");
                }
                let avis: Vec<Vec<String>> = p
                    .avertissements
                    .iter()
                    .map(|m| std::iter::once(m.cle.to_string()).chain(m.arguments.iter().map(|a| a.1.clone())).collect())
                    .collect();
                assert_eq!(serde_json::to_value(avis).unwrap(), c["avertissements"], "{nom}");
            }
            Err(e) => {
                let mut cles: Vec<_> = e.iter().map(|m| m.cle.to_string()).collect();
                cles.sort();
                assert_eq!(cles, textes(&c["erreurs"]), "{nom}");
            }
        }
    }
}

#[test]
fn memes_defauts_releves_dans_un_programme_dangereux() {
    let machine = Machine::default();
    for c in donnees()["lectures"].as_array().unwrap() {
        let lignes = textes(&c["lignes"]);
        let l = lecteur::lire(&lignes);
        assert_eq!(l.erreurs.len() as u64, c["erreurs"].as_u64().unwrap(), "{lignes:?}");
        assert_eq!(l.mouvements.len() as u64, c["mouvements"].as_u64().unwrap(), "{lignes:?}");
        let mut defauts: Vec<Vec<String>> = lecteur::controler(&l, &machine, c["mode_laser"].as_bool().unwrap())
            .iter()
            .map(|m| std::iter::once(m.cle.to_string()).chain(m.arguments.iter().map(|a| a.1.clone())).collect())
            .collect();
        defauts.sort();
        assert_eq!(serde_json::to_value(defauts).unwrap(), c["defauts"], "{lignes:?}");
    }
}

#[test]
fn texte_illisible_refuse() {
    for l in ["G1 X", "G1 X1 @", "G1 X1..2", "hello"] {
        assert!(!lecteur::lire(&[l.to_string()]).erreurs.is_empty(), "{l}");
    }
}
