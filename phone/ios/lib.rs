#![cfg(target_os = "ios")]

use nsh_core::element::Root;

#[unsafe(no_mangle)]
pub extern "C" fn rho_nsh_main() {
    use nsh_app_nsh::*;
    nsh_platform_ios::set_ui_sets(vec![
        nsh_base::registry_of([nsh_base::parts::core as nsh_base::parts::Part]),
        nsh_app_nsh::__nsh_native_module(),
    ]);
    nsh_platform_ios::set_components(|components| {
        __nsh_native_components_ios(components);
    });
    let root = themed_root(Root::of::<App>())
        .app_id("com.matthewyjiang.rho")
        .app_info_json(include_str!("../nsh.json"));
    nsh_ios_app::run_rust(root);
}

// NSH's generated runner uses this fallback until the app registers native components.
use nsh_core::element::__private::no_native_components as __nsh_native_components_ios;
