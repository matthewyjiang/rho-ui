//! Names the cfgs rho-ui-core's code is gated on: `ssh` and `local`, each
//! its feature off the browser, which has neither whatever the features
//! say (a browser can't open a socket or run a program).

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    cfg_aliases::cfg_aliases! {
        ssh: { all(feature = "ssh", not(target_family = "wasm")) },
        local: { all(feature = "local", not(target_family = "wasm")) },
    }
}
