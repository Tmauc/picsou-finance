# Feature: Tricount connector

> Last updated: 2026-12-23

## Context

A member who pays a shared expense sees the whole amount leave their account. The Tricount connector
reads a shared Tricount, finds the bank transaction behind each entry the member paid, and sets the
part that is really theirs (`transaction.personal_share_percent`), so budgets count only that part.

An expense paid in cash goes through the [cash wallet](./cash-wallet.md), which owns the row it links.

## How it works

`backend-rs/src/connectors/tricount/`: `client.rs` reads the public registry and
corrects amounts in it, `matching.rs` holds
the matching rules (pure functions, no database), `mod.rs` the sync and the routes. Entries live in
`tricount_entry`, the transactions behind each one in `tricount_entry_transaction` (V9178 / SQLite
V9024, unique per pair only since V9183 / V9029), and the pairs the member refused in `tricount_entry_rejection`.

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
| 4 | two transactions that add up to the entry | `MATCHED_FUZZY` |

To an expense, the sync only links a purchase (`is_purchase`): no transaction of a transfer category, nor
a label with `VIR`, `VIREMENT`, `PRLV`, `PRELEVEMENT`, `RETRAIT` or `DAB`. A shared bill paid by direct
debit therefore waits in review, with the debit among its candidates. An income is not concerned.

A label that carries a purchase date (`PAIEMENT CB 0910`, `CARTE 0910`, `0910 CAFE`, `DU 091026`) is
dated by it alone; the posted date only counts without one. In pass 2, a transaction more than 10 EUR
away from the entry must name the same merchant, except for groceries, where a basket is often mixed.

### What is never linked without asking

A transaction that contradicts the entry stays a suggestion, in every pass (the complement pass
included):

- the entry names a shop (`BRANDS`: Amazon, Deliveroo, Uber, Auchan, IKEA, etc.) and the transaction
  carries another or none. The voucher part of a Deliveroo order is the exception: it names the
  restaurant, so the card part has to say Deliveroo;
- both have a kind of shop and they do not mix (groceries and a sport club, streaming or florist; a
  taxi and a restaurant). Food shops mix with restaurants, home and health.

Subscriptions, utilities, rent and taxes are never linked either.

Without a contradiction but with nothing in common (no shop, word or kind of shop: `Chat` and a pet
food seller), pass 1 wants the amount to the cent, within 4 days, and a single such transaction.
With something in common, it keeps its tolerances.

Links already made are kept by later syncs, and the manual suggestions are ranked as before.

### Pass 4: split payments

Meal vouchers are capped at 25 EUR a day, so a larger purchase is often two transactions: 25.00 on
the voucher card and the rest on the bank card. Pass 4 runs after every entry had its chance at a
single transaction, for the entries still unmatched. A voucher pair needs an entry above 25 EUR:

- **Voucher leg**: on an account excluded from the net worth (not a Tricount budget account), at
  most 25.05 EUR, within 2 days of the entry.
- **Bank leg**: on a current or credit card account counted in the net worth, within 4 days of the
  entry (the `DDMM` date of a card label counts as its date).
- The two add up to the entry's total within 1.50 EUR.
- At least two of entry, voucher and bank label agree on the merchant or the kind of shop.
  Subscriptions, utilities, rent, taxes, transfers and direct debits are never a leg.
- The entry itself agrees with one leg by the merchant, or with both by the kind of shop. More than
  0.05 EUR apart, only the merchant will do.

A purchase a merchant debits twice is found too: two bank debits within 4 days of the entry that add up
to it within 0.05 EUR, both naming the merchant of the entry.

The best pair must stand out from the next one; otherwise the entry stays in review.

### The Swile complement

When the voucher card cannot pay a whole purchase, Swile takes 50.00 from the linked bank card and
cancels what it did not need a few days later: `Transaction carte : Swile`, then `Annulation de la
transaction carte du DD/MM/YYYY : Swile`. The date in that label is **the day of the cancellation**,
not of the charge; the cancellation is booked that day or the next one.

`tricount/swile.rs` pairs them when they are read. Cancellations are taken in the order of the day they
name, then of their booking, and each gets the latest free charge of the same account, at least as
large, booked from 5 days before the named day to 1 day after it, and not after the cancellation. The
latest one, so that a charge never cancelled does not shift the pairs that follow. Free charges of one
day with different amounts stay unpaired. Two rows linked to one entry and fitting each other stay a
pair whatever is booked later; the others are paired over the whole account. They are not stored, and the date, amount and label of the
bank rows never change.

