# The `mauc` fork of Picsou

This repository (`Tmauc/picsou-finance`, branch `mauc`) is a personal fork of
[`Cloeille/picsou-finance`](https://github.com/Cloeille/picsou-finance). This document lists
everything that sets it apart from upstream, and how to take upstream changes without breaking the
production database.

| Reference | Value |
|---|---|
| Upstream base of the fork | `3faa5222`, release 1.3.12 |
| Delivered branch | `mauc` |
| Images | `ghcr.io/tmauc/picsou-finance:mauc`, `ghcr.io/tmauc/picsou-finance/amundi-auth:mauc` |
| Added migrations | PostgreSQL `V9171` to `V9179`, SQLite `V9018` to `V9025` |
| New dependencies | none, neither Cargo nor npm |
| Sent upstream | never: no push, no pull request |

The same summary, in four languages, is in the app: **Settings > Fork (mauc)**, or the
**Fork (mauc)** tab of What's new. Its source is `frontend/src/lib/fork-features.ts`. A feature added
to the fork goes in both places.

## Contents

1. [Couple and joint account](#1-couple-and-joint-account)
2. [Tricount connector](#2-tricount-connector)
3. [Swile connector](#3-swile-connector)
4. [Budget, cashflow, recurring payments and forecast](#4-budget-cashflow-recurring-payments-and-forecast)
5. [French connectors and net worth](#5-french-connectors-and-net-worth)
6. [Fixes for upstream issues](#6-fixes-for-upstream-issues)
7. [Fork infrastructure and upstream sync](#7-fork-infrastructure-and-upstream-sync)

## 1. Couple and joint account

- **Weighting by share.** Budget, cashflow, spending, envelopes, allocation and recurring payments
  count each transaction for the member's part: `transaction.personal_share_percent` when set, else
  the account's `account_ownership.share_percent`. Shared recurring payments show a badge and keep
  the full amount in `rawAmount`.
- **Sharing current and savings accounts.** The ownership block, so far kept for real estate, also
  shows on a current or savings account (`OwnershipEditor.tsx`), with a 50 / 50 shortcut.
- **Family view.** Shared wealth includes co-owned accounts, counted once. Each shared account shows
  the card of the accounts page: logo, bank, status, last sync, the holder's part and the whole
  balance. The card opens the accounts you own or co-own. Closed accounts are folded and leave the
  total (`family/view.rs`, `FamilyDashboardPage.tsx`).
- **Scope selector** `Me | Joint | Household` (`BudgetToolbar.tsx`, `budget/lens.rs`), kept from tab to tab
  for the session, with a switch for the accounts excluded from net worth. Writes always answer with
  the member's own view, whatever the scope on screen.
- **Couple balance** (`/budget/couple`, `budget/couple.rs`): joint balance, monthly spending rate over
  3, 6 and 12 cycles, provisions for quarterly and yearly charges, runway, money received against the
  need, and the top-up per person. A simulator compares `50/50` with a split by income. Each Tricount
  balance is there too. The partner's income stays in the browser and is cleared at sign-out.
- **Shared spending by category** for the whole couple, the joint account or the Tricounts, which have
  their own monthly average. An expense that is on both counts once.

Notes: [ownership shares](docs/features/account-ownership-shares.md), [budget](docs/features/budget.md).

## 2. Tricount connector

Code: `backend-rs/src/connectors/tricount/`, `frontend/src/pages/sync/TricountTab.tsx`. Migrations
`V9173`, `V9176` and `V9178`. Note: [docs/features/tricount.md](docs/features/tricount.md).

- **Read from a sharing link**, no password. The key of the link is never logged.
- **Matching in 4 passes**: exact amount; close amount and same merchant or kind of shop; ranked
  candidates to pick by hand; a pair that adds up to the expense, `Swile + card` or two debits of the
  same merchant. The `DDMM` date written in a card label is the purchase date.
- **Only card purchases are matched to an expense without asking**: no transfer, direct debit or cash
  withdrawal. They can still be linked by hand.
- **One entry, several transactions** (`V9178`, `tricount_entry_transaction`): add or remove a
  transaction by hand, with what is left to match. All get the share of the whole.
- **A refused link stays refused** (`tricount_entry_rejection`): the sync never makes again a link the
  member undid.
- **Co-payer account**, budget only and outside net worth: the member's part of what others paid.
- **Reimbursements neutralised both ways**, sent or received (share 0 and the internal transfer
  category).
- **Full audit by tab**: to review, linked, paid by others, reimbursements, ignored, with unlink, pick
  another transaction, and a **Breakdown** of what a reimbursement settles.
- **Entries edited or removed in Tricount**: their effects are undone at the next sync. A corrected
  amount also updates the share of an expense linked by hand.
- **Amount gaps**: an expense 0.05 EUR or more away from the sum of its bank transactions is listed in
  its own tab, with the effect on the balance. A filter sets apart what to check (Tricount above the
  bank) from partial purchases (the bank above Tricount), each with its total. The list sorts by size
  or by date.
- **Correct a gap on the real Tricount**: an expense takes the sum of its bank transactions, alone or
  with every gap up to a chosen limit, after a preview. Each member keeps their proportion, and the
  rest of the entry is sent back untouched. Never an income, a reimbursement or a foreign currency.
- A share or a category chosen by hand is never overwritten.

## 3. Swile connector

Code: `backend-rs/src/connectors/swile/`, `frontend/src/pages/sync/SwileTab.tsx`. Migrations
`V9175` and `V9179`. Note: [docs/features/swile.md](docs/features/swile.md).

- **Meal voucher account, budget only** (`exclude_from_net_worth`).
- **Three ways in**: e-mail and password then the e-mailed code (2 steps), a pasted session token, or
  a JSON / CSV import without duplicates. The password and the code are neither stored nor logged.
  The session is encrypted in the database and renews itself.
- **Swile API v3**: amounts in cents, pagination to the end of the history.
- **Real balance**: meal vouchers plus gift wallets, read where Swile's own web app reads them, and kept in
  the snapshot of the day.
- **Each wallet on its own** (`V9179`, `swile_connection.wallets_json`): what it holds, what can be spent
  today and the day it expires, in the Swile tab and on the account's page.
- **Card part left out**: when the bank card completes a payment, only the voucher part goes on the
  account. The bank debit already exists elsewhere.

## 4. Budget, cashflow, recurring payments and forecast

Note: [docs/features/budget.md](docs/features/budget.md).

- **One toolbar** for the tabs, the scope and the period (`BudgetToolbar.tsx`, `BudgetLayout.tsx`), on one
  row on a desktop and without sideways scrolling on a phone.
- **Envelopes per scope** (`V9177`, `budget.scope`): me, joint and household each have their own.
- **Fixed and flexible envelopes** (`V9179`, `budget.kind`): fixed charges are followed by status, the
  flexible ones by a bar with a mark for today. `budget.rollover_enabled` carries the leftover of the
  cycle before into the limit, per envelope and per scope.
- **All-time and custom periods**, kept while browsing and in a category's detail.
- **Personal share per transaction** (`V9172`), set from its detail, with a badge in the list.
- **Search in the category pickers** (`CategorySelect.tsx`): several letters or words, accents
  ignored, parent name included, keyboard navigation. Used wherever a category is picked.
- **Ignored recurring payments** folded under the active ones.
- **Calendar view** of due dates (`RecurringCalendarView.tsx`).
- **Merchant logos**: French brands added (`V9174`), and a switch in Settings.
- **Real left to spend** per day, **two savings rates** (liquid and wealth) and the **8 largest
  merchants** (`budget/insights.rs`). A rate under -100%, common before payday, is capped and explained.
- **Price-rise radar**, upcoming yearly renewals and charges smoothed by month
  (`budget/recurring.rs`, `SmoothedChargesCard.tsx`).
- **12-month balance forecast** with a safety threshold (`budget/forecast.rs`).

## 5. French connectors and net worth

- **Amundi-TC**: the `epargnant.amundi-tc.com` portal next to `amundi-ee.com`. The sidecar accepts only
  these two addresses. It needs the fork's `amundi-auth` image.
- **Account status** (`V9177`, `account.status` and `closed_at`): active, paused, closed or archived. A
  closed account keeps its history and leaves today's totals, forecasts and selectors. An archived
  one is hidden everywhere.
- **Debts card**: the principal, interest and insurance of each monthly payment, what the loan has cost
  so far, and a link to its account.
- **Property snapshots record the cost** (price, fees and works) as the invested amount, and the monthly
  valuation writes its snapshot right away. Snapshots already written are not rewritten.
- **Accounts outside net worth** (`V9171`, `account.exclude_from_net_worth`): left out of net worth, its
  history, the allocation and the family view, but visible in the budget.
- **Net worth attribution** (`GET /api/wealth/attribution`, `budget/attribution.rs`): what moved the net
  worth over a period, split to the cent between savings, loan principal paid, and markets and property,
  with the liquid wealth and the safety cushion in months. `Me` or `Household`.
- **FIRE simulator** (`pages/analysis/fire.ts`): filled in from the real spending, savings and loans; a
  loan's payments leave the spending when it ends. Before or after latent tax.
  Note: [docs/features/wealth-attribution.md](docs/features/wealth-attribution.md).
- **Real estate gain before the purchase**: the chart no longer shows a loss before the purchase date.

## 6. Fixes for upstream issues

| Issue | Fix |
|---|---|
| `#1280` | Category rules apply as soon as Enable Banking imports |
| `#1268` | The real estate concentration alert uses the value net of loans |
| `#1058` | The `All` period shows the full history (account, accounts, goals) |
| `#1272` | The navigation bar stays at the bottom of the screen on iOS Safari |
| `#1284` | A refund is deducted from its category, in Cashflow and the Sankey |

When upstream fixes one of these, take its version and drop the fork's.

## 7. Fork infrastructure and upstream sync

### Images

`.github/workflows/fork-mauc-ghcr.yml` builds the app and `amundi-auth` for `linux/amd64` on each push
to `mauc`, in this repository only. Tags: `mauc` and `sha-<commit>`. A `sha-…` tag allows a rollback,
but only to an image that knows every migration already applied.

### Migration inventory

`V9171` to `V9178` are **deployed in production**, the first six under their former numbers `V171` to
`V176`, and `V9179` ships with the next image: never change their content, not even a comment, because
the checksum is verified at startup.

| PostgreSQL | SQLite | Content | Flyway checksum |
|---|---|---|---|
| `V9171__add_exclude_from_net_worth` | `V9018` | `account.exclude_from_net_worth` | `475299717` |
| `V9172__add_transaction_personal_share` | `V9019` | `transaction.personal_share_percent`, `personal_share_manual` | `727308554` |
| `V9173__create_tricount_connector` | `V9020` | `tricount_connection`, `tricount_entry` | `-524149376` |
| `V9174__enrich_merchant_brands` | none (`src/db/sqlite/seed.rs`) | merchant brands and aliases | `-2136227407` |
| `V9175__create_swile_connector` | `V9021` | `swile_connection` | `-1237654041` |
| `V9176__add_tricount_split_transaction` | `V9022` | `tricount_entry.split_transaction_id` | `-233450575` |
| `V9177__account_status_and_envelope_scope` | `V9023` | `account.status`, `account.closed_at`, `budget.scope` | `741542862` |
| `V9178__tricount_multi_links` | `V9024` | `tricount_entry_transaction` (filled from the existing links), `tricount_entry_rejection` | `-937031009` |
| `V9179__swile_wallets_and_envelope_kind` | `V9025` | `swile_connection.wallets_json`, `budget.kind`, `budget.rollover_enabled` | `987830529` |

### The V171 collision, solved

Upstream 1.3.12 shipped `V171__last_successful_sidecar_sync.sql` and, for SQLite, a `V18` of the same
name, two numbers the fork already used. The fork gave them back: its migrations moved, content
unchanged, to a range upstream will not reach.

- **PostgreSQL needs nothing.** At startup the `RENUMBERINGS` table of `backend-rs/src/db/flyway.rs`
  rewrites the six history rows whose version, description and checksum match, without running the SQL
  again. Upstream's `V171` then runs, although its number is lower, and `V9177` after it.
- **SQLite has no such table.** A SQLite database that already ran the fork is refused at startup with a
  checksum error and stays untouched. With the app stopped and the file copied:

  ```sql
  UPDATE picsou_sqlite_migrations SET version = '90' || version
  WHERE version IN ('18', '19', '20', '21', '22');
  ```

Both paths were run from a database made by the fork's previous build, on PostgreSQL 16 and on SQLite:
the fork's migrations keep their data, only upstream's and `V9177` are applied, and a second start has
nothing to do. The deployed image must be this one or a later one from then on: an older image does not
know the new numbers.

### Sync procedure

1. **Back up**: `pg_dump` of the production database, then `git tag backup/mauc-<date>`.
2. **Fetch**: `git fetch upstream`, then `git rebase upstream/main` on a work branch. The fork's commits
   are grouped by theme, in migration order.
3. **Check**: `make test-repo`, the Rust tests on PostgreSQL and on SQLite, `npm run build`,
   `npm run lint`, `npx vitest run`.
4. **Try it on a copy** of the production database before deploying: the log must report only
   upstream's new migrations.
5. **Publish**: a rebased branch needs `git push --force-with-lease origin mauc`.

There is nothing left to renumber. A new migration of the fork takes the next number of the range:
`V9180` for PostgreSQL, `V9026` for SQLite, which `make new-migration NAME=…` picks by itself.

### Where the fork meets upstream 1.3.12

Upstream lets a recurring payment be edited from its menu (#1282). Its form is filled from
`rawAmount ?? expectedAmount`: the fork returns `expectedAmount` weighted, and saving that would halve a
joint payment.

Upstream files the fork changes the most, to read again at each sync:
`budget/{recurring,repo,flow,cashflow,allocation}.rs`, `BudgetPeriodContext.tsx`, `CategorizeTab.tsx`,
`TransactionDetailSheet.tsx`, `OwnershipEditor.tsx` and the four `i18n/locales/*.json` files.
