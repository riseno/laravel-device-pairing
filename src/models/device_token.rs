use laravel::db::Json;
use laravel::model::model;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::owner::parse_key;
use crate::{DevicePairingConfig, DeviceRevoked, HasDevices, events, secrets};

/// A row of `device_tokens`: a paired device and its token, which belongs to a model of any key
/// type by its morph name and its key as text. Only the token's SHA-256 is kept, and it isn't
/// serialized: as JSON it's `id`, `owner_type`, `owner_id`, `name`, `model`, `abilities`,
/// `last_used_at`, `created_at` and `updated_at`.
#[model(table = "device_tokens")]
pub struct DeviceToken {
    pub id: i64,
    /// The morph name of the model the device is paired to, such as `person`.
    pub owner_type: String,
    /// That model's key, as text.
    pub owner_id: String,
    /// The organization it was paired in, `0` outside one or without the `organization` feature.
    /// Not serialized: the device has the organization's slug from the claim.
    #[serde(skip_serializing)]
    pub organization_id: i64,
    /// The device's name, such as `Maya's iPad`.
    pub name: String,
    /// The device's model, such as `iPad13,1`, if it said.
    pub model: Option<String>,
    /// The SHA-256 of the token's secret, in hex.
    #[serde(skip_serializing)]
    pub token: String,
    /// What the token may do, such as `["chores:read"]`; `"*"` is everything.
    pub abilities: Json<Vec<String>>,
    /// When a request last came with the token, written at most once a minute.
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl DeviceToken {
    /// The device token whose plain text is `token`, as `{id}|{secret}`, compared with the stored
    /// hash in constant time; `None` for one that doesn't match. It checks nothing else: the
    /// guard checks the owner, the organization and the idle days.
    ///
    /// # Errors
    ///
    /// Fails when the database query fails.
    pub async fn find_token(token: &str) -> laravel::Result<Option<Self>> {
        let Some((id, secret)) = token.split_once('|') else {
            return Ok(None);
        };
        let Ok(id) = id.parse::<i64>() else {
            return Ok(None);
        };
        let device = Self::query().filter(Self::id.eq(id)).first().await?;
        Ok(device.filter(|device| secrets::same(&device.token, &secrets::token_hash(secret))))
    }

    /// Whether the token has `ability`, or `"*"`.
    ///
    /// ```no_run
    /// # fn example(device: laravel_device_pairing::DeviceToken) {
    /// if device.can("chores:complete") { /* .. */ }
    /// # }
    /// ```
    #[must_use]
    pub fn can(&self, ability: &str) -> bool {
        self.abilities
            .0
            .iter()
            .any(|granted| granted == "*" || granted == ability)
    }

    /// Whether the token lacks `ability`.
    #[must_use]
    pub fn cant(&self, ability: &str) -> bool {
        !self.can(ability)
    }

    /// The model the device is paired to, as `M`: `None` when it's another type, or when the row
    /// is gone. With row-level security on `M`'s table it loads only in the device's organization,
    /// so a [`DevicePaired`](crate::DevicePaired) listener, which runs outside any, loads it inside
    /// `organization.execute(..)`, as the README shows.
    ///
    /// ```no_run
    /// # #[derive(Clone)] struct Person;
    /// # async fn example<Person: laravel_device_pairing::HasDevices>(device: laravel_device_pairing::DeviceToken) -> laravel::Result<()> {
    /// let maya: Option<Person> = device.owner::<Person>().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the database query fails.
    pub async fn owner<M: HasDevices>(&self) -> laravel::Result<Option<M>> {
        if self.owner_type != M::META.morph {
            return Ok(None);
        }
        let Some(key) = parse_key::<M::Key>(&self.owner_id) else {
            return Ok(None);
        };
        let owner = laravel::model::__query::<M>()
            .filter(M::META.key.eq(key))
            .first();
        // By the key alone, which laravel-organization's guard refuses for a scoped model; row-level
        // security still holds it to the current organization...
        #[cfg(feature = "organization")]
        let owner = laravel_organization::without_organization_scope(owner);
        owner.await
    }

    /// Signs the device out: deletes its token and dispatches [`DeviceRevoked`]. `false` when it
    /// was already gone.
    ///
    /// ```no_run
    /// use laravel_device_pairing::CurrentDevice;
    ///
    /// // DELETE /device, behind the device guard
    /// pub async fn sign_out(CurrentDevice(device): CurrentDevice) -> laravel::Result<()> {
    ///     device.revoke().await?;
    ///     Ok(())
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the database query fails.
    pub async fn revoke(&self) -> laravel::Result<bool> {
        let deleted = Self::query().filter(Self::id.eq(self.id)).delete().await?;
        if deleted == 0 {
            return Ok(false);
        }
        events::dispatch(DeviceRevoked {
            device: self.clone(),
        })
        .await;
        Ok(true)
    }

    /// Whether the token went unused for `DEVICE_PAIRING_IDLE_DAYS`.
    pub(crate) fn is_idle(&self, config: &DevicePairingConfig) -> bool {
        config.idle_days > 0
            && self.last_used_at.unwrap_or(self.created_at)
                <= laravel::now().timestamp().minus(config.idle_days.days())
    }

    /// Records that the token was used now, unless it was in the last minute.
    pub(crate) async fn touch(&mut self) -> laravel::Result<()> {
        let now = laravel::now().timestamp();
        if self
            .last_used_at
            .is_some_and(|used| used > now.minus(1.minutes()))
        {
            return Ok(());
        }
        Self::query()
            .filter(Self::id.eq(self.id))
            .update()
            .last_used_at(Some(now))
            .await?;
        self.last_used_at = Some(now);
        Ok(())
    }
}
