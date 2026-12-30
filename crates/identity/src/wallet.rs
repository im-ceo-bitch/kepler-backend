//! Apple Wallet generic-pass content, detached CMS framing and ZIP store.
//! Signing and hash operations use Worker WebCrypto. No signing keys are embedded.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use sha2::{Digest, Sha256};

pub const ASSETS: [(&str, &[u8]); 8] = [
    ("icon.png", include_bytes!("wallet_assets/icon.png")),
    ("icon@2x.png", include_bytes!("wallet_assets/icon-2x.png")),
    ("icon@3x.png", include_bytes!("wallet_assets/icon-3x.png")),
    ("logo.png", include_bytes!("wallet_assets/logo.png")),
    ("logo@2x.png", include_bytes!("wallet_assets/logo-2x.png")),
    (
        "thumbnail.png",
        include_bytes!("wallet_assets/thumbnail.png"),
    ),
    (
        "thumbnail@2x.png",
        include_bytes!("wallet_assets/thumbnail-2x.png"),
    ),
    (
        "thumbnail@3x.png",
        include_bytes!("wallet_assets/thumbnail-3x.png"),
    ),
];

pub fn pass_json(
    pass_type: &str,
    team: &str,
    organization: &str,
    id: &str,
    display: &str,
    url: &str,
) -> Vec<u8> {
    json!({
  "formatVersion":1,"passTypeIdentifier":pass_type,"serialNumber":format!("iumrah-id-{id}"),
  "teamIdentifier":team,"organizationName":organization,"description":"iumrah ID",
  "foregroundColor":"rgb(255,255,255)","backgroundColor":"rgb(8,8,11)","labelColor":"rgb(151,151,160)",
  "generic":{
   "primaryFields":[{"key":"pilgrim","label":"PILGRIM","value":display}],
   "secondaryFields":[{"key":"iumrah-id","label":"iumrah ID","value":id}],
   "backFields":[
    {"key":"about","label":"ABOUT iumrah ID","value":"Your permanent digital pilgrim ID for the iumrah platform. This is not a government identity document."},
    {"key":"website","label":"WEBSITE","value":"https://iumrah.app"}]
  },
  "barcodes":[{"format":"PKBarcodeFormatQR","message":url,"messageEncoding":"iso-8859-1"}]
 }).to_string().into_bytes()
}

pub fn pem(value: &str, label: &str) -> Option<Vec<u8>> {
    if value.is_empty() || value.len() > 65536 {
        return None;
    }
    let data = value.replace("\\n", "\n");
    let mut body = data.trim();
    if body.starts_with("-----") {
        body = body
            .strip_prefix(&format!("-----BEGIN {label}-----"))?
            .strip_suffix(&format!("-----END {label}-----"))?;
    }
    let value = STANDARD
        .decode(body.split_whitespace().collect::<String>())
        .ok()?;
    (!value.is_empty()).then_some(value)
}

// Minimal definite-length DER framing for the fixed CMS layout.
fn der(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    if data.len() < 128 {
        out.push(data.len() as u8)
    } else {
        let bytes = data.len().to_be_bytes();
        let significant = &bytes[bytes.iter().take_while(|v| **v == 0).count()..];
        out.push(128 | significant.len() as u8);
        out.extend_from_slice(significant);
    }
    out.extend_from_slice(data);
    out
}

fn seq(parts: &[&[u8]]) -> Vec<u8> {
    der(0x30, &parts.concat())
}
fn oid(value: &[u8]) -> Vec<u8> {
    der(6, value)
}
fn algorithm(value: &[u8]) -> Vec<u8> {
    seq(&[&oid(value), &[5, 0]])
}

// Extract only the signer's issuer, serial and subject public key from X.509.
// No certificate supplied by the HTTP caller is accepted.
fn take<'a>(input: &mut &'a [u8], tag: u8) -> Option<(&'a [u8], &'a [u8])> {
    let data = *input;
    if *data.first()? != tag {
        return None;
    }
    let mut size = *data.get(1)? as usize;
    let mut start = 2;
    if size >= 128 {
        let n = size - 128;
        if n == 0 || n > 4 || *data.get(2)? == 0 {
            return None;
        }
        start += n;
        size = data
            .get(2..start)?
            .iter()
            .try_fold(0usize, |a, b| a.checked_mul(256)?.checked_add(*b as usize))?;
        if size < 128 {
            return None;
        }
    }
    let end = start.checked_add(size)?;
    let raw = data.get(..end)?;
    *input = &data[end..];
    Some((raw, &raw[start..]))
}
pub struct Certificate<'a> {
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    pub serial: &'a [u8],
    pub public_key: &'a [u8],
}
pub fn certificate(mut input: &[u8]) -> Option<Certificate<'_>> {
    let (_, mut root) = take(&mut input, 0x30)?;
    if !input.is_empty() {
        return None;
    }
    let (_, mut tbs) = take(&mut root, 0x30)?;
    take(&mut root, 0x30)?;
    take(&mut root, 3)?;
    if !root.is_empty() {
        return None;
    }
    if tbs.first() == Some(&0xa0) {
        take(&mut tbs, 0xa0)?;
    }
    let (serial, _) = take(&mut tbs, 2)?;
    take(&mut tbs, 0x30)?;
    let (issuer, _) = take(&mut tbs, 0x30)?;
    take(&mut tbs, 0x30)?;
    let (subject, _) = take(&mut tbs, 0x30)?;
    let (public_key, _) = take(&mut tbs, 0x30)?;
    Some(Certificate {
        issuer,
        subject,
        serial,
        public_key,
    })
}
const DATA: &[u8] = &[42, 134, 72, 134, 247, 13, 1, 7, 1];
const SIGNED_DATA: &[u8] = &[42, 134, 72, 134, 247, 13, 1, 7, 2];
const SHA256: &[u8] = &[96, 134, 72, 1, 101, 3, 4, 2, 1];
const RSA: &[u8] = &[42, 134, 72, 134, 247, 13, 1, 1, 1];
const ONE: &[u8] = &[2, 1, 1];

