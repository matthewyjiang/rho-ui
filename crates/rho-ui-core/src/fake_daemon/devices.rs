//! The fake daemon's devices paired with its machine's bridge,
//! `rho/device/*`, which act on the tokens of the bridge set up for it
//! ([`crate::fake_bridge::FakeBridge::set_up`]), as rho's act on the store
//! its bridge reads: a pairing mints a code that bridge redeems, the list
//! is its tokens, sorted by name, each connected while a connection it
//! opened through the bridge stays, and a revoke deletes one, so the
//! bridge refuses it from the next upgrade on. It closes none of the
//! connections open, but no longer lists the device connected, and drops
//! its push registration.
//!
//! A push registration is the caller's own device's: a connection the
//! bridge didn't open is refused it as `NotABridgeDevice`, as is a device
//! revoked while connected. A registration whose token another device held
//! moves it from that one. The list names each registered device's push
//! environment. A token, environment or key rho refuses is refused as
//! `InvalidParams`.
//!
//! Until a bridge is set up, each is refused as `BridgeNotSetUp`. With
//! [`super::Script::devices`] [`DeviceMethods::Missing`], or a
//! [`super::Script::host`] from before rho 3.12, the daemon is from before
//! paired devices.

use std::collections::HashMap;

use rho_protocol::{
    check_push_key, Caller, ConnectionId, Device, DeviceListParams, DeviceListResponse,
    DevicePairParams, DevicePairResponse, DevicePushRegisterParams, DevicePushRegisterResponse,
    DevicePushUnregisterParams, DevicePushUnregisterResponse, DeviceRevokeParams,
    DeviceRevokeResponse, DeviceService, DeviceVouchParams, ErrorCode, PushEnvironment, RpcError,
    VouchedPairing,
};

use super::{
    hold::{self, Answers},
    host::HostMethods,
    service::Fake,
    FakeDaemon,
};
use crate::fake_bridge::{lock, SharedTokens};

/// The machine's name, in the pairings it mints.
const MACHINE: &str = "devbox";

/// The longest push token rho takes. rho-protocol checks a push key
/// (`check_push_key`) but not a token, so its rule is copied from rho's.
const PUSH_TOKEN_MAX: usize = 512;

/// Whether the fake daemon serves `rho/device/*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceMethods {
    /// It names `devices`, `devices_in_bridge_store` and `push`, and
    /// serves them.
    #[default]
    Served,
    /// As [`Self::Served`], on a machine where push isn't set up: it
    /// doesn't name `push`, though it takes registrations, as rho does.
    NoPush,
    /// As a daemon from before paired devices: it names none of them, and
    /// answers each call `MethodNotFound`.
    Missing,
}

/// The fake daemon's paired devices.
#[derive(Debug, Default)]
pub(super) struct FakeDevices {
    pub(super) methods: DeviceMethods,
    /// The bridge set up for it.
    bridge: Option<SetUp>,
    /// The bridge `rho/mesh/listen` sets up for it.
    on_listen: Option<SetUp>,
    /// Each open connection a bridge opened, and the device it named.
    bridged: HashMap<ConnectionId, String>,
    /// Each device registered for push, and its registration.
    pushes: HashMap<String, Registration>,
}

/// A device's push registration: what the fake keeps of it.
#[derive(Debug)]
struct Registration {
    /// The push service's token, which reaches this device alone.
    token: String,
    /// The push service environment the token is for.
    environment: PushEnvironment,
}

/// A bridge set up for the daemon.
#[derive(Debug)]
struct SetUp {
    /// Where it listens, as a pairing string says it.
    address: String,
    /// The tokens it takes.
    tokens: SharedTokens,
}

impl FakeDevices {
    /// The devices of a daemon that serves them as `methods` says, on a
    /// machine whose host calls are `host`'s, from before paired devices
    /// unless rho 3.12's.
    pub(super) fn new(methods: DeviceMethods, host: HostMethods) -> Self {
        let methods = match host {
            HostMethods::Served
            | HostMethods::NoWrite
            | HostMethods::NoForges
            | HostMethods::ShellAlone => methods,
            HostMethods::NoShell | HostMethods::Missing => DeviceMethods::Missing,
        };
        Self {
            methods,
            ..Self::default()
        }
    }

    /// Sets up the bridge kept for `rho/mesh/listen`, if there is one, and
    /// answers its address.
    pub(super) fn turn_on_bridge(&mut self) -> Option<String> {
        let bridge = self.on_listen.take()?;
        let address = bridge.address.clone();
        self.bridge = Some(bridge);
        Some(address)
    }

