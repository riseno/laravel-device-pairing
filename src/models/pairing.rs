use std::future::{Future, IntoFuture};
use std::net::IpAddr;
use std::pin::Pin;

use laravel::db::{self, Json};
use laravel::model::model;
use laravel::rate_limit::{self, Limit};
use laravel::time::{Span, Timestamp, ToSpan};
use serde::Serialize;

use crate::models::owner::current_organization;
use crate::{DevicePaired, DevicePairingConfig, DeviceToken, Error, events, secrets};

/// A row of `device_pairings`: a code waiting for a device, made by
/// [`HasDevices::pair_device`](crate::HasDevices::pair_device) and spent by [`Pairing::claim`].
/// Only the code's HMAC is kept, and it isn't serialized.
#[model(table = "device_pairings")]
pub struct Pairing {
    pub id: i64,
    /// The morph name of the model the device pairs to, such as `person`.
    pub owner_type: String,
    /// That model's key, as text.
    pub owner_id: String,
    /// The organization it was made in, `0` outside one or without the `organization` feature.
    pub organization_id: i64,
    /// The HMAC-SHA256 of the code under `APP_KEY`, in hex.
    #[serde(skip_serializing)]
    pub code_hash: String,
    /// The abilities the device's token will have, such as `["*"]`.
    pub abilities: Json<Vec<String>>,
    pub expires_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A pairing being made by [`HasDevices::pair_device`](crate::HasDevices::pair_device). Await it
/// to store it; with the `organization` feature, outside any organization that fails with
/// [`Error::NoOrganization`].
#[must_use = "a pairing is only made when awaited"]
pub struct PendingPairing {
    owner_type: &'static str,
    owner_id: String,
    abilities: Vec<String>,
    expires_in: Option<Span>,
}

impl PendingPairing {
    pub(crate) fn new(owner_type: &'static str, owner_id: String) -> Self {
        Self {
            owner_type,
            owner_id,
            abilities: vec!["*".to_owned()],
            expires_in: None,
        }
    }

    /// Sets the abilities the device's token will have. The default is `["*"]`, every ability.
    pub fn abilities<I, S>(mut self, abilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.abilities = abilities.into_iter().map(Into::into).collect();
        self
    }

    /// Sets how long the code works, such as `5.minutes()`: 1 to 1440 minutes, as
    /// `DEVICE_PAIRING_MINUTES`, its default; awaiting it fails with a `500` otherwise.
    pub fn expires_in(mut self, lifetime: Span) -> Self {
        self.expires_in = Some(lifetime);
        self
    }
}

impl IntoFuture for PendingPairing {
    type Output = laravel::Result<NewPairing>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let config = DevicePairingConfig::current();
            let organization = current_organization();
            if cfg!(feature = "organization") && organization == 0 {
                return Err(Error::NoOrganization.into());
            }
            let lifetime = self.expires_in.unwrap_or(config.minutes.minutes());
            let now = laravel::now();
            let expires_at = now.checked_add(lifetime)?.timestamp();
            // As DEVICE_PAIRING_MINUTES: a code that works for longer is guessed for longer...
            if !(60..=86_400).contains(&expires_at.duration_since(now.timestamp()).as_secs()) {
                return Err(laravel::abort_with(
                    500,
                    format!("expires_in is {lifetime:#}: give 1 to 1440 minutes"),
                ));
            }
            let code = secrets::random_code()?;
            let pairing = Pairing::create()
                .owner_type(self.owner_type)
                .owner_id(self.owner_id)
                .organization_id(organization)
                .code_hash(secrets::digests(&code)?.remove(0))
                .abilities(Json(self.abilities))
                .expires_at(expires_at)
                .await?;
            Ok(NewPairing {
                url: url(&config, &code),
                code: secrets::shown(&code),
                expires_at: pairing.expires_at,
                pairing,
            })
        })
    }
}

/// The QR code's URL: `DEVICE_PAIRING_URL`, else `APP_URL` with `/pair`, and `code=`.
fn url(config: &DevicePairingConfig, code: &str) -> String {
    let base = config
        .url
        .clone()
        .unwrap_or_else(|| format!("{}/pair", laravel::config().app.url.trim_end_matches('/')));
    let joiner = if base.contains('?') { '&' } else { '?' };
    format!("{base}{joiner}code={code}")
}

