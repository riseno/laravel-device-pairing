use std::future::Future;

use laravel::db::Builder;
use laravel::model::Model;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{DeviceToken, Pairing, PendingPairing};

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
pub trait HasDevices: Model {
    /// A new pairing for this model: a short single-use code, and the URL a QR code holds, for the
    /// new device to claim. Authorise the request first: whoever holds the code gets a device
    /// token for this model. With the `organization` feature, make it in the model's
    /// organization; outside any, it fails with [`Error::NoOrganization`](crate::Error::NoOrganization).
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
        PendingPairing::new(Self::META.morph, key_of(self))
    }

    /// Its devices' tokens, as a query: `.get()`, `.count()`, or `.latest(DeviceToken::last_used_at)`.
    ///
    /// ```no_run
    /// # async fn example(maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<()> {
    /// for device in maya.devices().get().await? {
    ///     println!("{} last used {:?}", device.name, device.last_used_at);
    /// }
    /// # Ok(()) }
    /// ```
    fn devices(&self) -> Builder<DeviceToken> {
        DeviceToken::query().filter(
            DeviceToken::owner_type.eq(Self::META.morph) & DeviceToken::owner_id.eq(key_of(self)),
        )
    }

    /// Signs every one of its devices out, dispatching
    /// [`DeviceRevoked`](crate::DeviceRevoked) for each, and says how many there were. Its codes
    /// that no device has claimed yet stop working too.
    ///
    /// ```no_run
    /// # async fn example(maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<()> {
    /// let signed_out = maya.revoke_devices().await?;
    /// # Ok(()) }
    /// ```
    fn revoke_devices(&self) -> impl Future<Output = laravel::Result<u64>> + Send {
        let pairings = Pairing::query()
            .filter(Pairing::owner_type.eq(Self::META.morph) & Pairing::owner_id.eq(key_of(self)));
        let devices = self.devices();
        async move {
            // The codes first: a claim that spent one before has its token in the list, and one
            // after finds nothing to spend...
            pairings.delete().await?;
            let mut revoked = 0;
            for device in devices.get().await? {
                if device.revoke().await? {
                    revoked += 1;
                }
            }
            Ok(revoked)
        }
    }
}

/// `model`'s key as the tables keep it.
fn key_of<M: Model>(model: &M) -> String {
    M::META.key.get(model).to_string()
}

/// A key the tables keep as text, back as `K`: a UUID, a ULID or a string as a JSON string, an
/// integer as a JSON number. `None` when it isn't a `K`.
pub(crate) fn parse_key<K: DeserializeOwned>(text: &str) -> Option<K> {
    serde_json::from_value(Value::String(text.to_owned()))
        .or_else(|_| serde_json::from_str(text))
        .ok()
}

/// The current organization's key, `0` outside one.
#[cfg(feature = "organization")]
pub(crate) fn current_organization() -> i64 {
    laravel_organization::Organization::current().map_or(0, |organization| organization.id)
}

/// Without the `organization` feature, every pairing and device is in organization `0`.
#[cfg(not(feature = "organization"))]
pub(crate) const fn current_organization() -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use laravel::str::Uuid;

    use super::*;

    #[test]
    fn keys_come_back_as_their_own_type() {
        let uuid = Uuid::nil();
        assert_eq!(parse_key::<Uuid>(&uuid.to_string()), Some(uuid));
        assert_eq!(parse_key::<i64>("42"), Some(42));
        assert_eq!(parse_key::<u64>("42"), Some(42));
        assert_eq!(parse_key::<String>("42").as_deref(), Some("42"));
        assert_eq!(
            parse_key::<String>("\"quoted\"").as_deref(),
            Some("\"quoted\"")
        );
        assert_eq!(parse_key::<i64>("forty-two"), None);
        assert_eq!(parse_key::<Uuid>("42"), None);
    }
}
