//! The name that a box lists an app under. A box takes two devices of one user with the same
//! name and platform as one device: then one phone alone cannot be revoked. So the default name
//! has a short random mark, which each installation makes one time and keeps.

/// Four random characters. Not a secret: they only tell installations apart.
pub fn new_mark() -> String {
    use std::hash::{BuildHasher, Hasher};
    let n = std::hash::RandomState::new().build_hasher().finish();
    format!("{:04x}", n & 0xffff)
}

/// `name (mark)`. A box takes 64 characters: the name is cut, never the mark.
pub fn marked(name: &str, mark: &str) -> String {
    format!("{} ({mark})", name.trim().chars().take(48).collect::<String>().trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_installations_have_different_names() {
        let marks: std::collections::BTreeSet<_> = (0..8).map(|_| new_mark()).collect();
        assert!(marks.len() > 1 && marks.iter().all(|m| m.len() == 4), "{marks:?}");
        assert_eq!(marked(" Phone 8 ", "1a2b"), "Phone 8 (1a2b)");
        let long = marked(&"é".repeat(90), "1a2b");
        assert!(long.chars().count() <= 64 && long.ends_with("(1a2b)"), "{long}");
    }
}
