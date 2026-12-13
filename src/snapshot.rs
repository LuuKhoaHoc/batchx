use sha2::{Digest, Sha256};

pub fn tag(bytes: &[u8]) -> String {
    full_tag(bytes)[..16].to_owned()
}

pub fn full_tag(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn valid(tag: &str) -> bool {
    tag.len() == 16
        && tag
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
