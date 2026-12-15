# The `mauc` fork of Picsou

This repository (`Tmauc/picsou-finance`, branch `mauc`) is a personal fork of
[`Cloeille/picsou-finance`](https://github.com/Cloeille/picsou-finance). This document lists
everything that sets it apart from upstream, and how to take upstream changes without breaking the
production database.

| Reference | Value |
|---|---|
| Upstream base of the fork | `222d2121`, just after release 1.3.11 |
| Delivered branch | `mauc` |
| Images | `ghcr.io/tmauc/picsou-finance:mauc`, `ghcr.io/tmauc/picsou-finance/amundi-auth:mauc` |
| Added migrations | PostgreSQL `V171` to `V176`, SQLite `V18` to `V22` |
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
- **Family view.** Shared wealth includes co-owned accounts, counted once.
- **Scope selector** `Me | Joint | Household` (`ScopeBar.tsx`, `budget/lens.rs`), kept from tab to tab
  for the session, with a switch for the accounts excluded from net worth. Writes always answer with
  the member's own view, whatever the scope on screen.
- **Couple balance** (`/budget/couple`, `budget/couple.rs`): joint balance, monthly spending rate over
  3, 6 and 12 cycles, provisions for quarterly and yearly charges, runway, money received against the
  need, and the top-up per person. A simulator compares `50/50` with a split by income. Each Tricount
  balance is there too. The partner's income stays in the browser and is cleared at sign-out.

Notes: [ownership shares](docs/features/account-ownership-shares.md), [budget](docs/features/budget.md).

## 2. Tricount connector

Code: `backend-rs/src/connectors/tricount/`, `frontend/src/pages/sync/TricountTab.tsx`. Migrations
`V173` and `V176`. Note: [docs/features/tricount.md](docs/features/tricount.md).

- **Read from a sharing link**, no password. The key of the link is never logged.
- **Matching in 4 passes**: exact amount; close amount and same merchant or kind of shop; ranked
  candidates to pick by hand; a `Swile + card` pair that adds up to the expense. The `DDMM` date
  written in a card label counts as the purchase date.
- **Co-payer account**, budget only and outside net worth: the member's part of what others paid.
- **Reimbursements neutralised both ways**, sent or received (share 0 and the internal transfer
  category).
- **Full audit by tab**: to review, linked, paid by others, reimbursements, ignored, with unlink, pick
  another transaction, and a **Breakdown** of what a reimbursement settles.
- **Entries edited or removed in Tricount**: their effects are undone at the next sync.
- A share or a category chosen by hand is never overwritten.

## 3. Swile connector

Code: `backend-rs/src/connectors/swile/`, `frontend/src/pages/sync/SwileTab.tsx`. Migration `V175`.
Note: [docs/features/swile.md](docs/features/swile.md).

- **Meal voucher account, budget only** (`exclude_from_net_worth`).
- **Three ways in**: e-mail and password then the e-mailed code (2 steps), a pasted session token, or
  a JSON / CSV import without duplicates. The password and the code are neither stored nor logged.
  The session is encrypted in the database and renews itself.
- **Swile API v3**: amounts in cents, pagination to the end of the history.
- **Card part left out**: when the bank card completes a payment, only the voucher part goes on the
  account. The bank debit already exists elsewhere.

## 4. Budget, cashflow, recurring payments and forecast

Note: [docs/features/budget.md](docs/features/budget.md).

- **All-time and custom periods**, kept while browsing and in a category's detail.
- **Personal share per transaction** (`V172`), set from its detail, with a badge in the list.
- **Search in the category pickers** (`CategorySelect.tsx`): several letters or words, accents
  ignored, parent name included, keyboard navigation. Used wherever a category is picked.
- **Ignored recurring payments** folded under the active ones.
- **Calendar view** of due dates (`RecurringCalendarView.tsx`).
- **Merchant logos**: French brands added (`V174`), and a switch in Settings.
- **Real left to spend** per day, **two savings rates** (liquid and wealth) and the **8 largest
  merchants** (`budget/insights.rs`).
- **Price-rise radar**, upcoming yearly renewals and charges smoothed by month
  (`budget/recurring.rs`, `SmoothedChargesCard.tsx`).
- **12-month balance forecast** with a safety threshold (`budget/forecast.rs`).

## 5. French connectors and net worth

- **Amundi-TC**: the `epargnant.amundi-tc.com` portal next to `amundi-ee.com`. The sidecar accepts only
  these two addresses. It needs the fork's `amundi-auth` image.
- **Accounts outside net worth** (`V171`, `account.exclude_from_net_worth`): left out of net worth, its
  history, the allocation and the family view, but visible in the budget.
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

They are **deployed in production**: never change their content, not even a comment, because the
checksum is verified at startup.

| PostgreSQL | SQLite | Content | Flyway checksum |
|---|---|---|---|
| `V171__add_exclude_from_net_worth` | `V18` | `account.exclude_from_net_worth` | `475299717` |
| `V172__add_transaction_personal_share` | `V19` | `transaction.personal_share_percent`, `personal_share_manual` | `727308554` |
| `V173__create_tricount_connector` | `V20` | `tricount_connection`, `tricount_entry` | `-524149376` |
| `V174__enrich_merchant_brands` | none (`src/db/sqlite/seed.rs`) | merchant brands and aliases | `-2136227407` |
| `V175__create_swile_connector` | `V21` | `swile_connection` | `-1237654041` |
| `V176__add_tricount_split_transaction` | `V22` | `tricount_entry.split_transaction_id` | `-233450575` |

### The collision is already there

Upstream 1.3.12 ships `V171__last_successful_sidecar_sync.sql` and, for SQLite, a `V18` of the same
name. The fork already uses these numbers. Merging as is would block the startup: two scripts for one
version, or a checksum that differs from the one in the database.

The way out is to give the numbers back: the fork's migrations move to a range upstream will not
reach, `V9171` to `V9176`. The engine already knows how, with the `RENUMBERINGS` table of
`backend-rs/src/db/flyway.rs`. At startup it rewrites the history rows whose version, description and
checksum match, without running the SQL again. It then applies upstream's `V171`, although its number
is lower.

This was tried on a copy of the code and a throwaway PostgreSQL 16 database, with the fork's current
history and upstream's `V171`: six rows renumbered, a single migration applied, nothing to do at the
next startup.

### Sync procedure

1. **Back up**: `pg_dump` of the production database, then `git tag backup/mauc-<date>`.
2. **Fetch**: `git fetch upstream`, then `git rebase upstream/main` on a work branch. The fork's commits
   are grouped by theme, in migration order.
3. **Renumber PostgreSQL**, once:
   - `git mv` each `V17x__….sql` of the fork to `V917x__….sql`, content unchanged;
   - at the top of `RENUMBERINGS`:

     ```rust
     moved("171", "9171", "add exclude from net worth", 475299717),
     moved("172", "9172", "add transaction personal share", 727308554),
     moved("173", "9173", "create tricount connector", -524149376),
     moved("174", "9174", "enrich merchant brands", -2136227407),
     moved("175", "9175", "create swile connector", -1237654041),
     moved("176", "9176", "add tricount split transaction", -233450575),
     ```

   - update `tests/integration/fixtures/java_flyway_history.tsv` and `src/db/schema.tsv`.
4. **Renumber SQLite** in `src/db/sqlite/migrate.rs`: `V18` to `V22` become `V9018` to `V9022`, after the
   upstream migrations in the list. SQLite has no renumbering table: a SQLite database already on the
   fork needs, with the app stopped and the file copied,
   `UPDATE picsou_sqlite_migrations SET version = '90' || version WHERE version IN ('18','19','20','21','22')`.
   Production runs on PostgreSQL and is not concerned. This step has not been tried.
5. **Check**: `make test-repo`, the Rust tests on PostgreSQL and on SQLite, `npm run build`,
   `npm run lint`, `npx vitest run`.
6. **Try it on a copy** of the production database before deploying: the log must report six renumbered
   rows and only upstream's migrations applied.

Later syncs have nothing left to renumber. A new migration of the fork takes the next number of the
range, `V9177`.

### Conflicts to expect with upstream 1.3.12

| Area | What to do |
|---|---|
| `RecurringTab.tsx`, `SubscriptionCard.tsx` and their tests | Upstream lets a recurring payment be edited from its menu (#1282). Its form is filled from `expectedAmount`, which the fork returns weighted. Use `rawAmount ?? expectedAmount`, otherwise saving halves a joint payment. Use `CategorySelect` there too. |
| `src/db/sqlite/migrate.rs`, `java_flyway_history.tsv` | See the renumbering above |
| `sync/member_sync.rs` (tests), `connectors/amundi.rs` (tests) | Keep both additions |
| `docs/INDEX.md`, `docs/features/budget.md` | Keep both additions |

Upstream files the fork changes the most, to read again at each sync:
`budget/{recurring,repo,flow,cashflow,allocation}.rs`, `BudgetPeriodContext.tsx`, `CategorizeTab.tsx`,
`TransactionDetailSheet.tsx`, `OwnershipEditor.tsx` and the four `i18n/locales/*.json` files.
