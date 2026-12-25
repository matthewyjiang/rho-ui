//! Ending a key of this app's own on the machine it opens, once the app
//! has no more use for it: its machine was removed, another key replaced
//! it, or a code got it for a machine that has one already.
//!
//! A key pasted whole may be another app's too, so only one that a
//! one-time code gave this client is ended: rho 3.19 lists each device's
//! client. It goes by the name its own connection has there, never by the
//! client, which another key of this app's shares.

use rho_protocol::DeviceClientId;

use super::{BridgeRefusal, BridgeRoute, BridgeTarget, BridgeToken};
use crate::{
    connection::CONNECT_TIMEOUT, exec, Daemon, DaemonError, DaemonId, DaemonTarget, KeyThere,
};

/// Ends `key` on the machine `route` leads to if it is `client`'s own, and
/// says what became of it. With `daemon`, only if that daemon answers.
/// Takes no longer than [`CONNECT_TIMEOUT`], and runs on the I/O runtime.
pub async fn end_key(
    route: BridgeRoute,
    key: BridgeToken,
    client: DeviceClientId,
    daemon: Option<DaemonId>,
) -> KeyThere {
    let ending = exec::on_io(async move {
        exec::within(
            CONNECT_TIMEOUT,
            Box::pin(end(route, key, &client, daemon.as_ref())),
        )
        .await
    });
    match ending.await {
        Ok(Ok(there)) => there,
        Ok(Err(_)) | Err(_) => KeyThere::Stays,
    }
}

/// Ends `old` as [`end_key`] does, on the machine `route` leads to, where
/// `new` has replaced it. `old` goes only to the daemon that has it already:
/// `known`, once that has taken `new`.
pub async fn end_replaced_key(
    route: BridgeRoute,
    old: BridgeToken,
    new: BridgeToken,
    client: DeviceClientId,
    known: DaemonId,
) -> KeyThere {
    let target = BridgeTarget::with_token(route.clone(), new);
    let answers = exec::on_io(async move {
        let connecting = Box::pin(Daemon::connect(DaemonTarget::Bridge(target)));
        let (daemon, _events) = exec::within(CONNECT_TIMEOUT, connecting).await.ok()?.ok()?;
        let answers = daemon.info().identity().map(|identity| identity.id.clone());
        daemon.close();
        answers
    });
    if !matches!(answers.await, Ok(Some(daemon)) if daemon == known) {
        return KeyThere::Stays;
    }
    end_key(route, old, client, Some(known)).await
}

async fn end(
    route: BridgeRoute,
    key: BridgeToken,
    client: &DeviceClientId,
    expected: Option<&DaemonId>,
) -> KeyThere {
    let target = BridgeTarget::with_token(route, key);
    let connect = || Daemon::connect(DaemonTarget::Bridge(target.clone()));
    let daemon = match connect().await {
        Ok((daemon, _events)) => daemon,
        // Revoked or replaced there already.
        Err(DaemonError::Bridge(BridgeRefusal::Token)) => return KeyThere::Gone,
        Err(_) => return KeyThere::Stays,
    };
    let answers = daemon.info().identity().map(|identity| &identity.id);
    let ended = if expected.is_none() || expected == answers {
        end_own(&daemon, client).await
    } else {
        Some(KeyThere::Stays)
    };
    daemon.close();
    if let Some(there) = ended {
        return there;
    }
    // Ending a key cuts what it opened, perhaps before the answer came.
    match connect().await {
        Err(DaemonError::Bridge(BridgeRefusal::Token)) => KeyThere::Gone,
        Ok((daemon, _events)) => {
            daemon.close();
            KeyThere::Stays
        }
        Err(_) => KeyThere::Stays,
    }
}

/// Ends the key `daemon`'s connection was opened with, if it is `client`'s.
/// `None` if the daemon doesn't answer, or no longer lists that key.
async fn end_own(daemon: &Daemon, client: &DeviceClientId) -> Option<KeyThere> {
    let devices = daemon.devices().await.ok()?;
    let own = devices.into_iter().find(|paired| paired.this_device)?;
    if own.device.client_id.as_ref() != Some(client) {
        return Some(KeyThere::Stays);
    }
    // Not paired any more is as good.
    daemon.revoke_device(&own.device.name).await.ok()?;
    Some(KeyThere::Gone)
}
