use laravel::http::{Middleware, Next, Request, Response};

use crate::http::guard::current;
use crate::{DeviceToken, Error};

/// Lets a request through only when its device token has every one of the abilities: Sanctum's
/// `CheckAbilities` (`abilities:..`) for device tokens, named apart so an app can use both. Put it
/// after
/// [`authenticate_device`](crate::authenticate_device):
///
/// ```no_run
/// # use laravel::routing::Router;
/// # async fn complete() {}
/// use laravel_device_pairing::CheckDeviceAbilities;
///
/// # fn routes(route: &mut Router) {
/// route
///     .post("/chores/{chore}/done", complete)
///     .middleware(CheckDeviceAbilities::new(["chores:complete"]));
/// # }
/// ```
///
/// A token without one gets [`Error::MissingAbility`], a `403`; a request without a device token
/// gets [`Error::Unauthenticated`], a `401`.
#[derive(Clone, Debug)]
pub struct CheckDeviceAbilities {
    abilities: Vec<String>,
}

impl CheckDeviceAbilities {
    /// The middleware for these abilities.
    pub fn new<I, S>(abilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            abilities: abilities.into_iter().map(Into::into).collect(),
        }
    }
}

impl Middleware for CheckDeviceAbilities {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let device = current(request.extension::<DeviceToken>())?;
        if let Some(missing) = self.abilities.iter().find(|ability| device.cant(ability)) {
            return Err(Error::MissingAbility {
                abilities: vec![missing.clone()],
            }
            .into());
        }
        Ok(next.run(request).await)
    }
}

/// Lets a request through when its device token has at least one of the abilities: Sanctum's
/// `CheckForAnyAbility` (`ability:..`) for device tokens.
///
/// ```no_run
/// # use laravel::routing::Router;
/// # async fn index() {}
/// use laravel_device_pairing::CheckForAnyDeviceAbility;
///
/// # fn routes(route: &mut Router) {
/// route
///     .get("/chores", index)
///     .middleware(CheckForAnyDeviceAbility::new(["chores:read", "chores:manage"]));
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct CheckForAnyDeviceAbility {
    abilities: Vec<String>,
}

impl CheckForAnyDeviceAbility {
    /// The middleware for these abilities.
    pub fn new<I, S>(abilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            abilities: abilities.into_iter().map(Into::into).collect(),
        }
    }
}

impl Middleware for CheckForAnyDeviceAbility {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let device = current(request.extension::<DeviceToken>())?;
        if !self.abilities.iter().any(|ability| device.can(ability)) {
            return Err(Error::MissingAbility {
                abilities: self.abilities.clone(),
            }
            .into());
        }
        Ok(next.run(request).await)
    }
}
