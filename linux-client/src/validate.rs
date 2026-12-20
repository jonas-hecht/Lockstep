//! Content validation, see docs/protocol.md "Validation".
//! Checks KeePass databases for structural completeness without the master password.
use sha2::{Digest, Sha256};

const SIG1: u32 = 0x9aa2_d903;
const SIG2: u32 = 0xb54b_fb67;
const CIPHER_AES: [u8; 16] = [0x31, 0xc1, 0xf2, 0xe6, 0xbf, 0x71, 0x43, 0x50, 0xbe, 0x58, 0x05, 0x21, 0x6a, 0xfc, 0x5a, 0xff];
const CIPHER_TWOFISH: [u8; 16] = [0xad, 0x68, 0xf2, 0x9f, 0x57, 0x6f, 0x4b, 0xb9, 0xa3, 0x6a, 0xd4, 0x7a, 0xf9, 0x65, 0x34, 0x6c];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub error: &'static str,
    pub message: &'static str,
}

fn fail(error: &'static str, message: &'static str) -> Result<(), Invalid> {
    Err(Invalid { error, message })
}

fn u16_at(d: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([d[p], d[p + 1]])
}
fn u32_at(d: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]])
}

pub fn validate_content(name: &str, data: &[u8]) -> Result<(), Invalid> {
    if data.is_empty() {
        return fail("empty_file", "File is empty");
    }
    if name.to_lowercase().ends_with(".kdbx") {
        return validate_kdbx(data);
    }
    Ok(())
}

pub fn validate_kdbx(d: &[u8]) -> Result<(), Invalid> {
    if d.len() < 8 || u32_at(d, 0) != SIG1 || u32_at(d, 4) != SIG2 {
        if d.len() >= 4 && d.len() < 8 && u32_at(d, 0) == SIG1 {
            return fail("truncated", "File ends inside the KeePass signature");
        }
        return fail("not_kdbx", "Not a KeePass 2.x database (wrong signature)");
    }
    if d.len() < 12 {
        return fail("truncated", "File ends before the version field");
    }
    let major = u16_at(d, 10);
    if major != 3 && major != 4 {
        return fail("unsupported_version", "Unsupported KDBX major version");
    }
    let size_len = if major == 4 { 4 } else { 2 };
    let mut pos = 12usize;
    let mut cipher: Option<&[u8]> = None;
    loop {
        if pos + 1 + size_len > d.len() {
            return fail("truncated", "File ends inside the header");
        }
        let id = d[pos];
        let size = if size_len == 4 { u32_at(d, pos + 1) as usize } else { u16_at(d, pos + 1) as usize };
        let start = pos + 1 + size_len;
        if start.checked_add(size).is_none_or(|end| end > d.len()) {
            return fail("truncated", "File ends inside a header field");
        }
        if id == 2 && size == 16 {
            cipher = Some(&d[start..start + 16]);
        }
        pos = start + size;
        if id == 0 {
            break;
        }
    }
    let header_end = pos;

    if major == 3 {
        let payload = d.len() - header_end;
        if payload == 0 {
            return fail("truncated", "Database has no encrypted payload");
        }
        let block_cipher = matches!(cipher, Some(c) if c == CIPHER_AES || c == CIPHER_TWOFISH);
        if block_cipher && !payload.is_multiple_of(16) {
            return fail("truncated", "Encrypted payload is not a whole number of cipher blocks");
        }
        return Ok(());
    }

    if header_end + 64 > d.len() {
        return fail("truncated", "File ends inside the header checksum");
    }
    let actual = Sha256::digest(&d[..header_end]);
    if actual.as_slice() != &d[header_end..header_end + 32] {
        return fail("header_corrupt", "Header checksum does not match");
    }
    pos = header_end + 64;
    loop {
        if pos + 36 > d.len() {
            return fail("truncated", "File ends before the final block");
        }
        let len = i32::from_le_bytes([d[pos + 32], d[pos + 33], d[pos + 34], d[pos + 35]]);
        if len < 0 {
            return fail("invalid_block", "Negative block length");
        }
        pos += 36;
        if len == 0 {
            break;
        }
        let len = len as usize;
        if pos + len > d.len() {
            return fail("truncated", "File ends inside a data block");
        }
        pos += len;
    }
    if pos != d.len() {
        return fail("trailing_data", "Unexpected data after the final block");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn shared_kdbx_vectors() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../test-vectors/kdbx");
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        let cases = manifest["cases"].as_array().unwrap();
        assert!(cases.len() > 10);
        for c in cases {
            let file = c["file"].as_str().unwrap();
            let data = std::fs::read(dir.join(file)).unwrap();
            let r = validate_content(file, &data);
            if c["valid"].as_bool().unwrap() {
                assert_eq!(r, Ok(()), "{file}");
            } else {
                assert_eq!(r.unwrap_err().error, c["error"].as_str().unwrap(), "{file}");
            }
        }
    }
}
