fn main() {
    // Mises à jour : seulement si la clé publique existe (premiere-publication.bat).
    println!("cargo:rustc-check-cfg=cfg(cle_publique)");
    println!("cargo:rerun-if-changed=assets/gravcraft.key.pub");
    if std::fs::read_to_string("assets/gravcraft.key.pub").is_ok_and(|c| c.trim().len() > 40) {
        println!("cargo:rustc-cfg=cle_publique");
    }
    // Icône de gravcraft.exe (Explorateur, barre des tâches, raccourcis).
    println!("cargo:rerun-if-changed=assets/gravcraft.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/gravcraft.ico");
        res.set("FileDescription", "GravCraft");
        res.set("ProductName", "GravCraft");
        if let Err(erreur) = res.compile() {
            println!("cargo:warning=Icône non intégrée : {erreur}");
        }
    }
}
