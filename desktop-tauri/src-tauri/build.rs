fn main() {
    println!("cargo:rerun-if-env-changed=NASDIAG_BUILD_REVISION");
    if let Ok(revision) = std::env::var("NASDIAG_BUILD_REVISION") {
        assert!(
            revision.len() == 40
                && revision
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        println!("cargo:rustc-env=NASDIAG_BUILD_REVISION={revision}");
    }
    println!("cargo:rerun-if-env-changed=NASDIAG_BETA_VERSION");
    if let Ok(value) = std::env::var("NASDIAG_BETA_VERSION") {
        assert!(
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        );
        println!("cargo:rustc-env=NASDIAG_BETA_VERSION={value}");
    }
    tauri_build::build();
}
