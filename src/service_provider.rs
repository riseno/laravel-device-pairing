use laravel::auth::Authenticatable;
use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::http::DeviceGuard;
use crate::{DevicePairingConfig, HasDevices, console};

laravel::db::migrations!(fn migrations = "database/migrations");

/// Registers device pairing: the migration (`device_pairings` and `device_tokens`), a
/// [`DeviceGuard`] for each owner model, and `device-pairing:prune` hourly. With the `organization`
/// feature, an organization's purge deletes its pairings and devices. Booting fails, naming the
/// setting, for a setting out of range.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_device_pairing::DevicePairingServiceProvider;
/// # use laravel::auth::Authenticatable;
/// # #[laravel::model::model(table = "people")] pub struct Person { pub id: laravel::str::Uuid }
/// # impl laravel_device_pairing::HasDevices for Person {}
/// # impl Authenticatable for Person {
/// #     type Id = laravel::str::Uuid;
/// #     fn auth_id(&self) -> laravel::str::Uuid { self.id }
/// #     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
/// #     fn remember_token(&self) -> Option<&str> { None }
/// # }
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(DevicePairingServiceProvider::new().guard::<Person>());
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Default)]
pub struct DevicePairingServiceProvider {
    guards: Vec<Guard>,
}

/// A guard to register: its model, by its type's name and its morph name, and how.
#[derive(Clone)]
struct Guard {
    model: &'static str,
    morph: &'static str,
    register: fn(&mut Registrar),
}

impl DevicePairingServiceProvider {
    /// The provider, without guards: enough to make pairings and claim them.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the guard for devices paired to `M`, so
    /// [`authenticate_device::<M>()`](crate::authenticate_device) can protect routes. Register it
    /// once for each model devices sign in as; booting fails for two whose morph names are the
    /// same, as a device of one would sign in as the other.
    #[must_use]
    pub fn guard<M: HasDevices + Authenticatable>(mut self) -> Self {
        self.guards.push(Guard {
            model: std::any::type_name::<M>(),
            morph: M::META.morph,
            register: |app| {
                app.singleton(async |_| Ok(DeviceGuard::<M>::new()));
            },
        });
        self
    }
}

impl ServiceProvider for DevicePairingServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        for guard in &self.guards {
            (guard.register)(app);
        }
        console::register(app);
        #[cfg(feature = "organization")]
        app.events().listen(forget_organization);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        for (i, guard) in self.guards.iter().enumerate() {
            if let Some(other) = self.guards[..i]
                .iter()
                .find(|other| other.model != guard.model && other.morph == guard.morph)
            {
                return Err(laravel::abort_with(
                    500,
                    format!(
                        "{} and {} have the same morph name, `{}`, so a device of one would sign in as the other: give one another with #[model(morph = \"..\")]",
                        other.model, guard.model, guard.morph
                    ),
                ));
            }
        }
        app.config()
            .section::<DevicePairingConfig>()
            .check()
            .map_err(|message| laravel::abort_with(500, message))
    }
}

/// A purged organization's pairings and devices go with it.
#[cfg(feature = "organization")]
async fn forget_organization(
    event: laravel::event::Event<laravel_organization::OrganizationPurged>,
) -> laravel::Result<()> {
    use crate::{DeviceToken, Pairing};

    let id = event.organization.id;
    // Pairings first: a claim that spent one before this commits its token before the tokens go,
    // and one after finds nothing to spend...
    Pairing::query()
        .filter(Pairing::organization_id.eq(id))
        .delete()
        .await?;
    DeviceToken::query()
        .filter(DeviceToken::organization_id.eq(id))
        .delete()
        .await?;
    Ok(())
}
