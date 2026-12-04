use std::path::PathBuf;

/// Akar repo tim-ai: tempat `prompts/`, `schemas/`, dan `config.toml` bawaan.
/// `TIM_AI_HOME` menggantikannya; tanpa itu dipakai folder tempat crate di-build.
#[must_use]
pub fn home() -> PathBuf {
    std::env::var_os("TIM_AI_HOME").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from)
}

/// `~` dan `~/...` diganti `$HOME`; path lain dikembalikan apa adanya.
#[must_use]
pub fn expand_tilde(p: &str) -> PathBuf {
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if p == "~" {
        home()
    } else if let Some(rest) = p.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expands_to_home() {
        let user_home = std::env::var("HOME").unwrap();
        assert_eq!(expand_tilde("~"), PathBuf::from(&user_home));
        assert_eq!(
            expand_tilde("~/Documents/Second Brain"),
            PathBuf::from(&user_home).join("Documents/Second Brain")
        );
        assert_eq!(expand_tilde("/abs/path"), PathBuf::from("/abs/path"));
        assert!(home().join("Cargo.toml").is_file());
    }
}
