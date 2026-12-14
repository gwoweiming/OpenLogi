//! Presentation code shared by OpenLogi's two GPUI processes: the settings app
//! (`openlogi-desktop`) and the Actions Ring overlay helper (`openlogi-overlay`).
//!
//! Only what both genuinely link belongs here. The overlay is a pure IPC client
//! with no settings UI, and this crate is what keeps that true: it depends on
//! `gpui` but not on `gpui-component`, so nothing the settings app pulls in can
//! reach the overlay through the back door.
//!
//! The agent links it too, with the default `gpui` feature off: it draws the
//! same action icons onto a keypad's LCD keys, so it reads the embedded glyph
//! bytes ([`action_icons::embedded_icon`]) without the GPUI asset source.

pub mod action_icons;
#[cfg(feature = "gpui")]
pub mod color;

/// Load translations using the standard backend with a constant-size stack
/// frame. Build once from the shared catalogs, even when linking all hosts.
#[must_use]
pub fn translations() -> rust_i18n_support::SimpleBackend {
    use std::borrow::Cow;
    type Table = (&'static str, &'static [(&'static str, &'static str)]);
    static CATALOG: &[Table] = include!(concat!(env!("OUT_DIR"), "/catalog.rs"));
    CATALOG
        .iter()
        .map(|&(locale, rows)| {
            let messages = rows
                .iter()
                .map(|&(key, value)| (Cow::Borrowed(key), Cow::Borrowed(value)))
                .collect();
            (Cow::Borrowed(locale), messages)
        })
        .collect()
}