- **Dialog and suggestions**: the pair is one candidate, under the charge's id, at its net, with both
  amounts below it. A pair at zero is not offered and cannot be linked.
- **Links**: linking or removing either row does the same to the other. Totals, the amount left, gaps,
  shares and shared expenses use the net.
- **Sync**: in pass 4, a voucher line and a complement that add up to the entry to the cent are linked
  (`MATCHED_FUZZY`), unless an exact single transaction exists or several pairs fit.
- **Budget**: a linked pair counts once, for its net, on the day of the charge (`Perimeter::counted`);
  the cancellation counts for nothing. Unless the member chose its category, the charge takes that of
  the other leg (the voucher purchase). The link keeps the category it replaced (`V9182`, SQLite
  `V9028`) and unlinking puts it back. An unlinked pair is left as the bank shows it, so no total changes on its own.

Limits: without a categorized voucher leg the charge keeps its category (a transfer: not counted). The
transaction lists still show the bank amount of the charge. Analyses outside the Budget section read
the bank rows as they are. A charge linked alone before this change keeps counting in full until the
entry is edited and saved.

### Several transactions for one entry

Any number of transactions (20 at most) can pay an entry. They all get
the same share, `(S - other share) / S`, where `S` is their sum, so a partial purchase follows the same
rule whatever their number. A share the member typed is left alone, and is still there once unlinked.

- `POST /api/tricount/entries/{id}/match` sets the whole list (`transactionIds`, or `transactionId`).
- `POST /api/tricount/entries/{id}/transactions` adds to it.
- `DELETE /api/tricount/entries/{id}/transactions/{transactionId}` removes one; what is left is weighed
  again, and the entry goes back to review with the last one.
- `GET /api/tricount/entries/{id}/candidates` looks for the amount still missing. `covered` replaces the
  sum of the linked transactions, for a choice that is not saved yet.

`matched_transaction_id` and `split_transaction_id` mirror the first two links. `set_links` is the only
writer of the three.

### One transaction for several entries

