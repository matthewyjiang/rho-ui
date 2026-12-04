//! Names the cfgs rho-ui-core's code is gated on: `ssh`, `local`,
//! `keychain` and `lan_trust`, each its feature off the browser, which has
//! none of them whatever the features say (a browser can't open a socket,
//! run a program, or reach the OS keychain or network interfaces).

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    cfg_aliases::cfg_aliases! {
        ssh: { all(feature = "ssh", not(target_family = "wasm")) },
        local: { all(feature = "local", not(target_family = "wasm")) },
        keychain: { all(feature = "keychain", not(target_family = "wasm")) },
        lan_trust: { all(feature = "lan-trust", not(target_family = "wasm")) },
    }
}
