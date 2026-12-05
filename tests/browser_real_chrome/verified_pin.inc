#[test]
fn live_browser_family_requires_a_verified_managed_binary() {
    assert!(
        codegg::tool::browser::provision::PINNED_SHELL
            .version
            .is_some(),
        "browser-real-chrome-tests requires a verified Chrome-for-Testing pin"
    );
    assert!(
        !codegg::tool::browser::provision::PINNED_SHELL
            .platform_urls
            .is_empty(),
        "the live browser family requires a pinned download URL"
    );
    assert!(
        !codegg::tool::browser::provision::PINNED_SHELL
            .digests
            .is_empty(),
        "the live browser family requires a pinned digest"
    );
    let binary = codegg::tool::browser::provision::resolve(None)
        .expect("a pinned managed browser must resolve before live tests");
    assert!(
        binary.path.is_file(),
        "the pinned browser executable must exist"
    );
}
