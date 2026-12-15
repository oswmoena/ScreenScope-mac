//! Genera el par de llaves para firmar las actualizaciones.
//! Uso: `cargo run --example update_keygen -- <archivo-llave-privada>`
//!
//! - Escribe la llave privada (base64) en el archivo indicado, con permisos 600.
//! - Imprime la llave pública (base64), que va en `update-public-key.txt`.
//!
//! Normalmente se usa a través de `scripts/setup-update-key.sh`.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;

use base64::Engine;

fn main() {
    let path = std::env::args().nth(1).expect("uso: update_keygen <archivo-llave-privada>");
    if std::path::Path::new(&path).exists() {
        panic!("{path} ya existe: no se sobrescribe una llave existente");
    }
    let mut seed = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut seed))
        .expect("no se pudo leer /dev/urandom");
    let private = base64::engine::general_purpose::STANDARD.encode(seed);
    std::fs::write(&path, &private).expect("no se pudo escribir la llave privada");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("no se pudieron ajustar permisos");
    let public = screenscope_core::update::public_key_for(&private).expect("llave recién generada válida");
    println!("{public}");
}
