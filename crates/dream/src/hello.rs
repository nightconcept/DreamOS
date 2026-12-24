use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// The path where Dream proves that it holds the token, before a client
/// sends the token: `POST /hello {"nonce"}` gets `{"nonce", "proof"}`.
pub const PATH: &str = "/hello";

const NONCE_BYTES: usize = 32;

const LABEL: &[u8] = b"dream hello 1\n";

/// A fresh nonce from the OS random source: 64 lowercase hex digits.
pub fn nonce() -> Result<String, String> {
    let mut bytes = [0_u8; NONCE_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| format!("cannot make a nonce: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether `text` has the shape of a nonce: 64 lowercase hex digits.
pub fn is_nonce(text: &str) -> bool {
    text.len() == NONCE_BYTES * 2 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn mac(token: &str, client: &str, server: &str) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(LABEL);
    mac.update(client.as_bytes());
    mac.update(b"\n");
    mac.update(server.as_bytes());
    mac
}

/// The proof that the holder of `token` saw the client's nonce `client`
/// and its own nonce `server`: HMAC-SHA256 keyed by the token, as hex.
pub fn proof(token: &str, client: &str, server: &str) -> String {
    mac(token, client, server)
        .finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `proof` is the proof for `token`, `client` and `server`,
/// compared in constant time.
pub fn verify(token: &str, client: &str, server: &str, proof: &str) -> bool {
    let Some(bytes) = unhex(proof) else {
        return false;
    };
    mac(token, client, server).verify_slice(&bytes).is_ok()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| {
            text.get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
        })
        .collect()
}
