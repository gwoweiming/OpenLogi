/// Verify the shared catalog supplies tray messages on a cold start.
#[test]
fn the_shared_catalog_is_wired_up() {
    const KEY: &str = "app.show_main_window";
    assert_ne!(rust_i18n::t!(KEY), KEY);
}
