# Feature: Tricount connector

> Last updated: 2026-12-15

## Context

A member who pays a shared expense sees the whole amount leave their account. The Tricount connector
reads a shared Tricount, finds the bank transaction behind each entry the member paid, and sets the
part that is really theirs (`transaction.personal_share_percent`), so budgets count only that part.

## How it works

`backend-rs/src/connectors/tricount/`: `client.rs` reads the public registry, `matching.rs` holds
the matching rules (pure functions, no database), `mod.rs` the sync and the routes. Entries live in
`tricount_entry`.

An entry paid by the member (`self_alias`) goes through these passes. A transaction explains at most
one entry, and a share the member typed (`personal_share_manual`) is never overwritten.

| Pass | Finds | Status |
|------|-------|--------|
| 1 | one transaction of the same amount | `MATCHED_EXACT` |
| 2 | one transaction of a close amount, same merchant or kind of shop | `MATCHED_FUZZY` |
| 3 | nothing certain: the member picks among ranked candidates | `NEEDS_REVIEW` |
| 4 | a meal voucher and a bank debit that add up to the entry | `MATCHED_FUZZY` |

### Pass 4: split payments

Meal vouchers are capped at 25 EUR a day, so a larger purchase is often two transactions: 25.00 on
the voucher card and the rest on the bank card. Pass 4 runs after every entry had its chance at a
single transaction, for the entries above 25 EUR that are still unmatched:

- **Voucher leg**: on an account excluded from the net worth (not a Tricount budget account), at
  most 25.05 EUR, within 2 days of the entry.
- **Bank leg**: on a current or credit card account counted in the net worth, within 4 days of the
  entry (the `DDMM` date of a card label counts as its date).
- The two add up to the entry's total within 1.50 EUR.
- At least two of entry, voucher and bank label agree on the merchant or the kind of shop.
  Subscriptions, utilities, rent, taxes, transfers and direct debits are never a leg.
- The best pair must stand out from the next one; otherwise the entry stays in review.

Both transactions get the same share, `(voucher + bank - other share) / (voucher + bank)`.
`matched_transaction_id` is the voucher and `split_transaction_id` the bank debit (migration V176 /
SQLite V22): the next sync needs both to compute the same share again. Unlinking, ignoring or
matching the entry by hand releases both.

## Gotchas / Pitfalls

- If the bank leg is deleted while the voucher stays, the entry keeps the voucher alone and its
  share is computed on that amount. Unlink the entry and sync again.
- Only `tricount_entry` says which transactions are taken. Read it with `linked_transaction_ids`,
  which returns both legs.

## Tests

- `backend-rs/src/connectors/tricount/matching.rs`: the rules, pass by pass.
- `backend-rs/tests/integration/sync/tricount.rs`: the sync through the API, on a synthetic registry.
- `frontend/src/pages/sync/TricountTab.test.tsx`: the tab.
