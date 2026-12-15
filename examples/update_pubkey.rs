//! Imprime la llave pública correspondiente a una llave privada existente.
//! Uso: `cargo run --example update_pubkey -- <archivo-llave-privada>`

fn main() {
    let path = std::env::args().nth(1).expect("uso: update_pubkey <archivo-llave-privada>");
    let private = std::fs::read_to_string(&path).expect("no se pudo leer la llave privada");
    match screenscope_core::update::public_key_for(&private) {
        Some(public) => println!("{public}"),
        None => {
            eprintln!("{path} no contiene una llave válida");
            std::process::exit(1);
        }
    }
}
