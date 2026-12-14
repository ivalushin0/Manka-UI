//! Offline component.json signer.
//!
//! Usage: `cargo run -p manka-core --example sign_manifest -- <path/to/component.json>`
//!
//! The raw 32-byte Ed25519 seed is read from `MANKA_MANIFEST_KEY` (hex) or
//! `%USERPROFILE%\.manka\manifest-signing.key`. The private key is never part
//! of the repository.

use std::path::PathBuf;

use manka_core::manifest::ComponentManifest;

fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: sign_manifest <component.json>")?;
    let key_hex = match std::env::var("MANKA_MANIFEST_KEY") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => {
            let home = std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .map_err(|_| "USERPROFILE is not set")?;
            std::fs::read_to_string(
                PathBuf::from(home)
                    .join(".manka")
                    .join("manifest-signing.key"),
            )
            .map_err(|e| format!("manifest-signing.key: {e}"))?
        }
    };
    let bytes = hex::decode(key_hex.trim()).map_err(|e| format!("key hex: {e}"))?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "manifest signing key must be 32 bytes".to_string())?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut manifest: ComponentManifest =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    manifest.signature = None;
    let public = hex::encode(
        ed25519_dalek::SigningKey::from_bytes(&seed)
            .verifying_key()
            .to_bytes(),
    );
    manifest.sign_with_seed(&seed);
    let out = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{out}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("signed {} with key {public}", path.display());
    Ok(())
}