/// A new pairing, with its code. Show the code or the URL as a QR code on the signed-in screen;
/// the database keeps neither, so this is the one time they're known.
///
/// As JSON it's `{"code": "K7QF-M2XD", "url": "..", "expires_at": ".."}`, for the app that draws
/// the QR code. It has no `Debug`, so a log line can't hold the code.
#[derive(Clone, Serialize)]
pub struct NewPairing {
    /// The code for a person to type in, such as `K7QF-M2XD`. Case, spaces and dashes don't
    /// matter, and O, I and L read as 0, 1 and 1.
    pub code: String,
    /// What a QR code holds, such as `https://example.com/pair?code=K7QFM2XD`: the
    /// `DEVICE_PAIRING_URL` with the code.
    pub url: String,
    /// When the code stops working.
    pub expires_at: Timestamp,
    /// The stored pairing.
    #[serde(skip)]
    pub pairing: Pairing,
}

#[cfg(feature = "qr")]
impl NewPairing {
    /// The [`url`](Self::url) as an SVG QR code, at least 200 pixels square, black on white, to
    /// put in a page as it is.
    ///
    /// ```no_run
    /// # async fn example(maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<()> {
    /// let svg = maya.pair_device().await?.qr_svg()?;
    /// assert!(svg.contains("<svg"));
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the URL is too long for a QR code, which only a `DEVICE_PAIRING_URL` of
    /// thousands of characters is.
    pub fn qr_svg(&self) -> laravel::Result<String> {
        use qrcode::QrCode;
        use qrcode::render::svg;

        let code = QrCode::new(self.url.as_bytes()).map_err(|error| {
            laravel::abort_with(500, format!("the pairing URL can't be a QR code: {error}"))
        })?;
        Ok(code.render::<svg::Color>().min_dimensions(200, 200).build())
    }
}

impl Pairing {
    /// Claims the pairing whose code a new device sent, giving the device its own token, named
    /// `device_name`, such as `"Maya's iPad"`. Give it the client's IP address, which the
    /// claims a minute count against:
    ///
    /// ```no_run
    /// use laravel_device_pairing::Pairing;
    ///
    /// # async fn example(request: laravel::http::Request) -> laravel::Result<()> {
    /// let paired = Pairing::claim("K7QF-M2XD", "Maya's iPad")
    ///     .model("iPad13,1")
    ///     .ip(request.ip())
    ///     .await?;
    ///
    /// paired.token; // "1|..", for the device's `Authorization: Bearer` header
    /// # Ok(()) }
    /// ```
    ///
    /// The code works once: of two devices that claim it at the same moment, on any servers, one
    /// gets the token and the other [`Error::InvalidCode`], as a used code does. The
    /// [`claim`](crate::claim) handler wraps it for a route.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidCode`] for a code that's wrong, expired or used; the framework's
    /// `TooManyAttempts` (`429`) past `DEVICE_PAIRING_CLAIMS_PER_MINUTE` from one IP address (an
    /// IPv6 /64, and ten times that from its /48), or from everyone without
    /// [`ip`](PendingClaim::ip); [`Error::InTransaction`] inside a database transaction; and the
    /// database's errors.
    pub fn claim(code: impl Into<String>, device_name: impl Into<String>) -> PendingClaim {
        PendingClaim {
            code: code.into(),
            name: device_name.into(),
            model: None,
            ip: None,
        }
    }
}

/// A claim being made by [`Pairing::claim`]. Await it to get the device's token.
#[must_use = "a claim is only made when awaited"]
pub struct PendingClaim {
    code: String,
    name: String,
    model: Option<String>,
    ip: Option<IpAddr>,
}

impl PendingClaim {
    /// Sets the device's model, such as `"iPad13,1"`, for a list of a person's devices.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Sets the client's IP address, whose claims a minute are limited. Without it, every claim
    /// without one shares a single limit.
    pub fn ip(mut self, ip: IpAddr) -> Self {
        self.ip = Some(ip);
        self
    }
}

impl IntoFuture for PendingClaim {
    type Output = laravel::Result<PairedDevice>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            if db::in_transaction()? {
                return Err(Error::InTransaction.into());
            }
            let config = DevicePairingConfig::current();
            let most = u32::try_from(config.claims_per_minute.max(1)).unwrap_or(u32::MAX);
            let limits = match self.ip {
                Some(ip) => limits(ip, most),
                None => vec![(String::new(), most)],
            };
            for (client, most) in limits {
                let key = format!("device-pairing:claims:{client}");
                rate_limit::attempt(&key, Limit::per_minute(most)).await??;
            }

