use rustls::NamedGroup;

/// Every connection brain opens uses this provider. Its first group is the one a handshake sends a
/// key share for, so the post-quantum hybrid has to lead, or recorded traffic is only as safe as
/// X25519.
#[test]
fn the_tls_provider_offers_the_post_quantum_hybrid_first() {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    assert_eq!(provider.kx_groups[0].name(), NamedGroup::X25519MLKEM768);
}

/// The test above also passes if only the tests turn the preference on, so ask cargo what the
/// shipped build compiles.
#[test]
fn the_shipped_build_turns_the_hybrid_preference_on() {
    let tree = std::process::Command::new(env!("CARGO"))
        .args([
            "tree",
            "--locked",
            "-p",
            "brain",
            "-e",
            "normal,features",
            "-i",
            "rustls",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&tree.stdout).contains(r#"rustls feature "prefer-post-quantum""#),
        "the shipped rustls lacks prefer-post-quantum: {}",
        String::from_utf8_lossy(&tree.stderr)
    );
}
