//! What the package dispatches. Each goes once its change is made, and a listener's error is
//! reported, not returned, so a failing listener never fails a pairing or a sign-out.

use laravel::event::Event;

use crate::DeviceToken;

/// A device claimed a pairing and has its token.
///
/// ```no_run
/// use laravel::event::{Event, listener};
/// use laravel_device_pairing::DevicePaired;
///
/// #[listener]
/// pub async fn audit(event: Event<DevicePaired>) -> laravel::Result<()> {
///     println!("{} paired to {} {}", event.device.name, event.device.owner_type, event.device.owner_id);
///     Ok(())
/// }
/// ```
#[derive(Clone, Debug, Event)]
pub struct DevicePaired {
    pub device: DeviceToken,
}

/// A device's token was revoked, one at a time or with all of its owner's.
///
/// ```no_run
/// use laravel::event::{Event, listener};
/// use laravel_device_pairing::DeviceRevoked;
///
/// #[listener]
/// pub async fn audit(event: Event<DeviceRevoked>) -> laravel::Result<()> {
///     println!("{} signed out", event.device.name);
///     Ok(())
/// }
/// ```
#[derive(Clone, Debug, Event)]
pub struct DeviceRevoked {
    pub device: DeviceToken,
}

/// Dispatch `event`, reporting a listener's error instead of returning it.
pub(crate) async fn dispatch<E: Send + Sync + 'static>(event: E) {
    if let Err(error) = laravel::event::dispatch(event).await {
        laravel::report(error);
    }
}