An order paid once is often entered as several expenses. The member can link one payment to each of
them **by hand**; the sync never does, since its candidates leave out what is linked. Entries and
transactions linked to one another, directly or not, form a group (`tricount/shared.rs`), and the rule
above applies to the group: `S` is the sum of its transactions and the other share the sum of those of
its entries. 28.97 paid for 16.50 (all the partner's) and 12.00 (by half) leaves
`(28.97 - 22.50) / 28.97`, or 6.47, to the member. A group of one entry is computed as before.

- Unlinking, ignoring, editing or removing one entry weighs what is left again; a transaction no entry
  holds any more counts in full. A sync, a Swile refusal and the removal of a connection do the same.
- The gap is the group's (its transactions less its entries), carried by its first entry only.
- Only expenses the member paid share a transaction: never an income, a reimbursement, a co-payer's
  copy, a withdrawal or a cash wallet line, and never across two members. Cash does not complete a
  shared payment either (`TRICOUNT_CASH_NOT_SHARED`, `TRICOUNT_SHARED_PAYMENT`).
- A shared payment is not offered to « apply the bank amount », alone or in a batch.
- The search of the dialog also offers linked transactions (`linkedTo`, `remainingAmount`); the
  suggestions do not.
- A Swile complement still comes and goes as a pair for each entry, and the category borrowed for the
  charge is chosen over the whole group.

### Refused links

A transaction taken off an entry by hand, with Unlink, Edit or the removal of one line, is written to
`tricount_entry_rejection`. The sync never links that pair again and the list does not suggest it. It can
still be found in the dialog, and linking it by hand forgets the refusal. Ignoring an entry refuses
nothing.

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
the transaction goes the wrong way or explains an entry it cannot be shared with. Choosing the transaction is
not typing a share: it stays computed, and follows later corrections.

### Amount gaps

`GET /api/tricount/connections/{id}/entries?status=GAP` lists the linked entries whose amount is
0.05 EUR or more away from the sum of their bank transactions, and every answer carries the total in
`gapSummary`, then for each direction: `tricountAboveBank` (a transaction is missing, or a typing
mistake) and `bankAboveTricount` (usually a purchase shared in part). `balanceImpact` is the gap times the co-payer's part: what it
adds to the couple balance, above zero in the member's favour. It changes sign on an `INCOME`.
A partial receipt on a larger bank debit is a gap too, since nothing tells it from a typing mistake:
the tab has a filter for each direction.

### Correct an amount on Tricount

The Gaps tab can give an expense the sum of its bank transactions, one expense at a time or every gap
shown up to a limit. Both ask for a confirmation first, since everyone in the Tricount sees the change.

- `POST /api/tricount/{id}/entries/{entryId}/apply-bank-amount` corrects one.
- `POST /api/tricount/{id}/discrepancies/apply-bulk` (`entryIds`, 100 at most, and `maxDiffEur`) corrects
  several within one Tricount session, 150 ms apart. It answers `succeeded` and `failed`: one refusal does
  not stop the others, except a 429, after which nothing more is sent. The app sends 25 at a time.

`RegistryEditor` opens a session, reads the registry, attaches it to the session with
`registry-synchronization` (what allows the writes), then sends one `PUT` of the whole entry for each
correction. Everything but the amounts goes back as it came. Each part is scaled on its own amount and
rounded to the cent, and the last member who takes part gets the cent left over, so the parts add up to the total.

Refused with a 400, and nothing is written:

- an income, a reimbursement, a deleted entry, or an expense without a linked transaction;
- another currency between the entry and its Tricount, or between the entry and a transaction;
- an amount that is no longer the one Picsou knows: someone edited it since the last sync;
- a gap under 0.01, or above `maxDiffEur`.

Once Tricount has taken a correction, the entry and the share of its transactions are updated at once. A
share the member typed is left alone. If that write fails, or Tricount does not answer in time, the next
sync brings Picsou in line.

### Join a Tricount of the household

A partner who already connected a Tricount saves the other one from pasting the link. The household is
whoever shares an account with the member (`access::co_holders`), not everybody on the instance.

- `GET /api/tricount/household-available` lists the Tricounts the household connected and the member did
  not: `sourceConnectionId`, title, currency and the participants nobody in the household is yet. One that
  cannot be read right now is left out.
- `POST /api/tricount/join-household` (`sourceConnectionId`, `selfAlias`) copies the sharing key on the
  server, then goes on as a connection made with the link: own budget account, own matching, first sync.
  It answers 404 when the source is not the household's, whether it exists or not, 400 for a participant
  already taken or unknown, and 409 when the member is connected already.

The sharing key opens the Tricount to anybody, so no answer carries it: the connection list does not
either, and a new budget account no longer keeps it in `external_account_id`.

## Gotchas / Pitfalls

- The `PUT` of an entry replaces it: a field left out is lost, so `entry_body` gives up on an entry it
  cannot copy in full. bunq refuses the entry's own `type` (`MANUAL`) in the body.
- The sharing key is part of the registry URL. Log a `reqwest` error with `without_url()` only.
- Links made by hand before mid-December 2026 marked their share as typed, so the sync does not make it
  follow a correction. A change of the links by hand clears the mark when the share is exactly the one
  the link computes (`Leg::is_typed`).
- Links made by the sync before V9178 are kept, wrong ones included: Unlink refuses them for good.
- Deleting the connection keeps the shares already set on the bank transactions.

- If one transaction of an entry is deleted, the entry keeps the others and their share is computed on
  what is left. The gap shows what to add again.
- `tricount_entry_transaction` says which transactions are taken, not the two columns of
  `tricount_entry`. Read it with `links_of_member`.

## Tests

- `backend-rs/src/connectors/tricount/matching.rs`: the rules, pass by pass.
- `backend-rs/src/connectors/tricount/swile.rs`: how charges and cancellations are paired.
- `backend-rs/tests/integration/sync/tricount.rs`: the sync through the API, on a synthetic registry.
- `backend-rs/tests/integration/sync/tricount_shared.rs`: one payment for several entries.
- A search here, as in the transaction lists, also finds an amount (`ledger::decimal::amount_matches`, `lib/amount-search.ts`).
- `frontend/src/pages/sync/TricountTab.test.tsx`: the tab.
