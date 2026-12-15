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
one entry, and a share or a category the member chose (`personal_share_manual`, `category_manual`) is
never overwritten. An expense only looks at debits; an entry of type `INCOME`, money the group
received, only looks at credits. A keyword of `matching.rs` counts at the start of a word, and as a
whole word up to three letters, so `bar` is not found in `barbier`.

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
`matched_transaction_id` is the voucher and `split_transaction_id` the bank debit (migration V9176 /
SQLite V9022): the next sync needs both to compute the same share again. Unlinking, ignoring or
matching the entry by hand releases both.

### The other entries

- **Paid by someone else**: the member's part goes to a budget account excluded from the net worth,
  as a debit, or as a credit for an `INCOME` entry.
- **Reimbursement**: the bank transfer behind it, received or sent, is neutralised (share 0 and the
  internal transfer category), since each expense already counts at its real cost.

### Entries edited or removed in Tricount

Each sync compares the stored entries with the registry. An entry that is gone, or that changed
role (the payer changed, an expense became a reimbursement), is undone: its transactions get their
full amount back, the one created on the budget account is deleted, and the entry is read again as
a new one. A registry that comes back empty undoes nothing, because it is more likely a failure than
a cleared Tricount.

An amount or a split corrected in Tricount updates the linked entry, and its share is computed
again on the bank transactions, unless the member typed that share (`personal_share_manual`).

### Links made by hand

Only an entry the member paid can be linked, unlinked or ignored. A link is refused with a 400 when
the transaction goes the wrong way or already explains another entry. Choosing the transaction is
not typing a share: it stays computed, and follows later corrections.

### Amount gaps

`GET /api/tricount/connections/{id}/entries?status=GAP` lists the linked entries whose amount is
0.05 EUR or more away from their bank transactions (both legs of a split payment), and every answer
carries the total in `gapSummary`. `balanceImpact` is the gap times the co-payer's part: what it
adds to the couple balance, above zero in the member's favour. It changes sign on an `INCOME`.
A partial receipt on a larger bank debit is a gap too, since nothing tells it from a typing mistake.

## Gotchas / Pitfalls

- The sharing key is part of the registry URL. Log a `reqwest` error with `without_url()` only.
- Links made by hand before mid-December 2026 marked their share as typed, so it does not follow a
  correction. Unlink and link the entry again.
- Deleting the connection keeps the shares already set on the bank transactions.

- If the bank leg is deleted while the voucher stays, the entry keeps the voucher alone and its
  share is computed on that amount. Unlink the entry and sync again.
- Only `tricount_entry` says which transactions are taken. Read it with `linked_transaction_ids`,
  which returns both legs.

## Tests

- `backend-rs/src/connectors/tricount/matching.rs`: the rules, pass by pass.
- `backend-rs/tests/integration/sync/tricount.rs`: the sync through the API, on a synthetic registry.
- `frontend/src/pages/sync/TricountTab.test.tsx`: the tab.
