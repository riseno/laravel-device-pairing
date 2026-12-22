use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

use laravel::auth::{Authenticatable, Authenticate, AuthenticateVia, RequestGuard};
use laravel::axum::extract::FromRequestParts;
use laravel::axum::http::request::Parts;
use laravel::http::Request;

use crate::{DevicePairingConfig, DeviceToken, HasDevices};

/// The guard for device tokens owned by `M`, which [`authenticate`] runs: it finds the
/// `Authorization: Bearer` token, refuses one that's idle, another type's or, with the
/// `organization` feature, another organization's, loads its owner, and records when it was used.
/// Register it with [`DevicePairingServiceProvider::guard`](crate::DevicePairingServiceProvider::guard).
pub struct DeviceGuard<M> {
    marker: PhantomData<fn() -> M>,
}

impl<M> DeviceGuard<M> {
    pub(crate) const fn new() -> Self {
        Self {
            marker: PhantomData,
        }
    }
}

impl<M> fmt::Debug for DeviceGuard<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("DeviceGuard")
            .field(&std::any::type_name::<M>())
            .finish()
    }
}

impl<M: HasDevices + Authenticatable> RequestGuard for DeviceGuard<M> {
    type User = M;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<M>> {
        let Some(token) = request.bearer_token() else {
            return Ok(None);
        };
        let Some(mut device) = DeviceToken::find_token(token).await? else {
            return Ok(None);
        };
        if device.owner_type != M::META.morph || device.is_idle(&DevicePairingConfig::current()) {
            return Ok(None);
        }
        // One paired outside any organization, as before the feature was on, works in none: in a
        // guard before IdentifyOrganization, it would pass, then work in whichever the request
        // names...
        #[cfg(feature = "organization")]
        if device.organization_id == 0
            || device.organization_id != crate::models::owner::current_organization()
        {
            return Err(crate::Error::OtherOrganization.into());
        }
        let Some(owner) = device.owner::<M>().await? else {
            return Ok(None);
        };
        device.touch().await?;
        request.extensions_mut().insert(device);
        Ok(Some(owner))
    }
}

/// The middleware that lets through only requests with a device token owned by an `M`, as
/// `auth:sanctum` does for API tokens. On those routes `Auth<M>` is the owner, and
/// [`CurrentDevice`] the device:
///
/// ```no_run
/// use laravel::routing::Router;
/// # use laravel::auth::Authenticatable;
/// # #[laravel::model::model(table = "people")] pub struct Person { pub id: laravel::str::Uuid }
/// # impl laravel_device_pairing::HasDevices for Person {}
/// # impl Authenticatable for Person {
/// #     type Id = laravel::str::Uuid;
/// #     fn auth_id(&self) -> laravel::str::Uuid { self.id }
/// #     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
/// #     fn remember_token(&self) -> Option<&str> { None }
/// # }
/// # async fn index() {}
///
/// pub fn routes(route: &mut Router) {
///     route.middleware(laravel_device_pairing::authenticate::<Person>()).group(|route| {
///         route.get("/chores", index);
///     });
/// }
/// ```
///
/// A guest, or a token that's wrong, revoked, idle or another model's, gets the framework's
/// `401`. With the `organization` feature, put `IdentifyOrganization::guests()` before it: a
/// token works only in the organization it was paired in, and elsewhere gets
/// [`Error::OtherOrganization`](crate::Error::OtherOrganization), a `403`.
pub fn authenticate<M: HasDevices + Authenticatable>() -> AuthenticateVia<DeviceGuard<M>> {
    Authenticate::via::<DeviceGuard<M>>()
}

/// The device token a request came with, on a route behind [`authenticate`]; a `401` elsewhere.
///
/// ```no_run
/// use laravel::http::Json;
/// use laravel_device_pairing::{CurrentDevice, DeviceToken};
///
/// pub async fn show(CurrentDevice(device): CurrentDevice) -> Json<DeviceToken> {
///     Json(device)
/// }
/// ```
#[derive(Clone, Debug)]
pub struct CurrentDevice(pub DeviceToken);

impl Deref for CurrentDevice {
    type Target = DeviceToken;

    fn deref(&self) -> &DeviceToken {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentDevice {
    type Rejection = laravel::Error;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> laravel::Result<Self> {
        current(parts.extensions.get::<DeviceToken>())
    }
}

/// The device the guard put on the request, or a `401`.
pub(crate) fn current(device: Option<&DeviceToken>) -> laravel::Result<CurrentDevice> {
    device
        .cloned()
        .map(CurrentDevice)
        .ok_or_else(|| laravel::abort(401))
}
