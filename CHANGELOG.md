# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the version
[Semantic Versioning](https://semver.org/).

## Unreleased

For Laravel Rust 0.4 (`laravel-rust =0.4.0`). Not yet published.

### Added

- `HasDevices` for any model, whatever its key: `pair_device()` (`.abilities(..)`, `.expires_in(..)`), giving `NewPairing` with an eight-character single-use code and the URL for a QR code; `devices()` and `revoke_devices()`.
- `Pairing::claim(code, device_name)` (`.model(..)`, `.ip(..)`) and the `claim` handler: a device token for the new device, `{id}|{secret}`, kept as its SHA-256. One device a code across servers, ten minutes by default, and `DEVICE_PAIRING_CLAIMS_PER_MINUTE` claims from one IP address.
- `authenticate::<M>()` and `DeviceGuard<M>`, registered with `DevicePairingServiceProvider::guard::<M>()`; `CurrentDevice`, `CheckAbilities` and `CheckForAnyAbility`; `last_used_at` written at most once a minute, and `DEVICE_PAIRING_IDLE_DAYS`.
- `DeviceToken::revoke()`, `can()`, `owner::<M>()` and `find_token()`; the `DevicePaired` and `DeviceRevoked` events; `device-pairing:prune`, hourly.
- The `organization` feature: pairings and tokens keep the current laravel-organization 0.4 organization, a token works only in it (`Error::OtherOrganization`), the claim answers with its slug, and its purge deletes them.
- The `qr` feature: `NewPairing::qr_svg()`.
