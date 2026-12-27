# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the version
[Semantic Versioning](https://semver.org/).

## 0.3.0

Released on 2026-12-27, for Laravel Rust 0.7 (`laravel-rust =0.7.0`) and, with the `organization` feature, laravel-organization 0.6. 0.2 is for Laravel Rust 0.5.

- Builds on `laravel-rust =0.7.0`. Forced changes: none. No code changed and the public API and tables are the same as 0.2.0.

Upgrading: move your app to Laravel Rust 0.7, following its [upgrade guide](https://github.com/laravel/rust/blob/v0.7.0/docs/upgrade.md) for 0.6 and 0.7, and to laravel-organization 0.6 if you use it.

## 0.2.0

Released on 2026-12-23, for Laravel Rust 0.5 (`laravel-rust =0.5.0`) and, with the `organization` feature, laravel-organization 0.5. 0.1 is for Laravel Rust 0.4.

- Builds on `laravel-rust =0.5.0`. Forced changes: none. No code changed and the public API is the same as 0.1.0.
- Laravel Rust 0.5 runs a write outside a transaction again if the connection drops. The writes here outside one: `Pairing::create` (the `code_hash` is unique, so a repeat after a commit fails and leaves the first pairing, whose code was never shown, to expire), `DeviceToken::revoke` (a repeat finds the row gone and returns `false`, so `DeviceRevoked` isn't dispatched, though the token is revoked), the `last_used_at` update, and the prune deletes (the same row again). Claiming runs the delete that spends the code and the token's insert in one transaction.
- `Pairing::claim` already counts claims per IPv6 `/64` (and `/48`) itself, so Laravel Rust 0.5's `request.ip_network()` changes nothing here.

## 0.1.0

Released on 2026-12-22.

Pair a device to an account in Laravel Rust 0.4 (`laravel-rust =0.4.0`): a signed-in phone shows a short single-use code or a QR code, and the new device gets a token of its own, for any model whatever its key. It comes with a guard, abilities, an organization check for laravel-organization 0.4, and a pruning command.

### Added

- `HasDevices` for any model, whatever its key: `pair_device()` (`.abilities(..)`, `.expires_in(..)` from 1 to 1440 minutes), giving `NewPairing` with an eight-character single-use code and the URL for a QR code; `devices()`, giving `Devices` with `get()`, `find_or_fail(id)`, `query()` and `revoke()`, which cancels the model's unclaimed codes too. `Devices` has no `delete`, which would skip both.
- `Pairing::claim(&request, code, device_name)` (`.model(..)`) and the `claim` handler: a device token for the new device, `{id}|{secret}`, kept as its SHA-256, the secret starting with `DEVICE_PAIRING_TOKEN_PREFIX` when it's set. One device a code across servers, ten minutes by default, and `DEVICE_PAIRING_CLAIMS_PER_MINUTE` claims from the request's IP address (an IPv6 /64), ten times that from an IPv6 /48.
- `authenticate_device::<M>()` and `DeviceGuard<M>`, registered with `DevicePairingServiceProvider::guard::<M>()`; `CurrentDevice`, `CheckDeviceAbilities` and `CheckForAnyDeviceAbility`, named apart from Sanctum's; `last_used_at` written at most once a minute, and `DEVICE_PAIRING_IDLE_DAYS`. One `401` body, `Unauthenticated.`, from the guard and from `CurrentDevice` and the abilities middleware (`Error::Unauthenticated`).
- `DeviceToken::revoke()`, `can()`, `owner::<M>()` and `find_token()`; the `DevicePaired` and `DeviceRevoked` events; `device-pairing:prune`, hourly.
- The `organization` feature: pairings and tokens keep the current laravel-organization 0.4 organization, which each needs (`Error::NoOrganization`), a token works only in it (`Error::OtherOrganization`), the guard before `IdentifyOrganization::guests()` fails naming the fix (`Error::OrganizationNotIdentified`), the claim answers with its slug, and its purge deletes them.
- The `qr` feature: `NewPairing::qr_svg()`, as `Html` for a view.
- Booting fails for a `DEVICE_PAIRING_URL` without its scheme.

### Security

From the security review and the dogfood test before the first release:

- With the `organization` feature, `pair_device()` outside an organization fails with `Error::NoOrganization`, and the guard refuses a device paired outside one: behind a guard that ran before `IdentifyOrganization::guests()`, it worked in whichever organization the request named.
- `devices().revoke()` cancels the model's unclaimed codes, so signing everything out after a code was seen leaves none to claim.
- `.expires_in(..)` takes 1 to 1440 minutes, as `DEVICE_PAIRING_MINUTES`; a code that lived longer could be guessed for longer.
- An IPv6 /48 gets ten times `DEVICE_PAIRING_CLAIMS_PER_MINUTE`, besides each /64's own limit: a tunnel broker's free /48 was 65,536 separate limits.
- `DEVICE_PAIRING_TOKEN_PREFIX`, for secret scanners.
- `Pairing::claim` takes the request, so a claim counts against its own address: a hand-written handler that left out the address shared one limit with every other, which ten wrong codes from anyone filled for a minute.
- Booting fails for two guards whose models have the same morph name, as a device of one signed in as the other.
- An organization's purge deletes its pairings before its tokens, so a claim at the same moment can't leave a token behind; the claim looks up the organization's slug before it spends the code.
