//! The marks of the sites links and forges are on.

// Outline marks from Lucide 0.468.0, licensed in assets/providers/LICENSE.
const PROVIDERS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/providers.rs"));

/// The outline mark of the site at `host`, as an SVG.
pub(crate) fn outline(host: &str) -> Option<&'static [u8]> {
    PROVIDERS
        .iter()
        .find_map(|&(domain, svg)| (domain == host).then_some(svg))
}
