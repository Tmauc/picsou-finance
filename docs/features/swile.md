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

Swile answers the first request with a bare `500 server_error` once the e-mail is sent, so that
error counts as a request for a code (`classify_token_response`). Sending the login again without
what the first answer set only triggers another e-mail: the challenge therefore keeps the HTTP
client (cookies, device ID, user agent) and the challenge fields Swile returned.

- The challenge holds the password. It lives in memory only, for ten minutes, one per member, and is
  dropped once the login succeeds. It is never stored or logged.
- A wrong code leaves the challenge open and keeps what the first answer set, so the member can enter
  the latest code received. "Send a new code" repeats step 1 with the credentials still in the form
  and replaces the challenge.
- No answer or log line quotes Swile's own error body, a credential or a balance.
- The stored session includes the refresh token when Swile gives one. A sync that meets a 401
  renews the session once and stores the new pair at once.

### Operations read

The sync follows the pages until Swile returns an empty page or one it already returned. A page with
only card payments or refused operations does not end the history: those lines are left out, but
older vouchers can follow. When a card paid part of a purchase, only the voucher part is kept. An
import skips a line whose date it cannot read.

### Limits

- The name Swile reads the code under is not documented. The code goes out once, under every likely
  name (`otp`, `otp_code`, `code`, and the `X-Swile-OTP` and `X-OTP` headers), because each wrong
  attempt sends another e-mail. The tests run against a mock: if a live login still fails, the log
  line `Swile auth response` gives the status, header names and JSON keys of the answer, with no
  value.
- Passkeys and anti-bot checks are not answered: the member pastes a session token or imports a file.

## Tests

`backend-rs/tests/integration/sync/swile.rs` (both steps, expiry, another member, renewal),
`frontend/src/pages/sync/SwileTab.test.tsx`.
