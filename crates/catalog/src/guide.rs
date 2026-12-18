//! The desktop app, screen by screen, for bots (`app_guide`): compiled from
//! `crates/catalog/guide/screens.yaml` and the user docs it names by `build.rs`.

pub struct Screen {
    pub id: &'static str,
    pub name: &'static str,
    /// How to get to the screen.
    pub location: &'static str,
    pub summary: &'static str,
    /// Bot tools that do the screen's work for the user.
    pub tools: &'static [&'static str],
    pub docs: &'static [DocPart],
}

/// A user-doc page or one of its sections.
pub struct DocPart {
    /// `page.md` or `page.md#heading-slug` under `landing/content/docs`.
    pub source: &'static str,
    pub text: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/guide.rs"));