            let code = secrets::typed(&self.code).ok_or(Error::InvalidCode)?;
            let digests = secrets::digests(&code)?;
            let now = laravel::now().timestamp();
            let waiting = Pairing::query()
                .filter(Pairing::code_hash.is_in(digests.clone()) & Pairing::expires_at.gt(now))
                .first()
                .await?
                .filter(|pairing| {
                    digests
                        .iter()
                        .any(|digest| secrets::same(digest, &pairing.code_hash))
                })
                .ok_or(Error::InvalidCode)?;

            // Before the code is spent, so a failure here leaves it to claim again...
            #[cfg(feature = "organization")]
            let organization = slug(waiting.organization_id).await?;
            let secret = secrets::random_token(&config.token_prefix);
            let device = db::transaction(async |_| {
                // The one `DELETE` that spends the code: of claims at the same moment, one finds
                // the row...
                let spent = Pairing::query()
                    .filter(Pairing::id.eq(waiting.id) & Pairing::expires_at.gt(now))
                    .delete()
                    .await?;
                if spent == 0 {
                    return Err(Error::InvalidCode.into());
                }
                DeviceToken::create()
                    .owner_type(waiting.owner_type.as_str())
                    .owner_id(waiting.owner_id.as_str())
                    .organization_id(waiting.organization_id)
                    .name(self.name.as_str())
                    .model(self.model.clone())
                    .token(secrets::token_hash(&secret))
                    .abilities(waiting.abilities.clone())
                    .await
            })
            .await?;

            events::dispatch(DevicePaired {
                device: device.clone(),
            })
            .await;
            Ok(PairedDevice {
                token: format!("{}|{secret}", device.id),
                #[cfg(feature = "organization")]
                organization,
                device,
            })
        })
    }
}

/// The slug of organization `id`, for the device's `X-Organization` header.
#[cfg(feature = "organization")]
async fn slug(id: i64) -> laravel::Result<Option<String>> {
    use laravel_organization::Organization;

    if id == 0 {
        return Ok(None);
    }
    let organization = Organization::query()
        .filter(Organization::id.eq(id))
        .first()
        .await?;
    Ok(organization.map(|organization| organization.slug))
}

/// The limits a claim from `ip` counts against, each with its claims a minute: an IPv4 address
/// (also written as IPv6, `::ffff:203.0.113.7`) at `most`; or an IPv6 address's /64, which one
/// home or phone is usually given whole, at `most`, and its /48 at ten times that, as a tunnel
/// broker gives anyone a /48 of 65,536 /64s.
fn limits(ip: IpAddr, most: u32) -> Vec<(String, u32)> {
    match ip.to_canonical() {
        IpAddr::V4(ip) => vec![(ip.to_string(), most)],
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            vec![
                (format!("{a:x}:{b:x}:{c:x}:{d:x}::/64"), most),
                (format!("{a:x}:{b:x}:{c:x}::/48"), most.saturating_mul(10)),
            ]
        }
    }
}

/// A newly paired device: its token, to give it, and the stored row. Only the token's hash is
/// kept, so this is the one time it's known.
///
/// As JSON it's `{"token": "1|..", "device": {..}}`, and with the `organization` feature
/// `"organization"`, the slug the device sends in the header that
/// `IdentifyOrganization::guests()` reads. It has no `Debug`, so a log line can't hold the token.
#[derive(Clone, Serialize)]
pub struct PairedDevice {
    /// The device's token, as `{id}|{secret}`, for its `Authorization: Bearer` header.
    pub token: String,
    /// The stored device token.
    pub device: DeviceToken,
    /// The slug of the organization the device was paired in, `None` outside one.
    #[cfg(feature = "organization")]
    pub organization: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ipv6_network_counts_as_one_client_and_its_48_as_ten() {
        let ip = |text: &str| limits(text.parse().unwrap(), 10);
        let one = |client: &str, most| (client.to_owned(), most);
        assert_eq!(ip("203.0.113.7"), [one("203.0.113.7", 10)]);
        assert_eq!(ip("::ffff:203.0.113.7"), [one("203.0.113.7", 10)]);
        assert_eq!(
            ip("2001:db8:1:2:aaaa::1"),
            [one("2001:db8:1:2::/64", 10), one("2001:db8:1::/48", 100)]
        );
        assert_eq!(ip("2001:db8:1:2:aaaa::1"), ip("2001:db8:1:2:ffff::9"));
        assert_ne!(ip("2001:db8:1:2::1")[0], ip("2001:db8:1:3::1")[0]);
        assert_eq!(ip("2001:db8:1:2::1")[1], ip("2001:db8:1:3::1")[1]);
    }
}
