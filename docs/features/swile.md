# Feature: Swile connector

> Last updated: 2026-12-23

## Context

Swile cards hold meal vouchers. The connector keeps them on a current account excluded from the net
worth, so they count in the budget without counting as wealth.

## How it works

`backend-rs/src/connectors/swile/`: `client.rs` talks to Swile and parses its operations, `mod.rs`
holds the routes and the sync. Three ways in: a pasted session token, the e-mail login, or a
JSON/CSV import.

### E-mail login

Swile e-mails a code when it does not know the device, so the login has two steps:

1. `POST /api/swile/connect/start` `{ email, password, accountName? }` answers
   `{ status: "connected", sync }`, or `{ status: "otp_required", challengeId, message }`.
2. `POST /api/swile/connect/verify` `{ challengeId, otpCode }` connects and syncs.

Both steps are the same request, read in the public JavaScript of `directory.swile.co/signin`:
`POST /oauth/token` in JSON with `client_id` (a public identifier), `grant_type: "password"`,
`username` and `password`, plus the header `X-Swile-Platform: web`. The second adds the code as
`authentication_code`.

Swile asks for the code with `400 missing_authentication_code`, `channel`, `recipient` and
`channels`. It has also answered a bare `500 server_error` once the e-mail was sent, so both count
as a request for a code (`classify_token_response`). A wrong code is an `invalid_grant`. The
challenge keeps the HTTP client, and so its cookies. The first answer also carries a
`verified-credentials` header: the web login does not send it back with the code, nor does Picsou.

- The challenge holds the password. It lives in memory only, for ten minutes, one per member, and is
  dropped once the login succeeds. It is never stored or logged.
- A wrong code leaves the challenge open, so the member can enter the latest code received. "Send a
  new code" repeats step 1 with the credentials still in the form and replaces the challenge.
- No answer or log line quotes Swile's own error body, a credential or a balance.
- The stored session includes the refresh token when Swile gives one. A sync that meets a 401
  renews the session once and stores the new pair at once.

### Operations read

The sync follows the pages until Swile returns an empty page or one it already returned. A page with
only card payments or refused operations does not end the history: those lines are left out, but
older vouchers can follow. When a card paid part of a purchase, only the voucher part is kept. An
import skips a line whose date it cannot read.

### Balance

The balance is the sum of the meal voucher and gift wallets (the Christmas allowance is one), in euros and
still open. It comes from the request the web app makes, read in the public JavaScript of `team.swile.co`:
`GET https://employee-bff-api.swile.co/api/wallets/get-wallets` with the session's bearer token and
`X-API-Version: 0`. It answers `{ "wallets": [{ type, balance: { value, currency: { iso3 } }, archivedAt,
expiredAt }] }`.

- `balance.value` is in euros, whole numbers included, while the amounts of an operation are in cents.
- The personal (`currency`), mobility and CESU wallets are left out, since the account holds vouchers.
- A sync writes the balance on the account and in the snapshot of the day.
- When the wallets cannot be read, the operations are kept and the balance stays as it was. The log line
  `Swile wallets response` gives the status, the number and kinds of wallets and the JSON keys, never an
  amount.

### Wallets

The same answer feeds `swile_connection.wallets_json` (`V9179`, SQLite `V9025`), which
`GET /api/swile/status` returns as `wallets`: `{ id, label, kind, giftType, balanceEur, currency,
dailyAvailableEur, expireOn }`. The stored amounts are decimal strings, and nothing about the
holder is kept.

- Only the wallets of the balance are listed, so the tiles add up to it: the meal voucher wallet even
  when empty, and each gift wallet that still holds something.
- `dailyAvailableEur` is Swile's `dailyAvailableBalance`, `expireOn` the day part of its date.
- An answer that cannot be read, or an import, keeps the wallets of before. They are empty until the
  first sync after the update.
- `SwileWallets.tsx` shows them in the Swile tab and on the account's page. A wallet that expires in
  less than 60 days has a red badge: the design guard refuses amber.

### Limits

- The tests run against a mock. If a live login fails, the log line `Swile auth response` gives the
  status, header names and JSON keys of the answer, with `error` and `channel` when they are plain
  lower-case codes. It never holds another value.
- The form speaks of an e-mail even if Swile reports another channel, such as an SMS.
- Passkeys and anti-bot checks are not answered: the member pastes a session token or imports a file.

### The complement taken from a bank card

The charge and its cancellation on the bank account are not Swile operations: the Tricount connector
pairs them, see [tricount.md](tricount.md#the-swile-complement).

## Tests

`backend-rs/tests/integration/sync/swile.rs` (both steps, expiry, another member, renewal),
`frontend/src/pages/sync/SwileTab.test.tsx`.
