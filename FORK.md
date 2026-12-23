# The `mauc` fork of Picsou

This repository (`Tmauc/picsou-finance`, branch `mauc`) is a personal fork of
[`Cloeille/picsou-finance`](https://github.com/Cloeille/picsou-finance). This document lists
everything that sets it apart from upstream, and how to take upstream changes without breaking the
production database.

| Reference | Value |
|---|---|
| Upstream base of the fork | `bd84b83b`, release 1.3.13 and the three layout and font changes after it |
| Delivered branch | `mauc` |
| Images | `ghcr.io/tmauc/picsou-finance:mauc`, `ghcr.io/tmauc/picsou-finance/amundi-auth:mauc` |
| Added migrations | PostgreSQL `V9171` to `V9182`, SQLite `V9018` to `V9028` |
| New dependencies | none, neither Cargo nor npm |
| Sent upstream | never: no push, no pull request |

The same summary, in four languages, is in the app: **Settings > Fork (mauc)**, or the
**Fork (mauc)** tab of What's new. Its source is `frontend/src/lib/fork-features.ts`. A feature added
to the fork goes in both places, and gets a line in the [tracking matrix](#8-upstream-tracking-matrix).

## Contents

1. [Couple and joint account](#1-couple-and-joint-account)
2. [Tricount connector](#2-tricount-connector)
3. [Swile connector](#3-swile-connector)
4. [Budget, cashflow, recurring payments and forecast](#4-budget-cashflow-recurring-payments-and-forecast)
5. [French connectors and net worth](#5-french-connectors-and-net-worth)
6. [Fixes for upstream issues](#6-fixes-for-upstream-issues)
7. [Fork infrastructure and upstream sync](#7-fork-infrastructure-and-upstream-sync)
8. [Upstream tracking matrix](#8-upstream-tracking-matrix)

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
- **No duplicate joint account** (`ledger/access.rs`): when both partners connect the same bank, the sync
  recognises the account by its IBAN and leaves it to the one who already shares it. An account nobody
  shares with the member is never mentioned.
- **Joint account open to both**: the co-owner reads its transactions, in their own categories
  (`ledger/category_bridge.rs`). Only the owner changes anything.
- **Payments into the joint account are transfers**, not spending, even when both partners pay the same
  sum the same day (`ledger/transfers.rs`). A meal voucher purchase is never taken for
  one, and a card payment only when it faces the top-up it paid for.
- **Joint envelopes shared** by both partners, one per category. Those of the `Me` scope stay private.
- **Scope selector** `Me | Joint | Household` (`BudgetToolbar.tsx`, `budget/lens.rs`), kept from tab to tab
  and back on `Me` when the section is left, with a switch for the accounts excluded from net worth. Writes always answer with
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
- **A close amount is not enough**: another shop or an unrelated kind of shop is never linked without
  asking, a label with nothing in common must be exact to the cent and the only one, and a
  subscription is never linked.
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
- **Join a Tricount of the household**: when a partner who shares an account connected one, the other
  picks their name and joins in one click. The sharing key stays on the server.
- **Swile complement** (`tricount/swile.rs`, `V9182`): the charge on the bank card and its later
  cancellation are one line at their net, linked and freed together, and a linked pair counts once
  in the budget.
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
- **Refused payments left out**: a declined or cancelled operation is not a purchase. One imported
  before is removed at the next sync, and the Tricount expense it paid is freed.

## 4. Budget, cashflow, recurring payments and forecast

Note: [docs/features/budget.md](docs/features/budget.md).

- **One toolbar** for the tabs, the scope and the period (`BudgetToolbar.tsx`, `BudgetLayout.tsx`), on one
  row on a desktop and without sideways scrolling on a phone.
- **Envelopes per scope** (`V9177`, `budget.scope`): me, joint and household each have their own.
- **Fixed and flexible envelopes** (`V9179`, `budget.kind`): fixed charges are followed by status, the
  flexible ones by a bar with a mark for today. `budget.rollover_enabled` carries the leftover of the
  cycle before into the limit, per envelope and per scope.
- **Envelopes follow the period selector**: a past cycle has its own limit and leftover, and a longer range
  counts the monthly limit once per month.
- **All-time and custom periods**, kept while browsing and in a category's detail.
- **Personal share per transaction** (`V9172`), set from its detail, with a badge in the list.
- **Cycles named after the month they end in**, with their dates when the cycle does not start on
  the 1st: 26 November to 25 December is "December" (`PeriodNavigator.tsx`, `budget/cashflow.rs`).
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
- **Early salaries** (`V9180`, `budget_settings.payday_snap_days`): a salary booked up to 3 days before a
  payday cycle counts in the cycle it pays (`budget/cycle.rs`). 0 turns it off, and a cycle that starts on
  the 1st never moves anything.
- **Exceptional income** (`V9180`, `transaction.is_exceptional`), set from the transaction's detail: out of
  the savings rates and of the money left to spend, shown apart.
- **Several subscriptions of one merchant** (`budget/detection.rs`): one series per amount tier of 15%, when
  they run side by side. A change of price stays one series.
- **Duplicates and anomalies** (`budget/anomalies.rs`, `AnomaliesCard.tsx`): charges taken twice within 3
  days on the same account with compatible payment channels (never pairing transfers `VIR`/`WERO`, direct
  debits `PRLV`, withdrawals `DAB` or checks against card payments `PAIEMENT CB`/`PSC`/`CARTE`/`PAYWEB`)
  and matching normalized merchant/beneficiary (stripping bank prefixes, masked cards, `PAYWEB` codes,
  `DDMM` dates and alphanumeric references, keeping the 0.05 EUR tolerance only when the merchant matches),
  plus purchases above 2.5 times the median of their category, listed above the categorization inbox.
  `GET /api/budget/anomalies` exposes the twin transaction as `duplicateTransaction` alongside `duplicateOf`,
  the card reason displays the twin's label, amount and date, and clicking *View* opens a side-by-side pair
  comparison with 1-click access to open or edit either transaction. `V9180` `budget_anomaly_dismissal` keeps
  the ones a member called legitimate.
- **No duplicate parent category in Cashflow** (`spending-breakdown.ts`, `SpendingPage.tsx`,
  `CategoryDetailPage.tsx`, `budget/flow.rs`): when a parent category has both active sub-categories and
  direct transactions in the period, it appears once at root level with combined total, count and share,
  its direct transactions show as a *General* sub-row (`?direct=true` drill), and categories without active
  sub-categories stay a single row.
- **Collapsible parent categories on Spending** (`SpendingPage.tsx`, `spending-breakdown.ts`): each parent
  category with active sub-categories has a discrete chevron to fold or unfold its sub-categories without
  affecting row drill-down, a *Collapse all / Expand all* button appears in the breakdown header when groups
  exist, and collapsed parent IDs persist safely in `localStorage`.
- **Smart categorization rules management** (`budget/rules.rs`, `ManageTab.tsx`, `rules-helpers.ts`):
  `/api/categorization-rules` computes in one pass how many of the member's visible budget transactions match
  each rule using the exact same matcher as the categorization engine and exposes `matchedCount` (including
  in demo mode). Each rule displays a discrete `tabular-nums` transaction-count badge (muted neutral style
  for `0 tx` to spot unused rules at a glance), a sort selector orders rules by priority (default), most used
  or least used, and the rules card collapses or expands from its header while keeping the total rule count
  visible and persisting the collapsed state safely in `localStorage`.
- **Global floating back-to-top button** (`ScrollToTopButton.tsx`, `AppLayout.tsx`): a discrete floating
  `ArrowUp` button appears in the bottom-right corner across all pages once the main scroll container (or
  viewport) scrolls past 400 px, smoothly returns to the top while respecting `prefers-reduced-motion`, and
  offsets above the iOS mobile bottom bar (including `safe-area-inset-bottom`) and desktop toasts.
- **Systematic personal share & percentage display in Budget "Me" scope** (`budget/flow.rs`,
  `budget/categorization.rs`, `budget/repo.rs`, `manual_transactions.rs`, `TransactionRow.tsx`,
  `TransactionsList.tsx`, `CategoryDetailPage.tsx`, `BudgetTransactionsPage.tsx`): `GET
  /api/spending/category/{id}`, `GET /api/transactions` and `PATCH /api/transactions/{id}` expose
  `effectiveSharePercent` whenever a row counts for less than 100 % using the exact `budget/lens.rs`
  weighting formula (`personalSharePercent` override when set, else the account's
  `account_ownership.share_percent`, never double-dividing), and batch-expose `sharedTotalAmount` +
  `sharedSharePercent` for Tricount `IMPORTED_CO_PAYER` rows whose `amount` already holds the
  member's personal share (`self_share < total_amount`, never re-divided). In `Me` scope, every
  shared, partially weighted or co-payer transaction row displays its percentage badge (e.g.
  `50 %`), the personal share as the primary amount and the original total underneath (`sur …` /
  `of …`), while `Joint` and `Household` scopes omit share badges and captions to match their
  unweighted totals.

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
  loan's payments leave the spending when it ends. Before or after latent tax, at the French rates of 2026
  (31.4% CTO, 18.6% PEA / PER / employee savings, 17.2% life insurance).
  Note: [docs/features/wealth-attribution.md](docs/features/wealth-attribution.md).
- **True monthly cost of a property** (`HousingCostCard.tsx`, `V9181`): interest, insurance, property tax
  and charges on one side, principal repaid on the other, for the member's share or the whole. Property tax
  (`real_estate_metadata.annual_property_tax`) and monthly charges (`monthly_charges`) are persisted in the
  database through `PUT /api/accounts/{id}/real-estate` (owner writes, co-owner reads).
- **Early repayment and renegotiation simulator** (`components/loan/loan-simulation.ts`), on the loan and on
  its property. It writes nothing.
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

`V9171` to `V9180` are **deployed in production**, the first six under their former numbers `V171` to
`V176`, and `V9181` and `V9182` ship with the next image: never change their content, not even a comment, because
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
| `V9180__exceptional_income_payday_snap_and_anomalies` | `V9026` | `transaction.is_exceptional`, `budget_settings.payday_snap_days`, `budget_anomaly_dismissal` | `-270997068` |
| `V9181__real_estate_housing_costs` | `V9027` | `real_estate_metadata.annual_property_tax`, `real_estate_metadata.monthly_charges` | `-659317523` |
| `V9182__tricount_link_category_before` | `V9028` | `tricount_entry_transaction.category_taken`, `category_before` | `-699439117` |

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
`V9182` for PostgreSQL, `V9028` for SQLite, which `make new-migration NAME=…` picks by itself.

### Where the fork meets upstream 1.3.13

Upstream 1.3.13 and what follows it change no backend code and add no migration. They bring the install
card in Settings, container-query layouts for narrow cards and tablets, and new fonts. `OverviewTab.tsx`,
`RecurringTab.tsx` and `EnvelopesTab.tsx` take upstream's layout, with the fork's statuses, rollover and
roll-up badges put back in it.

Upstream lets a recurring payment be edited from its menu (#1282). Its form is filled from
`rawAmount ?? expectedAmount`: the fork returns `expectedAmount` weighted, and saving that would halve a
joint payment.

Upstream files the fork changes the most, to read again at each sync:
`budget/{recurring,repo,flow,cashflow,allocation}.rs`, `BudgetPeriodContext.tsx`, `CategorizeTab.tsx`,
`TransactionDetailSheet.tsx`, `OwnershipEditor.tsx` and the four `i18n/locales/*.json` files.

## 8. Upstream tracking matrix

Every feature of the fork, whether an upstream issue asks for it, and what to do at the next rebase.
The app shows the same tracking in **Settings > Fork (mauc)**: `Fork-only` or `Upstream #…`.

| ID | Feature | Upstream | Risk of a duplicate upstream | Migration | At the rebase |
|---|---|---|---|---|---|
| F01 | Amundi-TC employee savings portal | [`#1277`](https://github.com/Cloeille/picsou-finance/issues/1277) | High: a connector fix upstream would touch the same sidecar | none | Take upstream's version, drop the fork's |
| F02 | Budget weighted by ownership share, refunds netted | [`#1284`](https://github.com/Cloeille/picsou-finance/issues/1284) | High: upstream plans refunds and shared expenses together | none | Take upstream's version, drop the fork's |
| F03 | Budget-only accounts, outside net worth | Fork-only | Low | `V9171` `account.exclude_from_net_worth` | Keep the fork's |
| F04 | Personal share per transaction | [`#1284`](https://github.com/Cloeille/picsou-finance/issues/1284) | High: same need, probably another schema | `V9172` `transaction.personal_share_percent` | Take upstream's version; copy the data with a new migration, keep the old one |
| F05 | Tricount connector and matching | Fork-only | Low | `V9173` `tricount_connection`, `tricount_entry` | Keep the fork's |
| F06 | Tricount split payments and reimbursements | Fork-only | Low | `V9176` `tricount_entry.split_transaction_id` | Keep the fork's |
| F07 | Tricount entries with several transactions, refused links | Fork-only | Low | `V9178` `tricount_entry_transaction`, `tricount_entry_rejection` | Keep the fork's |
| F08 | Amount gaps corrected on the real Tricount | Fork-only | Low | none | Keep the fork's |
| F09 | Swile connector | Fork-only | Medium: a meal voucher connector is a likely addition | `V9175` `swile_connection` | Keep the fork's |
| F10 | Free periods, charges calendar, merchant logos | Fork-only | Medium: upstream seeds brands too | `V9174` merchant brands and aliases | Keep the fork's |
| F11 | Me, Joint or Household scope, envelopes per scope | Fork-only | Medium | `V9177` `budget.scope` | Keep the fork's |
| F12 | Couple cockpit and shared spending | Fork-only | Low | none | Keep the fork's |
| F13 | Insights, price-rise radar, 12-month forecast | Fork-only | Medium | none | Keep the fork's |
| F14 | Search in every category picker | Fork-only | Medium | none | Keep the fork's |
| F15 | Account status: active, paused, closed, archived | Fork-only | Medium | `V9177` `account.status`, `account.closed_at` | Keep the fork's |
| F16 | Debts card: principal, interest, insurance | Fork-only | Low | none | Keep the fork's |
| F17 | Family view with full account cards | Fork-only | Low | none | Keep the fork's |
| F18 | Property cost in snapshots, no loss before the purchase | [`#1281`](https://github.com/Cloeille/picsou-finance/issues/1281) | High: reported upstream | none | Take upstream's version, drop the fork's |
| F19 | Category rules at the Enable Banking import | [`#1280`](https://github.com/Cloeille/picsou-finance/issues/1280) | High: reported upstream | none | Take upstream's version, drop the fork's |
| F20 | Real estate concentration net of loans | [`#1268`](https://github.com/Cloeille/picsou-finance/issues/1268) | High: reported upstream | none | Take upstream's version, drop the fork's |
| F21 | All period with the whole history | [`#1058`](https://github.com/Cloeille/picsou-finance/issues/1058) | High: reported upstream | none | Take upstream's version, drop the fork's |
| F22 | Navigation bar at the bottom on iOS Safari | [`#1272`](https://github.com/Cloeille/picsou-finance/issues/1272) | High: reported upstream | none | Take upstream's version, drop the fork's |
| F23 | Swile wallets one by one | Fork-only | Low | `V9179` `swile_connection.wallets_json` | Keep the fork's |
| F24 | Fixed and flexible envelopes, rollover | Fork-only | Medium | `V9179` `budget.kind`, `budget.rollover_enabled` | Keep the fork's |
| F25 | Net worth attribution and FIRE simulator | Fork-only | Low | none | Keep the fork's |
| F26 | Joint bank account synced by both partners without a duplicate | Fork-only | Medium: upstream may guard it in the connectors | none | Keep the fork's |
| F27 | Joint account read by its co-owner, categories, transfers and envelopes shared | [`#1284`](https://github.com/Cloeille/picsou-finance/issues/1284) | High: upstream plans shared expenses | none | Keep the fork's, read `ledger/transfers.rs` and `budget/repo.rs` again |
| F28 | Join a Tricount a partner already connected | Fork-only | Low | none | Keep the fork's |
| F29 | Early salaries and exceptional income | Fork-only | Medium: upstream may rework the pay cycle | `V9180` `budget_settings.payday_snap_days`, `transaction.is_exceptional` | Keep the fork's |
| F30 | Hardened duplicate detection (payment channel + merchant proximity), side-by-side pair comparison, anomalies, several subscriptions per merchant | Fork-only | Medium: `budget/detection.rs` is upstream's | `V9180` `budget_anomaly_dismissal` | Keep the fork's, read `budget/detection.rs` again |
| F31 | True cost of a property (persisted in DB), loan simulator, 2026 FR tax rates (CTO 31.4%, PEA 18.6%, AV 17.2%) | Fork-only | Low | `V9181` `real_estate_metadata.annual_property_tax`, `monthly_charges` | Keep the fork's, update the rates each year |
| F32 | Cashflow parent-category deduplication with General direct sub-row and `?direct=true` drill | Fork-only | Medium: upstream may fix `SpendingPage.tsx` | none | Take upstream's version if it covers direct drill, else keep the fork's |
| F33 | Collapsible parent categories on Budget Spending with Collapse/Expand all and `localStorage` persistence | Fork-only | Low | none | Keep the fork's |
| F34 | Smart categorization rules matched transaction counter (`matchedCount`), sorting (priority / most used / least used) and collapsible section persisted in `localStorage` | Fork-only | Low | none | Keep the fork's |
| F35 | Global floating back-to-top button across all pages (400 px threshold, `prefers-reduced-motion`, iOS safe-area and toast-safe offset) | Fork-only | Low | none | Keep the fork's |
| F36 | Systematic effective personal share (`effectiveSharePercent`) and Tricount co-payer shared origin (`sharedTotalAmount` / `sharedSharePercent`), percentage badge and raw-amount caption on Budget transaction rows in `Me` scope (100% in `Joint`/`Household`, never double-dividing) | [`#1284`](https://github.com/Cloeille/picsou-finance/issues/1284) | Medium: upstream may add shared-expense row badges | none | Take upstream's version if it covers account ownership, per-tx override and co-payer entries without double division, else keep the fork's |
| F37 | Swile complement on a bank card: charge and cancellation read as one net line, counted once | Fork-only | Low | `V9182` `tricount_entry_transaction.category_taken`, `category_before` | Keep the fork's |
| F38 | A renamed Fortuneo operation is updated in place | Fork-only | Medium: upstream may fix `fortuneo/sync.rs` | none | Take upstream's version if it keeps the row id, else keep the fork's |
| F39 | A pay cycle is named after the month it ends in, with its dates, in the period selector and the cashflow series labels | Fork-only | Low: upstream may touch `PeriodNavigator.tsx` | none | Keep the fork's |
| F40 | A refused Swile operation is not imported, and one already imported is removed | Fork-only | Low | none | Keep the fork's |
| F41 | Stricter automatic Tricount linking: contradictions, exact cent without common word, stricter pairs | Fork-only | Low: `tricount/matching.rs` is the fork's | none | Keep the fork's |
| F42 | A meal voucher purchase, or a card payment not facing a top-up, is no leg of an internal transfer | Fork-only | Medium: upstream may change `ledger/transfers.rs` | none | Take upstream's version if it leaves purchases out, else keep the fork's |

Before each sync, read the state of the issues above and the release notes. Then:

1. **Upstream shipped it and it covers the need**: take theirs, drop the fork's code and its line here.
2. **Upstream shipped part of it**: take theirs as the base and keep only what it lacks, on top.
3. **Upstream shipped nothing**: keep the fork's, and resolve conflicts towards upstream's structure.
4. **A migration already applied is never removed or edited**, whatever happens to its feature. A column
   no longer used stays, and a new migration of the fork's range copies its data where upstream reads it.
