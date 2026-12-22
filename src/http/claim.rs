use laravel::http::{Json, StatusCode};
use laravel::validation::ValidRequest;

use crate::{PairedDevice, Pairing};

/// What a new device sends to [`claim`]: the code, from the QR code's URL or typed in, and what
/// the device is.
#[laravel::input]
#[validate(anyone)]
pub struct ClaimDevice {
    /// The pairing code, such as `K7QF-M2XD`.
    #[validate(required, max_length(32))]
    pub code: String,
    /// The device's name, such as `Maya's iPad`.
    #[validate(required, max_length(255))]
    pub name: String,
    /// The device's model, such as `iPad13,1`.
    #[validate(max_length(255))]
    pub model: Option<String>,
}

/// The handler a new device posts its code to, `{"code", "name", "model"}`, which answers `201`
/// with `{"token", "device"}` (see [`PairedDevice`]). Mount it where the app wants it, outside
/// any guard and outside `IdentifyOrganization`, since the device has no token yet and the code
/// names its organization:
///
/// ```no_run
/// # use laravel::routing::Router;
/// # fn routes(route: &mut Router) {
/// route.post("/devices/pair", laravel_device_pairing::claim);
/// # }
/// ```
///
/// A wrong, expired or used code is a `422` ([`Error::InvalidCode`](crate::Error::InvalidCode)),
/// and more than `DEVICE_PAIRING_CLAIMS_PER_MINUTE` from one IP address a `429` with
/// `Retry-After`.
///
/// # Errors
///
/// As [`Pairing::claim`], and the input's validation.
pub async fn claim(
    request: ValidRequest<ClaimDevice>,
) -> laravel::Result<(StatusCode, Json<PairedDevice>)> {
    let mut claim = Pairing::claim(&request.code, &request.name).ip(request.request().ip());
    if let Some(model) = &request.model {
        claim = claim.model(model);
    }
    Ok((StatusCode::CREATED, Json(claim.await?)))
}
