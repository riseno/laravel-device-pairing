#![doc = include_str!("../README.md")]

mod config;
mod console;
mod error;
mod events;
mod http;
mod models;
mod secrets;
mod service_provider;

use laravel::model::Model;

pub use config::DevicePairingConfig;
pub use error::Error;
pub use events::{DevicePaired, DeviceRevoked};
pub use http::{
    CheckDeviceAbilities, CheckForAnyDeviceAbility, ClaimDevice, CurrentDevice, DeviceGuard,
    authenticate_device, claim,
};
pub use models::{
    DeviceToken, Devices, NewPairing, PairedDevice, Pairing, PendingClaim, PendingPairing,
};
pub use service_provider::DevicePairingServiceProvider;

/// What most code needs: `use laravel_device_pairing::prelude::*;`.
pub mod prelude {
    pub use crate::{
        CheckDeviceAbilities, CheckForAnyDeviceAbility, CurrentDevice,
        DevicePairingServiceProvider, DeviceToken, HasDevices, Pairing,
    };
}

/// A model that devices pair to, such as a person, a household or a kiosk's location, whatever
/// its key: an integer, a `Uuid`, a `Ulid` or a `String`. Implement it with an empty `impl`:
///
/// ```no_run
/// use laravel::model::model;
/// use laravel::str::Uuid;
/// use laravel_device_pairing::HasDevices;
///
/// #[model(table = "people")]
/// pub struct Person {
///     pub id: Uuid,
///     pub name: String,
/// }
///
/// impl HasDevices for Person {}
///
/// # async fn example(maya: Person) -> laravel::Result<()> {
/// let pairing = maya.pair_device().abilities(["chores:read"]).await?;
/// println!("show {} as a QR code", pairing.url);
/// # Ok(()) }
/// ```
///
/// Its devices are kept by its morph name (`person`, or `#[model(morph = "..")]`) and its key as
/// text, as Laravel's polymorphic relations keep a model.
// Defined here rather than in `models`: in the "perhaps you want to import it" help for a crate
// reached only through another one, as an app's tests reach it, rustc names a trait by the module
// that defines it, and that one is private.
pub trait HasDevices: Model {
    /// A new pairing for this model: a short single-use code, and the URL a QR code holds, for the
    /// new device to claim. Authorise the request first: whoever holds the code gets a device
    /// token for this model. With the `organization` feature, make it in the model's
    /// organization; outside any, it fails with [`Error::NoOrganization`].
    /// Await it as it is for every ability (`["*"]`) and `DEVICE_PAIRING_MINUTES`, or set them
    /// first:
    ///
    /// ```no_run
    /// use laravel::time::ToSpan;
    /// # async fn example(maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<()> {
    /// let pairing = maya
    ///     .pair_device()
    ///     .abilities(["chores:read", "chores:complete"])
    ///     .expires_in(5.minutes())
    ///     .await?;
    ///
    /// pairing.code; // "K7QF-M2XD", to type in
    /// pairing.url;  // "https://example.com/pair?code=K7QFM2XD", for the QR code
    /// # Ok(()) }
    /// ```
    fn pair_device(&self) -> PendingPairing {
        PendingPairing::new(Self::META.morph, models::key_of(self))
    }

    /// Its devices: [`Devices`], to list them, find one, or sign them all out with
    /// [`revoke`](Devices::revoke).
    fn devices(&self) -> Devices {
        Devices::new(Self::META.morph, models::key_of(self))
    }
}
