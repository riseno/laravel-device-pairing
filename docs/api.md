# API reference

Every public item of `laravel-device-pairing`, its settings, refusals, events, tables and command.
The [README](../README.md) shows each task; this is the reference.

- [Setup](#setup)
- [Settings](#settings)
- [Pairing](#pairing)
- [Claiming](#claiming)
- [Device tokens](#device-tokens)
- [The guard and middleware](#the-guard-and-middleware)
- [Errors](#errors)
- [Events](#events)
- [Database and commands](#database-and-commands)
- [Features](#features)

## Setup

| Item | What it does |
| --- | --- |
| `DevicePairingServiceProvider::new()` | Registers the migration, `device-pairing:prune` (hourly), the boot check of the settings, and with `organization` the purge listener |
| `.guard::<M>()` | Registers the `DeviceGuard<M>` that `authenticate_device::<M>()` runs; once for each model devices sign in as. `M: HasDevices + Authenticatable`. Boot fails for two models with the same morph name |
| `impl HasDevices for M {}` | Marks a model devices pair to, whatever its key (`i64`, `u64`, `Uuid`, `Ulid`, `String`) |
| `prelude` | `use laravel_device_pairing::prelude::*;`: `HasDevices`, `Pairing`, `DeviceToken`, `CurrentDevice`, `CheckDeviceAbilities`, `CheckForAnyDeviceAbility`, `DevicePairingServiceProvider` |

## Settings

`DevicePairingConfig`, read from the environment at start, or set with
`config.section_mut::<DevicePairingConfig>()`. Boot fails, naming the setting, when one is out of
its range.

| Variable | Field | Default | Range | What it sets |
| --- | --- | --- | --- | --- |
| `DEVICE_PAIRING_MINUTES` | `minutes` | `10` | 1 to 1440 | How long a pairing code works, unless `.expires_in(..)` says |
| `DEVICE_PAIRING_IDLE_DAYS` | `idle_days` | `0` | 0 to 36500 | Days a device token works unused; `0` is for ever |
| `DEVICE_PAIRING_CLAIMS_PER_MINUTE` | `claims_per_minute` | `10` | 1 to 10000 | Claims a minute from one IP address (an IPv6 /64), right or wrong; ten times that from an IPv6 /48 |
| `DEVICE_PAIRING_URL` | `url` | `APP_URL` with `/pair` | A URL with its scheme | The page or app link a QR code opens, such as `https://example.com/pair` or `myapp://pair`; `?code=` (or `&code=`) is added |
| `DEVICE_PAIRING_TOKEN_PREFIX` | `token_prefix` | empty | Letters, digits, `_`, `-` | What new tokens' secrets start with, such as `hbd_`, for secret scanners; tokens made before keep working |

## Pairing

| Item | What it does |
| --- | --- |
| `model.pair_device()` | A `PendingPairing` for `model`, in the current organization with `organization` (outside any, awaiting it fails with `Error::NoOrganization`) |
| `.abilities(["chores:read"])` | The token's abilities; default `["*"]` |
| `.expires_in(5.minutes())` | How long the code works (`Span`), 1 to 1440 minutes, else awaiting it fails with a `500`; default `DEVICE_PAIRING_MINUTES` |
| `.await` | `laravel::Result<NewPairing>` |
| `NewPairing { code, url, expires_at, pairing }` | `code` is `K7QF-M2XD`, `url` the QR code's text, `pairing` the stored row. Serializes as `{code, url, expires_at}`. No `Debug` |
| `new_pairing.qr_svg()` | With `qr`: `laravel::Result<laravel::view::Html>`, the URL as an SVG QR code, at least 200 px square, for a view's `with_html`; `.into_string()` is the markup |
| `Pairing` | The `device_pairings` model: `id`, `owner_type`, `owner_id`, `organization_id`, `code_hash` (not serialized), `abilities`, `expires_at`, `created_at`, `updated_at` |

Codes are eight characters of Crockford's base 32 (`0-9`, `A-Z` without I, L, O and U), 40 bits.
A typed code may be in any case, with spaces and dashes; O reads as 0, I and L as 1.

## Claiming

| Item | What it does |
| --- | --- |
| `Pairing::claim(&request, code, device_name)` | A `PendingClaim` for the code a device sent in `request`, naming the device; its claims a minute count against `request.ip()` |
| `.model("iPad13,1")` | The device's model |
| `.await` | `laravel::Result<PairedDevice>`: spends the pairing and stores the token, then dispatches `DevicePaired` |
| `PairedDevice { token, device, organization }` | `token` is `{id}\|{secret}` for `Authorization: Bearer`, the secret starting with `DEVICE_PAIRING_TOKEN_PREFIX`, `device` the stored `DeviceToken`, and with `organization` the organization's slug (`None` outside one). Serializes as `{token, device, organization}`. No `Debug` |
| `claim` | The handler: takes `ClaimDevice` JSON, answers `201` with `PairedDevice` |
| `ClaimDevice { code, name, model }` | Its input: `code` required, at most 32 characters; `name` required, at most 255; `model` optional, at most 255 |

| Refusal | Status | When |
| --- | --- | --- |
| `Error::InvalidCode` | 422 | Wrong, expired, used, or lost a race to another device |
| `laravel::rate_limit::TooManyAttempts` | 429, with `Retry-After` | Past `DEVICE_PAIRING_CLAIMS_PER_MINUTE` for the address, or ten times that for its IPv6 /48 |
| `Error::InTransaction` | 500 | Inside a database transaction |

## Device tokens

| Item | What it does |
| --- | --- |
| `DeviceToken` | The `device_tokens` model: `id`, `owner_type`, `owner_id`, `organization_id` (not serialized), `name`, `model`, `token` (SHA-256, not serialized), `abilities`, `last_used_at`, `created_at`, `updated_at` |
| `model.devices()` | Its devices, `Devices` |
| `.get()` | `laravel::Result<Vec<DeviceToken>>`, every one |
| `.find_or_fail(id)` | `laravel::Result<DeviceToken>`, the model's device with that id; a `404` for another's |
| `.revoke()` | Revokes each, dispatching `DeviceRevoked`, and cancels the model's unclaimed codes; `laravel::Result<u64>`, how many devices. There's no `delete` |
| `.query()` | `Builder<DeviceToken>`, the model's tokens, to count, order or page; its `delete` skips `DeviceRevoked` and the codes |
| `device.revoke()` | Deletes it and dispatches `DeviceRevoked`; `laravel::Result<bool>`, `false` when it was gone |
| `device.can(ability)`, `device.cant(ability)` | Whether it has the ability, or `*` |
| `device.owner::<M>()` | `laravel::Result<Option<M>>`: the owner, `None` for another type or a deleted row |
| `DeviceToken::find_token(token)` | The token whose `{id}\|{secret}` this is, compared in constant time; checks nothing else |

## The guard and middleware

| Item | What it does |
| --- | --- |
| `authenticate_device::<M>()` | `Authenticate::via::<DeviceGuard<M>>()`: lets through requests whose bearer token belongs to an `M`, as Sanctum's `authenticate::<User>()`. `.optional()` and the framework's other chains work on it |
| `DeviceGuard<M>` | The `RequestGuard`: finds the token, refuses another type's or an idle one (`None`, a `401`), with `organization` fails with no current organization (`500`) and refuses another organization's or one paired outside any (`403`), loads the owner, writes `last_used_at` at most once a minute, and puts the `DeviceToken` on the request |
| `CurrentDevice(device)` | Extractor: the request's `DeviceToken`; `Error::Unauthenticated`, a `401`, without one |
| `Authenticated<M>` | The framework's extractor: the owner |
| `CheckDeviceAbilities::new([..])` | Sanctum's `CheckAbilities` for device tokens: lets through a token with every one of the abilities; else `Error::MissingAbility`, a `403` |
| `CheckForAnyDeviceAbility::new([..])` | Sanctum's `CheckForAnyAbility` for device tokens: lets through a token with at least one; else `Error::MissingAbility` naming them all |

## Errors

`Error`, `#[non_exhaustive]`, carried by a `laravel::Error`; `Error::from_laravel(&error)` gets it
back. The refusals' `Display` is the message for the person at the device, which a JSON client
gets as `message`.

| Variant | Status | Message |
| --- | --- | --- |
| `InvalidCode` | 422 | That pairing code isn't right, or it has expired or been used. Ask for a new one. |
| `Unauthenticated` | 401 | Unauthenticated. |
| `MissingAbility { abilities }` | 403 | This device isn't allowed to do that: it needs chores:read. |
| `OtherOrganization` | 403 | This device isn't paired with this organization. |
| `OrganizationNotIdentified` | 500 | Names the fix: put `IdentifyOrganization::guests()` before `authenticate_device` |
| `NoOrganization` | 500 | Names the fix: make the pairing behind `IdentifyOrganization`, or inside `organization.execute(..)` |
| `InTransaction` | 500 | Names the fix: call `Pairing::claim` outside `db::transaction` |

## Events

Dispatched once the change is made; a listener's error is reported, not returned.

| Event | Fields | When |
| --- | --- | --- |
| `DevicePaired` | `device: DeviceToken` | A device claimed a code |
| `DeviceRevoked` | `device: DeviceToken` | `device.revoke()` or `devices().revoke()` deleted a token |

## Database and commands

Migration `0001_01_21_000001_create_device_pairing_tables`:

| Table | Columns |
| --- | --- |
| `device_pairings` | `id`, `owner_type`, `owner_id` (text), `organization_id` (default 0), `code_hash` (64, unique), `abilities` (JSON), `expires_at` (indexed), timestamps; index on `owner_type, owner_id` |
| `device_tokens` | `id`, `owner_type`, `owner_id` (text), `organization_id` (default 0, indexed), `name`, `model` (nullable), `token` (64), `abilities` (JSON), `last_used_at` (nullable), timestamps; index on `owner_type, owner_id` |

The owner is kept by its morph name (`M::META.morph`: the struct's name in snake case, or
`#[model(morph = "..")]`) and its key as text.

| Command | Schedule | What it does |
| --- | --- | --- |
| `device-pairing:prune` | hourly | Deletes expired pairings, and with `DEVICE_PAIRING_IDLE_DAYS` the tokens unused that long |

## Features

| Feature | Adds |
| --- | --- |
| `organization` | laravel-organization 0.4: the current organization on each pairing and token, which every one needs (`Error::NoOrganization` outside one), the guard's `OtherOrganization` refusal and its `OrganizationNotIdentified` before `IdentifyOrganization::guests()`, the slug in `PairedDevice`, and an organization's purge deleting its rows. Owners are loaded inside `without_organization_scope`, so a scoped owner works; row-level security still holds it to the current organization |
| `qr` | `NewPairing::qr_svg()`, through the `qrcode` crate (MIT or Apache-2.0) |
