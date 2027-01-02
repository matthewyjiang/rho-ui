//! Compiles a panel's `view.tsx`, and Rho UI's own modules that it imports, to
//! the JavaScript nsh runs: here for a page too, which has no compiler.

mod conditions;
mod imports;

use std::sync::LazyLock;

use nsh_base::parts;
use nsh_core::element::Registry;
use rho_ui_core::panel::PanelCode;

/// The module `rho-ui` and those it is made of, by the names they are
/// imported by.
const MODULES: &[(&str, &str)] = &[
    ("rho-ui", include_str!("../../panel/rho-ui.tsx")),
    ("rho-ui/action", include_str!("../../panel/action.tsx")),
    ("rho-ui/bars", include_str!("../../panel/bars.tsx")),
    ("rho-ui/button", include_str!("../../panel/button.tsx")),
    ("rho-ui/choices", include_str!("../../panel/choices.tsx")),
    ("rho-ui/core", include_str!("../../panel/core.tsx")),
    ("rho-ui/dialog", include_str!("../../panel/dialog.tsx")),
    ("rho-ui/fields", include_str!("../../panel/fields.tsx")),
    ("rho-ui/flow", include_str!("../../panel/flow.tsx")),
    ("rho-ui/markdown", include_str!("../../panel/markdown.tsx")),
    ("rho-ui/notice", include_str!("../../panel/notice.tsx")),
    ("rho-ui/panel", include_str!("../../panel/panel.tsx")),
    ("rho-ui/row", include_str!("../../panel/row.tsx")),
    ("rho-ui/words", include_str!("../../panel/words.tsx")),
];

static RHO_UI: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    let compiled = MODULES.iter().map(|(name, source)| {
        let code = module(&format!("{name}.tsx"), source).expect("Rho UI's own module compiles");
        ((*name).to_owned(), code)
    });
    compiled.collect()
});

/// The controls of nsh's that [`MODULES`] draw with. The rest, such as its code
/// editor and its emoji picker, would add 21 MB to the app on Windows.
pub(crate) fn controls() -> Registry {
    let used: [parts::Part; 5] = [
        parts::core,
        parts::menu,
        parts::overlays,
        parts::select,
        parts::text_view,
    ];
    nsh_base::registry_of(used)
}

/// The code of a panel whose `view.tsx` is `source`, or what is wrong with
/// that and where, for people.
pub(crate) fn compile(source: &str) -> Result<PanelCode, String> {
    imports::check(source)?;
    Ok(PanelCode {
        view: module("view.tsx", source).map_err(|why| {
            let why = why.trim_matches('\n');
            format!("view.tsx doesn't compile:\n{why}")
        })?,
        rho_ui: RHO_UI.clone(),
    })
}

fn module(name: &str, source: &str) -> Result<String, String> {
    let compile = |source: &str| nsh_bundler::compile_module(name, source, &[controls().into()]);
    // What is wrong is said of the author's own words.
    compile(&conditions::keep(source)?).or_else(|_| compile(source))
}
