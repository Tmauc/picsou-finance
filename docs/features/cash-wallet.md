# Feature: Cash wallet (« Liquide »)

> Last updated: 2026-12-23

## Context

A cash withdrawal counted as spending on the day it was made, and what was then paid in cash counted
again once it was linked to a Tricount entry, or not at all. The wallet is where withdrawn cash
waits until it is spent.

## How it works

`POST /api/cash-wallet` opens one per member: a manual checking account left out of the net worth,
marked by `external_account_id = picsou:cash:<since>:<activation day>`. `since` is the first Tricount
expense of the member (or an earlier withdrawal already linked to one). There is no migration.

`connectors/tricount/cash.rs` `reconcile` derives the wallet from bank rows, hand-typed rows and
Tricount links; running it twice changes nothing. It runs after every sync and import, after a
Tricount link change, and after an edit of the wallet.

| Row (`external_id`) | What it is |
|---|---|
| `atm:<id>` | the credit of withdrawal `<id>`, which becomes `virement-interne` |
| `tri:<key>:<uuid>` | the cash paid or received for a Tricount entry |
| `rest:<lot>` | « Liquide non détaillé »: what nothing explains of a past credit |
| `pocket:<demand>` | « Liquide déjà en poche »: covers a past expense no credit can |
| `count:<time>` | the line « Il me reste X € » wrote |

- **A withdrawal** is a debit of an account the member owns in full (checking or card, shown, in the
  net worth, in euros), in the budget, whose label says `retrait`, `DAB` or starts with `ATM`, and no
  `vir`, `virement`, `frais`, `commission` or `solde`. It enters whatever internal transfer category
  it has, by hand or not. Every pass checks it again: one that no longer qualifies leaves with its
  category, share and expense links back.
- **The past** (up to the activation day) ends at zero. Each credit leaves again the same day in the
  withdrawal's category, so no month changes: a withdrawal that was already a transfer leaves as one.
  An old cash expense draws first from the withdrawals it was linked to, then from the latest one
  before it, then older ones. What nothing explains of money received in cash takes the most frequent
  expense category of the withdrawals.
- **Later** withdrawals only credit the wallet. « Il me reste » writes the difference; a second count
  the same day replaces the first.
- **An outflow belongs to its entry**: amount (the total less the other links), date and share follow
  it; unlinked, ignored, removed or paid by someone else, it goes. Removing the Tricount connection
  keeps it, and reconnecting gives it back to the entry.
- A currency without an exchange rate is refused, never booked as euros.

## Gotchas / Pitfalls

- A linked expense booked in another budget cycle than its withdrawal moves the member's share to
  the expense's cycle at activation. The total is unchanged.
- After activation, giving a withdrawal an expense category by hand takes it out of the wallet, and
  back to a transfer puts it in again, with that category as its origin. Activation itself takes such
  withdrawals in, and keeps their category on the « non détaillé » line.
- The personal share of a withdrawal in the wallet cannot be edited: it is set on the wallet's lines.
- One expense linked at activation to both a transfer withdrawal and an expense one gets one
  category, the expense one: the budget of that case is not exactly kept.
- The wallet counts in budget views even with `include_off_net_worth=false`, is never linked to a
  Tricount entry by a sync and never paired as an internal transfer.
- The wallet cannot be deleted while it holds rows, and activation cannot be undone: restore a backup.
- Line names are stored in French whatever the interface language.

## Tests

- `tests/integration/sync/cash_wallet.rs`, unit tests in `connectors/tricount/cash.rs`.

## Links

- [ADR](../decisions/2026-12-23-cash-wallet.md), [Tricount](./tricount.md)
