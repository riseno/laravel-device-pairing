use laravel::errors::Status;

/// Why a claim or a device's request was refused. The refusals' messages are for the person at the
/// device, and are what a JSON client gets as `message`; the `500` says what to fix in code.
///
/// The calls return a `laravel::Error` that carries it, so `?` in a handler answers with its
/// status. [`Error::from_laravel`] gets it back to match on:
///
/// ```no_run
/// use laravel_device_pairing::{Error, Pairing};
///
/// # async fn example(code: &str) -> laravel::Result<()> {
/// match Pairing::claim(code, "Maya's iPad").await {
///     Ok(paired) => { /* give paired.token to the device */ }
///     Err(error) if Error::from_laravel(&error) == Some(&Error::InvalidCode) => { /* ask again */ }
///     Err(error) => return Err(error),
/// }
/// # Ok(()) }
/// ```
///
/// A claim over `DEVICE_PAIRING_CLAIMS_PER_MINUTE` is the framework's
/// `laravel::rate_limit::TooManyAttempts`, a `429` with `Retry-After`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// No pairing waits for this code: it's wrong, it expired, or a device used it (another at
    /// the same moment too).
    #[error("That pairing code isn't right, or it has expired or been used. Ask for a new one.")]
    #[status(422)]
    InvalidCode,

    /// The device's token lacks the ability a route needs, or, for
    /// [`CheckForAnyAbility`](crate::CheckForAnyAbility), every one of them.
    #[error("This device isn't allowed to do that: it needs {}.", .abilities.join(" or "))]
    #[status(403)]
    MissingAbility {
        /// The abilities the route asked for that the token lacks.
        abilities: Vec<String>,
    },

    /// With the `organization` feature: the device was paired in another organization than the
    /// request is for, the request is for none, or the device was paired outside any.
    #[error("This device isn't paired with this organization.")]
    #[status(403)]
    OtherOrganization,

    /// With the `organization` feature: [`pair_device`](crate::HasDevices::pair_device) ran
    /// outside any organization, so its device couldn't be held to one.
    #[error(
        "pair_device needs the current organization with the organization feature: make the pairing on a route behind IdentifyOrganization, or inside organization.execute(..)"
    )]
    #[status(500)]
    NoOrganization,

    /// [`Pairing::claim`](crate::Pairing::claim) ran inside a database transaction, whose rollback
    /// would undo the claim's count with a `database` cache store, and with it the limit on
    /// guessing codes.
    #[error(
        "Pairing::claim counts each claim against DEVICE_PAIRING_CLAIMS_PER_MINUTE, which a rollback could undo: call it outside db::transaction, and keep its route out of IdentifyOrganization"
    )]
    #[status(500)]
    InTransaction,
}

impl Error {
    /// The package's error inside a `laravel::Error`, as the async calls return it.
    ///
    /// ```
    /// use laravel_device_pairing::Error;
    ///
    /// let error: laravel::Error = Error::InvalidCode.into();
    ///
    /// assert_eq!(Error::from_laravel(&error), Some(&Error::InvalidCode));
    /// ```
    #[must_use]
    pub fn from_laravel(error: &laravel::Error) -> Option<&Self> {
        error.downcast_ref::<Self>()
    }
}
