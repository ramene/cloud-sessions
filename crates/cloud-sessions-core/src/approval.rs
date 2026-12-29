//! The approver's public key and the check of a signed approval. An approval counts only with an ECDSA P-256 /
//! SHA-256 signature (DER) by the key in `/etc/cloud-sessions/approver.pem` over
//! `"cloud-sessions approval 1\n<sha256>\n<unix time>\n"`. The file and its folder must belong to root and be writable
//! by nobody else. No variable and no config moves the path; only the off-by-default `test-server` feature lets the
//! tests point it at a test file and say which uid stands for root.
use crate::Result;
use base64::Engine;
use std::path::PathBuf;

pub const APPROVER_PEM: &str = "/etc/cloud-sessions/approver.pem";
/// SubjectPublicKeyInfo header of an uncompressed P-256 key; the 65-byte point follows it.
const P256_SPKI: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

fn pem_path() -> PathBuf {
    #[cfg(feature = "test-server")]
    if let Some(p) = std::env::var_os("CLOUD_SESSIONS_TEST_APPROVER_PEM") {
        return PathBuf::from(p);
    }
    PathBuf::from(APPROVER_PEM)
}
fn root_uid() -> u32 {
    #[cfg(feature = "test-server")]
    if let Some(uid) = std::env::var("CLOUD_SESSIONS_TEST_ROOT_UID")
        .ok()
        .and_then(|u| u.parse().ok())
    {
        return uid;
    }
    0
}

/// The approver's key (the 65-byte P-256 point), None when the file does not exist, Err when it is not safe or not a key.
pub fn approver_key() -> Result<Option<Vec<u8>>> {
    let path = pem_path();
    let shown = path.display().to_string();
    let dir = path
        .parent()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(format!("{shown} could not be read.")),
    };
    let mend = format!("{shown} and its folder must belong to root and be writable by nobody else: run `sudo chown 0:0 {dir} {shown} && sudo chmod 755 {dir} && sudo chmod 644 {shown}`. Nothing was sent.");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let folder = std::fs::symlink_metadata(path.parent().unwrap_or(std::path::Path::new("/")))
            .map_err(|_| mend.clone())?;
        let safe = |m: &std::fs::Metadata| m.uid() == root_uid() && m.mode() & 0o022 == 0;
        if !meta.is_file() || !folder.is_dir() || !safe(&meta) || !safe(&folder) {
            return Err(mend);
        }
    }
    let text = std::fs::read_to_string(&path).map_err(|_| format!("{shown} could not be read."))?;
    let body: String = text
        .lines()
        .skip_while(|l| !l.starts_with("-----BEGIN PUBLIC KEY-----"))
        .skip(1)
        .take_while(|l| !l.starts_with("-----END"))
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body.trim())
        .unwrap_or_default();
    match der.strip_prefix(&P256_SPKI[..]) {
        Some(point) if point.len() == 65 => Ok(Some(point.to_vec())),
        _ => Err(format!(
            "{shown} does not hold an ECDSA P-256 public key (PEM). Nothing was sent."
        )),
    }
}

/// The text the approver signs.
pub fn message(digest: &str, at: u64) -> String {
    format!("cloud-sessions approval 1\n{digest}\n{at}\n")
}

/// `at <unix time>` and `sig <base64>` as the last two lines of the approver's output.
pub fn parse_answer(stdout: &str) -> Option<(u64, Vec<u8>)> {
    let lines: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let [.., at, sig] = lines.as_slice() else {
        return None;
    };
    let at = at.strip_prefix("at ")?.trim().parse().ok()?;
    let sig = base64::engine::general_purpose::STANDARD
        .decode(sig.strip_prefix("sig ")?.trim())
        .ok()?;
    Some((at, sig))
}

/// The same approval in the shape the owner's phone and watch sign: `verum-approve main <40 hex> <40 hex>` and a
/// newline. The 80 places hold the WHOLE sha256 of `message(digest, at)` (64 hex) and then 16 zeros, so this signature
/// covers the same facts and the same time; a gate approval (two git ids) never has that value.
pub fn watch_message(digest: &str, at: u64) -> String {
    let hash = ring::digest::digest(&ring::digest::SHA256, message(digest, at).as_bytes());
    let hex: String = hash.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!("verum-approve main {} {}{}\n", &hex[..40], &hex[40..], "0".repeat(16))
}

/// True only for a signature by `key` over `message(digest, at)` or over `watch_message(digest, at)`.
pub fn verify(key: &[u8], digest: &str, at: u64, signature: &[u8]) -> bool {
    let key = ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, key);
    [message(digest, at), watch_message(digest, at)]
        .iter()
        .any(|text| key.verify(text.as_bytes(), signature).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

    #[test]
    fn a_watch_signature_counts_for_exactly_its_facts_and_time() {
        let rng = ring::rand::SystemRandom::new();
        let pair = |doc: &[u8]| EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, doc, &rng).unwrap();
        let new = || EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let (mine, other) = (new(), new());
        let (mine, other) = (pair(mine.as_ref()), pair(other.as_ref()));
        let key = mine.public_key().as_ref().to_vec();
        let digest = "a".repeat(64);
        let text = watch_message(&digest, 100);
        assert_eq!(text.len(), "verum-approve main ".len() + 40 + 1 + 40 + 1);
        let sig = mine.sign(&rng, text.as_bytes()).unwrap();
        assert!(verify(&key, &digest, 100, sig.as_ref()));
        assert!(!verify(&key, &digest, 101, sig.as_ref()), "another time");
        assert!(!verify(&key, &"b".repeat(64), 100, sig.as_ref()), "other facts");
        let foreign = other.sign(&rng, text.as_bytes()).unwrap();
        assert!(!verify(&key, &digest, 100, foreign.as_ref()), "another key");
        let gate = format!("verum-approve main {} {}\n", "c".repeat(40), "d".repeat(40));
        let gate = mine.sign(&rng, gate.as_bytes()).unwrap();
        assert!(!verify(&key, &digest, 100, gate.as_ref()), "an approval of the gate is not one of ours");
    }
}