/// DER SET OF authenticated attributes, ordered by their complete DER encodings.
pub fn attributes(manifest: &[u8], time: &str) -> Vec<u8> {
    let attribute = |key: u8, value: &[u8]| {
        seq(&[
            &oid(&[42, 134, 72, 134, 247, 13, 1, 9, key]),
            &der(0x31, value),
        ])
    };
    let mut rows = [
        attribute(3, &oid(DATA)),
        attribute(4, &der(4, &Sha256::digest(manifest))),
        attribute(5, &der(0x17, time.as_bytes())),
    ];
    rows.sort();
    der(0x31, &rows.concat())
}

pub fn detached(cert: &[u8], wwdr: &[u8], mut attrs: Vec<u8>, signature: &[u8]) -> Option<Vec<u8>> {
    if signature.is_empty() || attrs.first() != Some(&0x31) {
        return None;
    }
    let signer = certificate(cert)?;
    if signer.issuer != certificate(wwdr)?.subject {
        return None;
    }
    attrs[0] = 0xa0;
    let digest = algorithm(SHA256);
    let identifier = seq(&[signer.issuer, signer.serial]);
    let signer_info = seq(&[
        ONE,
        &identifier,
        &digest,
        &attrs,
        &algorithm(RSA),
        &der(4, signature),
    ]);
    let mut chain = [cert, wwdr];
    chain.sort();
    let signed = seq(&[
        ONE,
        &der(0x31, &digest),
        &seq(&[&oid(DATA)]),
        &der(0xa0, &chain.concat()),
        &der(0x31, &signer_info),
    ]);
    Some(seq(&[&oid(SIGNED_DATA), &der(0xa0, &signed)]))
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
        }
    }
    !crc
}
/// Stored ZIP entries, no file system metadata or extra fields.
pub fn archive(files: &[(&str, &[u8])]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut index = Vec::new();
    for &(name, data) in files {
        let offset = u32::try_from(out.len()).ok()?.to_le_bytes();
        let len = u32::try_from(data.len()).ok()?.to_le_bytes();
        let namelen = u16::try_from(name.len()).ok()?.to_le_bytes();
        let checksum = crc32(data).to_le_bytes();
        out.extend_from_slice(b"PK\x03\x04");
        index.extend_from_slice(b"PK\x01\x02\x14\x00");
        for dst in [&mut out, &mut index] {
            dst.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            dst.extend_from_slice(&checksum);
            dst.extend_from_slice(&len);
            dst.extend_from_slice(&len);
            dst.extend_from_slice(&namelen);
            dst.extend_from_slice(&[0, 0]);
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        index.extend_from_slice(&[0; 10]);
        index.extend_from_slice(&offset);
        index.extend_from_slice(name.as_bytes());
    }
    let count = u16::try_from(files.len()).ok()?.to_le_bytes();
    let offset = u32::try_from(out.len()).ok()?.to_le_bytes();
    let size = u32::try_from(index.len()).ok()?.to_le_bytes();
    out.extend_from_slice(&index);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    out.extend_from_slice(&count);
    out.extend_from_slice(&count);
    out.extend_from_slice(&size);
    out.extend_from_slice(&offset);
    out.extend_from_slice(&[0, 0]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pass_structure() {
        let bytes = pass_json(
            "pass.example",
            "TEAM",
            "iumrah",
            "00000042",
            "Али",
            "https://example.invalid/id",
        );
        let p: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(p["serialNumber"], "iumrah-id-00000042");
        assert_eq!(p["generic"]["primaryFields"][0]["value"], "Али");
        assert_eq!(p["barcodes"][0]["format"], "PKBarcodeFormatQR");
        for (_, image) in ASSETS {
            assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }
    #[test]
    fn invalid_or_absent_signing_material() {
        for b in [
            &[][..],
            &[48, 128],
            &[48, 132, 255, 255, 255, 255],
            &[48, 1, 3],
        ] {
            assert!(certificate(b).is_none())
        }
        assert!(pem("", "CERTIFICATE").is_none());
        assert!(pem("invalid", "CERTIFICATE").is_none());
        assert!(detached(&[], &[], vec![], &[]).is_none());
    }
    #[test]
    fn signed_attributes_digest_and_time() {
        let t = "261230095959Z";
        let a = attributes(b"{}", t);
        assert_eq!(a[0], 49);
        assert!(a.windows(32).any(|x| x == &Sha256::digest(b"{}")[..]));
        assert!(a.windows(t.len()).any(|x| x == t.as_bytes()));
    }
    #[test]
    fn stored_zip_structure() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        let z = archive(&[("data", b"abc")]).unwrap();
        assert_eq!(&z[..4], b"PK\x03\x04");
        assert_eq!(&z[30..37], b"dataabc");
        assert_eq!(&z[37..41], b"PK\x01\x02");
        assert_eq!(&z[87..91], b"PK\x05\x06");
        assert_eq!(z.len(), 109);
    }
}
