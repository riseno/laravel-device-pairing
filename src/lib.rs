#![doc = include_str!("../README.md")]

mod config;
mod console;
mod error;
mod events;
mod http;
mod models;
mod secrets;
mod service_provider;

pub use config::DevicePairingConfig;
pub use error::Error;
pub use events::{DevicePaired, DeviceRevoked};
pub use http::{
    CheckAbilities, CheckForAnyAbility, ClaimDevice, CurrentDevice, DeviceGuard, authenticate,
    claim,
};
pub use models::{
    DeviceToken, HasDevices, NewPairing, PairedDevice, Pairing, PendingClaim, PendingPairing,
};
pub use service_provider::DevicePairingServiceProvider;

/// What most code needs: `use laravel_device_pairing::prelude::*;`.
pub mod prelude {
    pub use crate::{
        CheckAbilities, CheckForAnyAbility, CurrentDevice, DevicePairingServiceProvider,
        DeviceToken, HasDevices, Pairing,
    };
}
