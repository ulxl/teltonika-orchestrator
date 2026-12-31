//! Signs releases for the in-app updater.
//!   sign_release keygen <private key file>   creates a key and prints the public half
//!   sign_release sign <exe> <version>        writes <exe>.sig with the key from UPDATE_SIGNING_KEY
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::SigningKey;
use rust_app::updater::{sign_release, verify_release};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["keygen", file] => keygen(file),
        ["sign", exe, version] => sign(exe, version),
        _ => Err("usage: sign_release keygen <file> | sign <exe> <version>".to_string()),
    };
    if let Err(e) = result {
        eprintln!("{}", e);
        std::process::exit(1);
    }
}

fn keygen(file: &str) -> Result<(), String> {
    use std::io::Write;
    let key = SigningKey::from_bytes(&rand::random());
    let mut out = std::fs::File::create_new(file).map_err(|e| format!("Cannot create {}: {}", file, e))?;
    out.write_all(STANDARD.encode(key.to_bytes()).as_bytes()).map_err(|e| e.to_string())?;
    println!("{}", STANDARD.encode(key.verifying_key().as_bytes()));
    Ok(())
}

fn sign(exe: &str, version: &str) -> Result<(), String> {
    let secret = std::env::var("UPDATE_SIGNING_KEY").map_err(|_| "UPDATE_SIGNING_KEY is not set")?;
    let bytes: [u8; 32] = STANDARD.decode(secret.trim()).ok().and_then(|b| b.try_into().ok()).ok_or("UPDATE_SIGNING_KEY is not a valid key")?;
    let content = std::fs::read(exe).map_err(|e| format!("Cannot read {}: {}", exe, e))?;
    let signature = sign_release(&SigningKey::from_bytes(&bytes), version, &content);
    // Installed apps would refuse a release signed with another key.
    verify_release(version, &content, &signature).map_err(|_| "UPDATE_SIGNING_KEY does not match the release key in src/updater.rs")?;
    std::fs::write(format!("{}.sig", exe), signature).map_err(|e| e.to_string())
}