    /// Whether it serves `method`, as a daemon from before paired devices
    /// doesn't.
    fn served(&self, method: &str) -> Result<(), RpcError> {
        if self.methods == DeviceMethods::Missing {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {method}"),
            ));
        }
        Ok(())
    }

    /// The bridge set up, or why `method` is refused.
    fn bridge(&self, method: &str) -> Result<&SetUp, RpcError> {
        self.served(method)?;
        self.bridge.as_ref().ok_or_else(|| {
            RpcError::new(
                ErrorCode::BridgeNotSetUp,
                "no bridge is set up on this machine: run `rho daemon bridge setup`",
            )
        })
    }

    /// Mints a code the bridge redeems. Only [`Daemon::pair_device`]'s
    /// pairing, for a device that names itself, is faked: a name given is
    /// refused.
    ///
    /// [`Daemon::pair_device`]: crate::Daemon::pair_device
    fn pair(&self, params: &DevicePairParams) -> Result<DevicePairResponse, RpcError> {
        let bridge = self.bridge(rho_protocol::DEVICE_PAIR)?;
        if params.name.is_some() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "the fake daemon pairs devices that name themselves alone",
            ));
        }
        Ok(lock(&bridge.tokens).mint(&bridge.address, MACHINE))
    }

    fn list(&self, this_device: Option<&str>) -> Result<DeviceListResponse, RpcError> {
        let bridge = self.bridge(rho_protocol::DEVICE_LIST)?;
        let devices = lock(&bridge.tokens)
            .devices()
            .into_iter()
            .map(|token| {
                let device = Device::new(token.name.clone())
                    .with_platform(token.platform.clone())
                    .with_client_id(token.client_id.clone())
                    .with_vouched_by(token.vouched_by.clone())
                    .with_paired_at(Some(token.paired_at))
                    .with_push(self.pushes.get(&token.name).map(|push| push.environment));
                if self.bridged.values().any(|name| *name == token.name) {
                    device.connected_now()
                } else {
                    device
                }
            })
            .collect();
        Ok(DeviceListResponse::listing(devices).with_this_device(this_device.map(str::to_owned)))
    }

    fn revoke(&mut self, name: &str) -> Result<DeviceRevokeResponse, RpcError> {
        let bridge = self.bridge(rho_protocol::DEVICE_REVOKE)?;
        let revoked = lock(&bridge.tokens).revoke(name);
        // Its connections stay open here, but are no device's now.
        self.bridged.retain(|_, device| device != name);
        self.pushes.remove(name);
        Ok(if revoked {
            DeviceRevokeResponse::revoked()
        } else {
            DeviceRevokeResponse::was_not_paired()
        })
    }

    /// The bridge set up, and the caller's own bridge `device`, which a
    /// push registration is always for, or why `method` is refused, in
    /// rho's order.
    fn own_device(&self, method: &str, device: Option<&str>) -> Result<(&SetUp, String), RpcError> {
        self.served(method)?;
        let device = device.ok_or_else(|| {
            RpcError::new(
                ErrorCode::NotABridgeDevice,
                "only a device connected through the bridge with its own token may use push",
            )
        })?;
        Ok((self.bridge(method)?, device.to_owned()))
    }

    fn register_push(
        &mut self,
        device: Option<&str>,
        params: DevicePushRegisterParams,
    ) -> Result<DevicePushRegisterResponse, RpcError> {
        let (bridge, device) = self.own_device(rho_protocol::DEVICE_PUSH_REGISTER, device)?;
        check_registration(&params)?;
        if !lock(&bridge.tokens)
            .devices()
            .iter()
            .any(|token| token.name == device)
        {
            return Err(RpcError::new(
                ErrorCode::NotABridgeDevice,
                format!("device {device} is no longer paired"),
            ));
        }
        let moved_from = self
            .pushes
            .iter()
            .find(|(other, push)| **other != device && push.token == params.token)
            .map(|(other, _)| other.clone());
        if let Some(other) = &moved_from {
            self.pushes.remove(other);
        }
        self.pushes.insert(
            device.clone(),
            Registration {
                token: params.token,
                environment: params.push_environment,
            },
        );
        Ok(DevicePushRegisterResponse::registered(device).with_moved_from(moved_from))
    }

    fn unregister_push(
        &mut self,
        device: Option<&str>,
    ) -> Result<DevicePushUnregisterResponse, RpcError> {
        let (_, device) = self.own_device(rho_protocol::DEVICE_PUSH_UNREGISTER, device)?;
        Ok(if self.pushes.remove(&device).is_some() {
            DevicePushUnregisterResponse::unregistered()
        } else {
            DevicePushUnregisterResponse::was_not_registered()
        })
    }
}

