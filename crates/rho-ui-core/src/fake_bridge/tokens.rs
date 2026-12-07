//! The fake bridge's credential store: the one-time codes minted and the
//! tokens it takes, each named for its device. A fake daemon the bridge
//! was set up for ([`super::FakeBridge::set_up`]) mints, lists and revokes
//! in it, as rho's daemon does in the store its bridge reads.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use rho_protocol::{
    CodePairing, DevicePairResponse, PairRequest, PairResponse, PAIRING_CODE_TTL_SECS,
};

/// The longest token name, as rho keeps it.
const NAME_MAX: usize = 64;

/// The name a device gets whose own name keeps no character a token name
/// may hold, as rho names it.
const FALLBACK_NAME: &str = "device";

/// The longest platform a device's token keeps, as rho keeps it.
const PLATFORM_MAX: usize = 32;

/// A store shared by a bridge and the daemon it was set up for.
pub(crate) type SharedTokens = Arc<Mutex<Tokens>>;

#[derive(Debug)]
pub(crate) struct Tokens {
    /// Each code not yet redeemed, and the Unix second after which it is
    /// no longer good.
    codes: HashMap<String, u64>,
    /// How many codes were minted.
    minted: u64,
    /// Every token it takes.
    held: Vec<Token>,
    /// Each device that redeemed a code, in order: the name and platform
    /// it gave.
    redeemed: Vec<(String, Option<String>)>,
}

/// One token, and the device it stands for.
#[derive(Debug)]
pub(crate) struct Token {
    secret: String,
    pub(crate) name: String,
    pub(crate) platform: Option<String>,
    /// Unix seconds when it got its secret.
    pub(crate) paired_at: u64,
}

/// Why a code got no token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unredeemed {
    /// Never minted, or redeemed already.
    Unknown,
    Expired,
}

impl Tokens {
    /// A store holding `secret`, the token setup made, named `name`.
    pub(crate) fn new(secret: &str, name: &str) -> Self {
        Self {
            codes: HashMap::new(),
            minted: 0,
            held: vec![Token {
                secret: secret.to_owned(),
                name: name.to_owned(),
                platform: None,
                paired_at: unix_now(),
            }],
            redeemed: Vec::new(),
        }
    }

    /// Mints a one-time code, for a device that names itself, and its
    /// version-2 pairing string for the bridge at `address` on the machine
    /// `machine`.
    pub(crate) fn mint(&mut self, address: &str, machine: &str) -> DevicePairResponse {
        self.minted += 1;
        let code = format!("rho_code_{:032x}", self.minted);
        let pairing = CodePairing::new(
            address.parse().expect("a bridge's address"),
            code.parse().expect("a pairing code"),
            machine,
        );
        let expires_at = unix_now() + PAIRING_CODE_TTL_SECS;
        self.codes.insert(code, expires_at);
        DevicePairResponse::new(pairing.to_string(), expires_at)
    }

    /// Lets every code minted so far and not yet redeemed expire.
    pub(crate) fn expire_codes(&mut self) {
        for expires_at in self.codes.values_mut() {
            *expires_at = 0;
        }
    }

    /// Redeems `request`'s code, spending it whatever the answer, for a new
    /// token, as rho's bridge does: named for the device's own name, made
    /// fit for a token and kept off one another device holds.
    pub(crate) fn redeem(&mut self, request: &PairRequest) -> Result<PairResponse, Unredeemed> {
        let expires_at = self
            .codes
            .remove(&request.code)
            .ok_or(Unredeemed::Unknown)?;
        let now = unix_now();
        if now > expires_at {
            return Err(Unredeemed::Expired);
        }
        let name = self.unclaimed(&token_name(&request.device_name));
        self.redeemed
            .push((request.device_name.clone(), request.platform.clone()));
        let secret = format!("rho_daemon_{:064x}", self.redeemed.len());
        self.held.push(Token {
            secret: secret.clone(),
            name: name.clone(),
            platform: platform(request.platform.as_deref()),
            paired_at: now,
        });
        Ok(PairResponse::new(secret, name))
    }

    /// The name of the token an upgrade's `Authorization` value presents.
    pub(crate) fn device_of(&self, authorization: &str) -> Option<&str> {
        let secret = authorization.strip_prefix("Bearer ")?;
        self.held
            .iter()
            .find(|token| token.secret == secret)
            .map(|token| token.name.as_str())
    }

    /// Deletes the token `name`: whether it held one.
    pub(crate) fn revoke(&mut self, name: &str) -> bool {
        let before = self.held.len();
        self.held.retain(|token| token.name != name);
        self.held.len() < before
    }

    /// Every token, sorted by name, as rho lists them.
    pub(crate) fn devices(&self) -> Vec<&Token> {
        let mut devices: Vec<&Token> = self.held.iter().collect();
        devices.sort_by(|a, b| a.name.cmp(&b.name));
        devices
    }

    /// [`super::FakeBridge::paired`].
    pub(crate) fn redeemed(&self) -> Vec<(String, Option<String>)> {
        self.redeemed.clone()
    }

    /// `base`, or, when a token holds it, the first of `base-2`, `base-3`,
    /// … none holds, kept within [`NAME_MAX`], as rho names it.
    fn unclaimed(&self, base: &str) -> String {
        let taken = |name: &str| self.held.iter().any(|token| token.name == name);
        if !taken(base) {
            return base.to_owned();
        }
        (2..=u32::MAX)
            .map(|number| {
                let suffix = format!("-{number}");
                let stem = &base[..base.len().min(NAME_MAX - suffix.len())];
                format!("{stem}{suffix}")
            })
            .find(|name| !taken(name))
            .expect("some suffix is free")
    }
}

/// The token name for a device that calls itself `device_name`, as rho
/// makes it: its ASCII letters, digits and `_`, words parted by `-`, at
/// most [`NAME_MAX`] long.
fn token_name(device_name: &str) -> String {
    let mut name = String::new();
    let mut gap = false;
    for character in device_name.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            if gap && !name.is_empty() {
                name.push('-');
            }
            gap = false;
            name.push(character);
        } else if character == '-' || character.is_whitespace() || character == '.' {
            gap = true;
        }
    }
    name.truncate(NAME_MAX);
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        FALLBACK_NAME.to_owned()
    } else {
        name.to_owned()
    }
}

/// What a device says it runs, as rho keeps it: its ASCII letters,
/// digits, `-`, `_` and `.`, at most [`PLATFORM_MAX`]; `None` when nothing
/// is left.
fn platform(raw: Option<&str>) -> Option<String> {
    let platform: String = raw?
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
        .take(PLATFORM_MAX)
        .collect();
    (!platform.is_empty()).then_some(platform)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_secs()
}
