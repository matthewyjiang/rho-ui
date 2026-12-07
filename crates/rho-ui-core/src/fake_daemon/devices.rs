//! The fake daemon's devices paired with its machine's bridge,
//! `rho/device/*`, which act on the tokens of the bridge set up for it
//! ([`crate::fake_bridge::FakeBridge::set_up`]), as rho's act on the store
//! its bridge reads: a pairing mints a code that bridge redeems, the list
//! is its tokens, sorted by name, each connected while a connection it
//! opened through the bridge stays, and a revoke deletes one, so the
//! bridge refuses it from the next upgrade on. It closes none of the
//! connections open, but no longer lists the device connected.
//!
//! Until a bridge is set up, each is refused as `BridgeNotSetUp`. With
//! [`super::Script::devices`] [`DeviceMethods::Missing`], or a
//! [`super::Script::host`] from before rho 3.12, the daemon is from before
//! paired devices.

use std::collections::HashMap;

use rho_protocol::{
    Caller, ConnectionId, Device, DeviceListParams, DeviceListResponse, DevicePairParams,
    DevicePairResponse, DeviceRevokeParams, DeviceRevokeResponse, DeviceService, ErrorCode,
    RpcError,
};

use super::{host::HostMethods, service::Fake, FakeDaemon};
use crate::fake_bridge::{lock, SharedTokens};

/// The machine's name, in the pairings it mints.
const MACHINE: &str = "devbox";

/// Whether the fake daemon serves `rho/device/*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceMethods {
    /// It names `devices` and `devices_in_bridge_store`, and serves them.
    #[default]
    Served,
    /// As a daemon from before paired devices: it names neither, and
    /// answers each call `MethodNotFound`.
    Missing,
}

/// The fake daemon's paired devices.
#[derive(Debug, Default)]
pub(super) struct FakeDevices {
    pub(super) methods: DeviceMethods,
    /// The bridge set up for it.
    bridge: Option<SetUp>,
    /// Each open connection a bridge opened, and the device it named.
    bridged: HashMap<ConnectionId, String>,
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
            HostMethods::Served | HostMethods::ShellAlone => methods,
            HostMethods::NoShell | HostMethods::Missing => DeviceMethods::Missing,
        };
        Self {
            methods,
            ..Self::default()
        }
    }

    /// The bridge set up, or why `method` is refused.
    fn bridge(&self, method: &str) -> Result<&SetUp, RpcError> {
        if self.methods == DeviceMethods::Missing {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {method}"),
            ));
        }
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
                    .with_paired_at(Some(token.paired_at));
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
        Ok(if revoked {
            DeviceRevokeResponse::revoked()
        } else {
            DeviceRevokeResponse::was_not_paired()
        })
    }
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
        self.lock().devices.list(caller.bridge_device())
    }

    async fn revoke(
        &self,
        _: Caller,
        params: DeviceRevokeParams,
    ) -> Result<DeviceRevokeResponse, RpcError> {
        self.lock().devices.revoke(&params.name)
    }
}

impl FakeDaemon {
    /// Has the bridge at `address`, whose tokens are `tokens`, set up for
    /// this daemon.
    pub(crate) fn set_up_bridge(&self, address: String, tokens: SharedTokens) {
        self.service.lock().devices.bridge = Some(SetUp { address, tokens });
    }
}