/// Refuses a registration whose token, push environment or key rho
/// refuses, as `InvalidParams`.
fn check_registration(params: &DevicePushRegisterParams) -> Result<(), RpcError> {
    let token_ok = (1..=PUSH_TOKEN_MAX).contains(&params.token.len())
        && params
            .token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    let refusal = if !token_ok {
        format!("the push token must be 1 to {PUSH_TOKEN_MAX} ASCII letters, digits, '-' or '_'")
    } else if params.push_environment == PushEnvironment::Unknown {
        "the push environment must be `sandbox` or `production`".to_owned()
    } else if check_push_key(&params.key).is_err() {
        "the push key must be 32 bytes of X25519 public key in unpadded base64url".to_owned()
    } else {
        return Ok(());
    };
    Err(RpcError::new(ErrorCode::InvalidParams, refusal))
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; the state answers at once"
)]
impl DeviceService for Fake {
    fn bridged(&self, caller: &Caller) {
        if let Some(device) = caller.bridge_device() {
            self.lock()
                .devices
                .bridged
                .insert(caller.connection, device.to_owned());
        }
    }

    fn left(&self, connection: ConnectionId) {
        self.lock().devices.bridged.remove(&connection);
    }

    async fn pair(
        &self,
        _: Caller,
        params: DevicePairParams,
    ) -> Result<DevicePairResponse, RpcError> {
        self.lock().devices.pair(&params)
    }

    async fn list(
        &self,
        caller: Caller,
        _: DeviceListParams,
    ) -> Result<DeviceListResponse, RpcError> {
        let (listed, wait) = {
            let mut state = self.lock();
            let listed = state.devices.list(caller.bridge_device());
            (listed, state.answer_holds.of(Answers::DeviceLists).arrive())
        };
        hold::released(wait).await?;
        listed
    }

    async fn revoke(
        &self,
        _: Caller,
        params: DeviceRevokeParams,
    ) -> Result<DeviceRevokeResponse, RpcError> {
        self.lock().devices.revoke(&params.name)
    }

    async fn revoke_everywhere(
        &self,
        _: Caller,
        params: rho_protocol::DeviceRevokeEverywhereParams,
    ) -> Result<rho_protocol::DeviceRevokeEverywhereResponse, RpcError> {
        Fake::revoke_everywhere(self, &params)
    }

    async fn revokes(
        &self,
        _: Caller,
        _: rho_protocol::DeviceRevokesParams,
    ) -> Result<rho_protocol::DeviceRevokesResponse, RpcError> {
        Fake::revokes(self)
    }

    async fn dismiss_revoke(
        &self,
        _: Caller,
        params: rho_protocol::DeviceRevokesDismissParams,
    ) -> Result<rho_protocol::DeviceRevokesDismissResponse, RpcError> {
        Fake::dismiss_revoke(self, &params)
    }

    async fn vouch(
        &self,
        _: Caller,
        params: DeviceVouchParams,
    ) -> Result<VouchedPairing, RpcError> {
        Fake::vouch(self, &params)
    }

    async fn push_register(
        &self,
        caller: Caller,
        params: DevicePushRegisterParams,
    ) -> Result<DevicePushRegisterResponse, RpcError> {
        self.lock()
            .devices
            .register_push(caller.bridge_device(), params)
    }

    async fn push_unregister(
        &self,
        caller: Caller,
        _: DevicePushUnregisterParams,
    ) -> Result<DevicePushUnregisterResponse, RpcError> {
        self.lock().devices.unregister_push(caller.bridge_device())
    }
}

impl FakeDaemon {
    /// Has the bridge at `address`, whose tokens are `tokens`, set up for
    /// this daemon.
    pub(crate) fn set_up_bridge(&self, address: String, tokens: SharedTokens) {
        self.mint_on(address.clone(), std::sync::Arc::clone(&tokens));
        self.service.lock().devices.bridge = Some(SetUp { address, tokens });
    }

    /// Has `rho/mesh/listen` set up the bridge at `address`, whose tokens
    /// are `tokens`; none is until then.
    pub(crate) fn keep_bridge(&self, address: String, tokens: SharedTokens) {
        self.service.lock().devices.on_listen = Some(SetUp { address, tokens });
    }
}
