use laravel::config::Section;

/// The package's settings, read from the environment when the application starts:
///
/// | Variable | Default | What it sets |
/// | --- | --- | --- |
/// | `DEVICE_PAIRING_MINUTES` | `10` | How long a pairing code works, 1 to 1440 minutes |
/// | `DEVICE_PAIRING_IDLE_DAYS` | `0` | Days a device token works unused; `0` is for ever |
/// | `DEVICE_PAIRING_CLAIMS_PER_MINUTE` | `10` | Claims a minute from one IP address; an IPv6 /64 counts as one, and its /48 gets ten times as many |
/// | `DEVICE_PAIRING_URL` | `APP_URL` with `/pair` | The page or app link a QR code opens, with its scheme, which gets `?code=` |
/// | `DEVICE_PAIRING_TOKEN_PREFIX` | empty | What new tokens' secrets start with, such as `hbd_`, for secret scanners |
///
/// Or set them in code:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_device_pairing::DevicePairingConfig;
///
/// let app = Application::configure().with_config(|config, _| {
///     let pairing = config.section_mut::<DevicePairingConfig>();
///     pairing.idle_days = 180;
///     pairing.url = Some("housebell://pair".to_owned());
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Debug, Section)]
#[non_exhaustive]
pub struct DevicePairingConfig {
    /// How many minutes a pairing code works, unless `.expires_in(..)` says otherwise.
    #[env("DEVICE_PAIRING_MINUTES", default = 10)]
    pub minutes: i64,
    /// How many days a device token keeps working without being used; `0` keeps it for ever.
    #[env("DEVICE_PAIRING_IDLE_DAYS", default = 0)]
    pub idle_days: i64,
    /// How many claims one IP address may make a minute, right or wrong.
    #[env("DEVICE_PAIRING_CLAIMS_PER_MINUTE", default = 10)]
    pub claims_per_minute: i64,
    /// The page or app link that a pairing's QR code opens, such as `https://example.com/pair` or
    /// `myapp://pair`; `?code=` is added to it. `None` is `APP_URL` with `/pair`.
    #[env("DEVICE_PAIRING_URL")]
    pub url: Option<String>,
    /// What each new token's secret starts with, such as `hbd_`, so secret scanners such as
    /// GitHub's know the tokens: letters, digits, `_` and `-`. Tokens made before it changed keep
    /// working.
    #[env("DEVICE_PAIRING_TOKEN_PREFIX", default = "")]
    pub token_prefix: String,
}

impl DevicePairingConfig {
    pub(crate) fn current() -> Self {
        laravel::config().section::<Self>().clone()
    }

    /// The message that names the setting that's out of range, if any.
    pub(crate) fn check(&self) -> Result<(), String> {
        for (setting, value, least, most) in [
            ("DEVICE_PAIRING_MINUTES", self.minutes, 1, 1_440),
            ("DEVICE_PAIRING_IDLE_DAYS", self.idle_days, 0, 36_500),
            (
                "DEVICE_PAIRING_CLAIMS_PER_MINUTE",
                self.claims_per_minute,
                1,
                10_000,
            ),
        ] {
            if !(least..=most).contains(&value) {
                return Err(format!("{setting} is {value}: give {least} to {most}"));
            }
        }
        // It goes in an `Authorization` header...
        if !self
            .token_prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return Err(format!(
                "DEVICE_PAIRING_TOKEN_PREFIX is {:?}: give letters, digits, _ and -",
                self.token_prefix
            ));
        }
        // A QR code of `not a url?code=..` opens nothing...
        if let Some(url) = &self.url
            && !url
                .parse::<laravel::axum::http::Uri>()
                .is_ok_and(|uri| uri.scheme().is_some())
        {
            return Err(format!(
                "DEVICE_PAIRING_URL is {url:?}: give a URL with its scheme, such as https://example.com/pair or myapp://pair"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_needs_a_scheme() {
        let config = |url: &str| DevicePairingConfig {
            minutes: 10,
            idle_days: 0,
            claims_per_minute: 10,
            url: Some(url.to_owned()),
            token_prefix: String::new(),
        };
        for url in ["https://example.com/pair", "housebell://pair?from=parent"] {
            assert_eq!(config(url).check(), Ok(()), "{url}");
        }
        for url in ["not a url", "/pair", "example.com/pair", ""] {
            let refused = config(url).check().expect_err(url);
            assert!(refused.starts_with("DEVICE_PAIRING_URL is"), "{refused}");
        }
    }
}
