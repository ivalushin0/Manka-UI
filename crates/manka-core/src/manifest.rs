//! Signed component manifests (`component.json`).
//!
//! A manifest describes where a component comes from, how its version is
//! selected, what executable runs and which binary is the integrity anchor.
//! Built-in manifests are embedded in the binary **and** verified with an
//! Ed25519 signature on every load. The private signing key never enters the
//! repository (`~/.manka/manifest-signing.key` in development, a release secret
//! in CI); only the public key below is embedded.
//!
//! The signature covers a deterministic JSON serialization of the manifest
//! with the `signature` field removed, so reformatting the file does not break
//! it but any change to a URL, repository, asset pattern or versioning rule
//! does.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

/// Hex-encoded 32-byte Ed25519 public key of the Manka release manifest key.
pub const MANIFEST_PUBLIC_KEY_HEX: &str =
    "5c92585fb2d033b19fede5732617841d7e7f8b8c249fff08bf4116e145465ba5";
pub const MANIFEST_KEY_ID: &str = "manka-2026";
pub const MANIFEST_ALGORITHM: &str = "ed25519";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Provider {
    /// GitHub codeload zip of a branch, pinned by resolving its full commit.
    ZipBundle {
        repo: String,
        branch: String,
        /// Path prefix inside the archive to extract (e.g. `zapret-winws/`).
        root: String,
    },
    /// A GitHub release asset. Patterns are tried in order; `*` is a wildcard.
    GithubReleaseAsset {
        repo: String,
        asset_patterns: Vec<String>,
    },
    /// A component placed manually by the user; Manka only detects it.
    Local,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Versioning {
    /// Version is the first 12 hex chars of the branch head commit.
    BundleMaster {
        fingerprint_from: String,
    },
    /// Version is the release tag; the asset digest is verified before install.
    GithubRelease,
    Local,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InstallSpec {
    /// Expected main executable filename (searched recursively when nested).
    pub target: String,
    #[serde(default)]
    pub preserve: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RunSpec {
    pub exe: String,
    pub args_template: String,
    pub working_dir: String,
    pub elevation: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct HealthSpec {
    pub process: String,
    #[serde(default)]
    pub probe: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UpdateSpec {
    #[serde(default = "default_update_interval")]
    pub interval_hours: u32,
}

impl Default for UpdateSpec {
    fn default() -> Self {
        Self {
            interval_hours: default_update_interval(),
        }
    }
}

fn default_update_interval() -> u32 {
    6
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ManifestSignature {
    pub algorithm: String,
    pub key_id: String,
    /// Hex-encoded 64-byte Ed25519 signature over [`ComponentManifest::signing_bytes`].
    pub value: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ComponentManifest {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub arch: Vec<String>,
    pub provider: Provider,
    pub versioning: Versioning,
    pub install: InstallSpec,
    pub run: RunSpec,
    pub health: HealthSpec,
    #[serde(default)]
    pub update: UpdateSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<ManifestSignature>,
}

impl ComponentManifest {
    /// Deterministic bytes covered by the signature: the manifest JSON with
    /// `signature` omitted, in struct field order.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut unsigned = self.clone();
        unsigned.signature = None;
        serde_json::to_vec(&unsigned).expect("manifest serializes")
    }

    /// Sign in place with a raw 32-byte Ed25519 seed. Only used by the offline
    /// signing tool and tests; the app itself only verifies.
    pub fn sign_with_seed(&mut self, seed: &[u8; 32]) {
        let signing_key = SigningKey::from_bytes(seed);
        let signature = signing_key.sign(&self.signing_bytes());
        self.signature = Some(ManifestSignature {
            algorithm: MANIFEST_ALGORITHM.into(),
            key_id: MANIFEST_KEY_ID.into(),
            value: hex::encode(signature.to_bytes()),
        });
    }

    pub fn verify(&self) -> Result<(), String> {
        let public = hex::decode(MANIFEST_PUBLIC_KEY_HEX)
            .map_err(|e| format!("manifest public key: {e}"))?;
        verify_with_key(&self.signing_bytes(), self.signature.as_ref(), &public)
    }

    pub fn verify_with_public_hex(&self, public_hex: &str) -> Result<(), String> {
        let public = hex::decode(public_hex).map_err(|e| format!("manifest public key: {e}"))?;
        verify_with_key(&self.signing_bytes(), self.signature.as_ref(), &public)
    }

    /// Parse and verify an externally stored manifest.
    pub fn parse_signed(text: &str) -> Result<Self, String> {
        let manifest: Self =
            serde_json::from_str(text).map_err(|e| format!("component.json: {e}"))?;
        manifest.verify()?;
        Ok(manifest)
    }
}

fn verify_with_key(
    bytes: &[u8],
    signature: Option<&ManifestSignature>,
    public_key: &[u8],
) -> Result<(), String> {
    let signature = signature.ok_or("component.json не подписан")?;
    if signature.algorithm != MANIFEST_ALGORITHM {
        return Err(format!(
            "неподдерживаемый алгоритм подписи манифеста: {}",
            signature.algorithm
        ));
    }
    if signature.key_id != MANIFEST_KEY_ID {
        return Err(format!(
            "неизвестный ключ подписи манифеста: {}",
            signature.key_id
        ));
    }
    let sig_bytes = hex::decode(signature.value.trim())
        .map_err(|e| format!("подпись манифеста не hex: {e}"))?;
    let sig = Signature::from_slice(&sig_bytes).map_err(|e| format!("подпись манифеста: {e}"))?;
    let key_bytes: [u8; 32] = public_key
        .try_into()
        .map_err(|_| "публичный ключ манифеста должен быть 32 байта".to_string())?;
    let key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|e| format!("публичный ключ манифеста: {e}"))?;
    key.verify_strict(bytes, &sig)
        .map_err(|_| "подпись component.json недействительна — файл изменён".to_string())
}

const ZAPRET_MANIFEST: &str = include_str!("../assets/components/zapret.component.json");
const TGWS_MANIFEST: &str = include_str!("../assets/components/tgws.component.json");
const BYEDPI_MANIFEST: &str = include_str!("../assets/components/byedpi.component.json");

/// All built-in component manifests, verified against the embedded key.
pub fn builtin_manifests() -> Result<Vec<ComponentManifest>, String> {
    [ZAPRET_MANIFEST, TGWS_MANIFEST, BYEDPI_MANIFEST]
        .into_iter()
        .map(ComponentManifest::parse_signed)
        .collect()
}

pub fn builtin_manifest(id: &str) -> Result<ComponentManifest, String> {
    builtin_manifests()?
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| format!("Нет манифеста компонента {id}"))
}

/// Match a release asset name against a `*` wildcard pattern (case-insensitive).
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    if !p.contains('*') {
        return p == n;
    }
    let parts: Vec<&str> = p.split('*').collect();
    let mut pos = 0usize;
    for (idx, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if idx == 0 {
            if !n.starts_with(part) {
                return false;
            }
            pos = part.len();
            continue;
        }
        let Some(found) = n[pos..].find(part) else {
            return false;
        };
        pos += found + part.len();
    }
    if let Some(last) = parts.last() {
        if !last.is_empty() && !n.ends_with(last) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_manifest() -> ComponentManifest {
        ComponentManifest {
            id: "test".into(),
            name: "Test".into(),
            kind: "engine".into(),
            arch: vec!["x64".into()],
            provider: Provider::GithubReleaseAsset {
                repo: "owner/repo".into(),
                asset_patterns: vec!["tool-*-x86_64.zip".into()],
            },
            versioning: Versioning::GithubRelease,
            install: InstallSpec {
                target: "tool.exe".into(),
                preserve: Vec::new(),
            },
            run: RunSpec {
                exe: "tool.exe".into(),
                args_template: "{strategy_args}".into(),
                working_dir: ".".into(),
                elevation: "system".into(),
            },
            health: HealthSpec {
                process: "tool.exe".into(),
                probe: None,
            },
            update: UpdateSpec::default(),
            signature: None,
        }
    }

    #[test]
    fn builtin_manifests_verify() {
        let list = builtin_manifests().expect("signed builtin manifests");
        assert_eq!(list.len(), 3);
        assert!(list.iter().any(|m| m.id == "zapret"));
        assert!(list.iter().any(|m| m.id == "tgws"));
        assert!(list.iter().any(|m| m.id == "byedpi"));
        assert!(list.iter().all(|m| m.verify().is_ok()));
    }

    #[test]
    fn tampering_with_manifest_breaks_signature() {
        let mut m = builtin_manifest("byedpi").unwrap();
        m.provider = Provider::GithubReleaseAsset {
            repo: "evil/repo".into(),
            asset_patterns: vec!["*.zip".into()],
        };
        assert!(m.verify().is_err());

        let mut unsigned = builtin_manifest("tgws").unwrap();
        unsigned.signature = None;
        assert!(unsigned.verify().is_err());

        let mut wrong_key = builtin_manifest("zapret").unwrap();
        if let Some(sig) = wrong_key.signature.as_mut() {
            sig.key_id = "other".into();
        }
        assert!(wrong_key.verify().is_err());
    }

    #[test]
    fn sign_and_verify_roundtrip_with_test_seed() {
        let seed = [7u8; 32];
        let sk = SigningKey::from_bytes(&seed);
        let public_hex = hex::encode(sk.verifying_key().to_bytes());
        let mut m = test_manifest();
        // Sign with the production key-id format, then verify against our test
        // public key. The embedded key check is tested by builtin manifests.
        m.sign_with_seed(&seed);
        m.verify_with_public_hex(&public_hex).unwrap();
        m.install.target = "other.exe".into();
        assert!(m.verify_with_public_hex(&public_hex).is_err());
    }

    #[test]
    fn wildcard_asset_patterns() {
        assert!(wildcard_match(
            "byedpi-*-x86_64-w64.zip",
            "byedpi-17.3-x86_64-w64.zip"
        ));
        assert!(!wildcard_match(
            "byedpi-*-x86_64-w64.zip",
            "byedpi-17.3-aarch64.tar.gz"
        ));
        assert!(wildcard_match("exact.zip", "exact.zip"));
        assert!(wildcard_match(
            "tg-ws-proxy-x86_64-pc-windows-gnu.zip",
            "tg-ws-proxy-x86_64-pc-windows-gnu.zip"
        ));
    }
}
