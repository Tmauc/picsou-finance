# Feature: Swile connector

> Last updated: 2026-12-15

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

### Limits

- The tests run against a mock. If a live login fails, the log line `Swile auth response` gives the
  status, header names and JSON keys of the answer, with `error` and `channel` when they are plain
  lower-case codes. It never holds another value.
- The form speaks of an e-mail even if Swile reports another channel, such as an SMS.
- Passkeys and anti-bot checks are not answered: the member pastes a session token or imports a file.

## Tests

`backend-rs/tests/integration/sync/swile.rs` (both steps, expiry, another member, renewal),
`frontend/src/pages/sync/SwileTab.test.tsx`.
