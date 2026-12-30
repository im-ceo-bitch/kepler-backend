//! Wire compatibility with the two guest booking challenges in Package Engine.
use super::{HmacSha256, Mac, MAX_PASSWORD_ITERATIONS};
use sha2::Sha256;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|v| format!("{v:02x}")).collect()
}

/// Guest verification stored lowercase hex. Account OTP uses base64url instead.
pub fn digest(code: &str, salt: &str) -> Option<String> {
    if code.len() != 6
        || !code.bytes().all(|v| v.is_ascii_digit())
        || !(16..=128).contains(&salt.len())
    {
        return None;
    }
    let mut out = [0; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(
        code.as_bytes(),
        salt.as_bytes(),
        MAX_PASSWORD_ITERATIONS,
        &mut out,
    );
    Some(hex(&out))
}

/// A replay of the identical authenticated intent can recover the same credential
/// after a lost HTTP response. The database stores only its SHA-256 digest.
pub fn receipt(key: &[u8; 32], id: &str, request: &str, proof: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("fixed length key");
    mac.update(b"iumrah/guest-booking/receipt/v1");
    for field in [id, request, proof] {
        mac.update(&(field.len() as u64).to_be_bytes());
        mac.update(field.as_bytes());
    }
    hex(&mac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_guest_webcrypto_format() {
        assert_eq!(
            digest("012345", "0123456789abcdef").as_deref(),
            Some("084d6842c1d58a1761d90e1e586069222269a4adaccd338551ef34d9e0ca295a")
        );
        assert_eq!(digest("345", "0123456789abcdef"), None);
    }
    #[test]
    fn only_exact_retry_can_recover_receipt() {
        let token = receipt(&[1; 32], "booking", "request", "proof");
        assert_eq!(token.len(), 64);
        assert_eq!(token, receipt(&[1; 32], "booking", "request", "proof"));
        for other in [
            receipt(&[1; 32], "booking", "request", "other"),
            receipt(&[1; 32], "booking", "req", "uestproof"),
            receipt(&[2; 32], "booking", "request", "proof"),
            receipt(&[1; 32], "else", "request", "proof"),
        ] {
            assert_ne!(token, other);
        }
    }
}
