//! Firma una release y genera su `latest.json` (lo usa el workflow de GitHub).
//! Uso: `UPDATE_SIGNING_KEY=… cargo run --example sign_update -- <instalador.dmg> <versión> <url> <salida.json>`

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dmg, version, url, out] = args.as_slice() else {
        eprintln!("uso: sign_update <instalador.dmg> <versión> <url> <salida.json>");
        std::process::exit(2);
    };
    let key = std::env::var("UPDATE_SIGNING_KEY").unwrap_or_default();
    if key.trim().is_empty() {
        eprintln!("falta la variable UPDATE_SIGNING_KEY");
        std::process::exit(1);
    }
    let installer = std::fs::read(dmg).expect("no se pudo leer el instalador");
    let notes = std::env::var("UPDATE_NOTES").unwrap_or_default();
    let manifest = screenscope_core::update::sign(&key, version, url, &installer, &notes).unwrap_or_else(|e| {
        eprintln!("no se pudo firmar: {e}");
        std::process::exit(1);
    });

    // Comprobación final con la clave pública incluida en la app.
    let public = include_str!("../update-public-key.txt");
    if let Err(e) = manifest.verify(public) {
        eprintln!("la firma no coincide con update-public-key.txt: {e}");
        std::process::exit(1);
    }
    std::fs::write(out, manifest.to_json()).expect("no se pudo escribir latest.json");
    println!("latest.json firmado para v{version} ({})", manifest.sha256);
}
