# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the version
[Semantic Versioning](https://semver.org/).

## Unreleased

For Laravel Rust 0.4 (`laravel-rust =0.4.0`). Not yet published.

### Added

- `HasDevices` for any model, whatever its key: `pair_device()` (`.abilities(..)`, `.expires_in(..)` from 1 to 1440 minutes), giving `NewPairing` with an eight-character single-use code and the URL for a QR code; `devices()` and `revoke_devices()`, which cancels the model's unclaimed codes too.
- `Pairing::claim(code, device_name)` (`.model(..)`, `.ip(..)`) and the `claim` handler: a device token for the new device, `{id}|{secret}`, kept as its SHA-256, the secret starting with `DEVICE_PAIRING_TOKEN_PREFIX` when it's set. One device a code across servers, ten minutes by default, and `DEVICE_PAIRING_CLAIMS_PER_MINUTE` claims from one IP address (an IPv6 /64), ten times that from an IPv6 /48.
- `authenticate::<M>()` and `DeviceGuard<M>`, registered with `DevicePairingServiceProvider::guard::<M>()`; `CurrentDevice`, `CheckAbilities` and `CheckForAnyAbility`; `last_used_at` written at most once a minute, and `DEVICE_PAIRING_IDLE_DAYS`.
- `DeviceToken::revoke()`, `can()`, `owner::<M>()` and `find_token()`; the `DevicePaired` and `DeviceRevoked` events; `device-pairing:prune`, hourly.
- The `organization` feature: pairings and tokens keep the current laravel-organization 0.4 organization, which each needs (`Error::NoOrganization`), a token works only in it (`Error::OtherOrganization`), the claim answers with its slug, and its purge deletes them.
- The `qr` feature: `NewPairing::qr_svg()`.

### Security

From the review before the first release:

- With the `organization` feature, `pair_device()` outside an organization fails with `Error::NoOrganization`, and the guard refuses a device paired outside one: behind a guard that ran before `IdentifyOrganization::guests()`, it worked in whichever organization the request named.
- `revoke_devices()` cancels the model's unclaimed codes, so signing everything out after a code was seen leaves none to claim.
- `.expires_in(..)` takes 1 to 1440 minutes, as `DEVICE_PAIRING_MINUTES`; a code that lived longer could be guessed for longer.
- An IPv6 /48 gets ten times `DEVICE_PAIRING_CLAIMS_PER_MINUTE`, besides each /64's own limit: a tunnel broker's free /48 was 65,536 separate limits.
- `DEVICE_PAIRING_TOKEN_PREFIX`, for secret scanners.
- Booting fails for two guards whose models have the same morph name, as a device of one signed in as the other.
- An organization's purge deletes its pairings before its tokens, so a claim at the same moment can't leave a token behind; the claim looks up the organization's slug before it spends the code.
