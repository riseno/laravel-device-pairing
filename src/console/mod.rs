//! `device-pairing:prune`, scheduled hourly.

use laravel::console::{Console, clap};
use laravel::container::Registrar;
use laravel::time::{Dates, ToSpan};

use crate::{DevicePairingConfig, DeviceToken, Pairing};

/// Delete the pairings that expired, and the device tokens unused for `DEVICE_PAIRING_IDLE_DAYS`.
#[derive(clap::Parser)]
#[command(name = "device-pairing:prune")]
pub(crate) struct Prune;

#[laravel::console::command]
impl Prune {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let now = laravel::now().timestamp();
        let pairings = Pairing::query()
            .filter(Pairing::expires_at.le(now))
            .delete()
            .await?;
        console.info(format!("Pruned {pairings} expired pairings."));

        let days = DevicePairingConfig::current().idle_days;
        if days > 0 {
            let cutoff = now.minus(days.days());
            let idle = DeviceToken::last_used_at.le(cutoff)
                | (DeviceToken::last_used_at.is_null() & DeviceToken::created_at.le(cutoff));
            let tokens = DeviceToken::query().filter(idle).delete().await?;
            console.info(format!(
                "Pruned {tokens} device tokens unused for {days} days."
            ));
        }
        Ok(())
    }
}

/// Register the command and its schedule.
pub(crate) fn register(app: &mut Registrar) {
    app.commands().add::<Prune>();
    app.schedule().command("device-pairing:prune").hourly();
}
