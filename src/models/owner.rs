use std::future::Future;

use laravel::db::Builder;
use laravel::model::Model;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{DeviceToken, Pairing};

/// A model's devices, from [`HasDevices::devices`](crate::HasDevices::devices): to list them,
/// find one by its id, or sign them all out.
///
/// ```no_run
/// # async fn example(maya: impl laravel_device_pairing::HasDevices, id: i64) -> laravel::Result<()> {
/// for device in maya.devices().get().await? {
///     println!("{} last used {:?}", device.name, device.last_used_at);
/// }
/// maya.devices().find_or_fail(id).await?.revoke().await?;   // one, by its id in that list
/// maya.devices().revoke().await?;                          // every one
/// # Ok(()) }
/// ```
///
/// It has no `delete`, as Sanctum's `user.tokens()` has: deleting the rows would dispatch no
/// [`DeviceRevoked`](crate::DeviceRevoked) and leave the model's unclaimed codes working, so
/// [`revoke`](Self::revoke) it is.
///
/// ```compile_fail,E0599
/// # async fn example(maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<()> {
/// maya.devices().delete().await?;
/// # Ok(()) }
/// ```
#[derive(Clone, Debug)]
pub struct Devices {
    owner_type: &'static str,
    owner_id: String,
}

impl Devices {
    pub(crate) const fn new(owner_type: &'static str, owner_id: String) -> Self {
        Self {
            owner_type,
            owner_id,
        }
    }

    /// Its devices' tokens as a query, to count, order or page them, such as
    /// `.query().latest(DeviceToken::last_used_at)`. Sign them out with
    /// [`revoke`](Self::revoke), not the query's `delete`.
    pub fn query(&self) -> Builder<DeviceToken> {
        DeviceToken::query().filter(
            DeviceToken::owner_type.eq(self.owner_type)
                & DeviceToken::owner_id.eq(self.owner_id.as_str()),
        )
    }

    /// Every one of its devices, for a list with `name`, `model` and `last_used_at`.
    pub fn get(&self) -> impl Future<Output = laravel::Result<Vec<DeviceToken>>> + Send + use<> {
        self.query().get()
    }

    /// Its device with this id: a `404` for another model's, so a parent can't sign out another
    /// kid's device by its id.
    pub fn find_or_fail(
        &self,
        id: i64,
    ) -> impl Future<Output = laravel::Result<DeviceToken>> + Send + use<> {
        self.query().find_or_fail(id)
    }

    /// Signs every one of its devices out, dispatching [`DeviceRevoked`](crate::DeviceRevoked)
    /// for each, and says how many there were. Its codes that no device has claimed yet stop
    /// working too, so signing everything out after a code was seen leaves nothing to claim.
    #[doc(alias = "delete")]
    pub fn revoke(&self) -> impl Future<Output = laravel::Result<u64>> + Send + use<> {
        let pairings = Pairing::query().filter(
            Pairing::owner_type.eq(self.owner_type) & Pairing::owner_id.eq(self.owner_id.as_str()),
        );
        let devices = self.query();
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
pub(crate) fn key_of<M: Model>(model: &M) -> String {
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
