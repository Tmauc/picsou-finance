# Feature: Budget & Cashflow

> Last updated: 2026-12-17

## Context

Picsou tracked *net worth* (balances, goals) but did not pilot *spending*: Enable Banking
synced only account balances, and `Transaction.category` was a free-form string filled by the
Finary import alone. The Budget module turns categorized transactions into the pivot for the
spending views — overview, spending flow, recurring charges, envelopes, and savings allocation —
fed by Enable Banking transaction ingestion with a 100% manual fallback (the module works with no
synced bank at all).

The 1.1.0 redesign (see ADR [2026-06-09](../decisions/2026-06-09-merchant-kb-and-budget-ia.md))
makes the module **zero-config and "Apple-like"**: every synced transaction is categorized
automatically by *brand* against an embedded, offline knowledge base — before the user tags a
single thing — and the single 7-tab page became a nested-route section with a clean information
architecture.

## How it works

Everything still hangs off one pivot: the **categorized transaction**. The views are
aggregations over the `transaction` table sliced by the **pay cycle** and the category
**kind** (`INCOME` / `EXPENSE` / `TRANSFER`). What changed in 1.1.0:

1. **Every transaction gets a clean canonical name** (`merchant_label`) and a **brand link**
   (`merchant_brand_id`), stamped on ingestion regardless of whether a category is assigned.
2. **Categorization is automatic by brand**, with a strict, never-inverted precedence.
3. **Categories form a tree** (`parent_id`) and carry a stable `slug` — the join key between the
   global brand KB and a member's own categories.
4. **The UI is a nested-route section** (`/budget/*`) instead of one tabbed page.

**Budget-neutral rows** (`transaction.budget_neutral`, V126) are left out of every budget,
cashflow, allocation, recurring-detection and categorisation query in `TransactionRepository`,
like hidden accounts, and the essential-expense estimator never matches one as the other leg of
a transfer (it reads every row of the window itself, so it skips them explicitly). They move money inside an investment wrapper (a CORUM Life coupon, fee or
switch, see [CORUM Life](./corum-life.md#operations)), or repeat on an immediate-debit card a
purchase its current account already counts (#667, see
[Bank sync](./bank-sync.md#account-type-detection)), or are the bank's PayPal Europe debit or
credit for a PayPal row (#1160, below), and show on their account page only. A
CORUM Life *payment* is not neutral: it is a `TRANSFER` (`investissement`) row and counts as a
contribution.

**PayPal copies** (`ledger::paypal`, #1160): a PayPal purchase funded from a bank account is a row
on the PayPal account, naming the merchant, and a `PRLV SEPA PayPal Europe …` debit on the current
account 0 to 5 days later; a refund, a PayPal credit following a debit of the same amount on the
same PayPal account by up to 180 days (PayPal's buyer protection), is a `VIR SEPA PayPal Europe …`
credit. Nothing but the amount,
the currency and the date ties them. Whenever `transfers::after_import` runs (after a sync, before and
after transfer pairing), a synced row of a visible `CHECKING` account whose label reads
`PAYPAL EUROPE`, spaces and punctuation aside, leaves the budget when it and a row of a visible
account whose provider is `PayPal` (an Enable Banking connection) have the same currency and
signed amount, 0 to 5 days apart, and are each other's single candidate. The pass owns the flag on
those bank rows and recomputes it both ways over the last 90 days, or the whole history before the
rules and before and after the pairing of `POST /api/categorization-rules/recategorize`, so a bank row whose PayPal row
is gone, or whose PayPal account is hidden, counts again from the next sync. Never left out:
- a bank PayPal debit with no PayPal row (a PayPal account not linked here);
- the bank credit for money received on PayPal and withdrawn: a PayPal credit followed within 3
  days by another debit of the same amount on its account is no refund (a debit the same day is
  its purchase only when there is no earlier one and it has its bank copy), so the withdrawal
  stays to transfer pairing;
- a bank row in a transfer category, as a top-up of the PayPal balance already paired;
- a bank row typed or categorised by hand (it still makes a match ambiguous): a hand
  categorisation is how a wrong match is put back, at the next sync.

A PayPal row in a transfer category takes no part: a withdrawal, or a row transfer pairing took
first, as when a bank's refund credit syncs before the PayPal refund and pairs with the purchase.
The pass runs again after transfer pairing, in `after_import` and in recategorize, so such a purchase's bank debit
counts from that same run. Enable Banking's PayPal feed holds no row for the bank funding of a
purchase, only the purchase and its refund. The pass owns the flag on the bank rows it reads, whatever set it; nothing else sets it on
synced `CHECKING` rows.

Known gaps:
- Two identical purchases a few days apart stay counted twice, and so do partial refunds and
  debits categorised by hand before this pass existed.
- Amounts that match by coincidence: a PayPal row paid from the PayPal balance can take out a
  genuine debit of the same amount from an unlinked PayPal account, which then counts nowhere;
  money received that repays a purchase of the same amount, withdrawn more than 3 days later,
  reads as a refund, so the withdrawal counts as spending; a top-up of the PayPal balance booked 0 to 5
  days after a purchase of the same amount, both synced at once, takes out the top-up's debit, so
  the top-up counts as income; a refund followed within 3 days by a new purchase of the same
  amount reads as a withdrawal, so its bank credit counts as income. A refund more than 180 days
  after its purchase counts as income.
- A bank that names PayPal only as the creditor, not in the label, is not recognised.
- A sync processes only the last 90 days: older rows stay counted twice until a recategorize, and
  hiding or deleting the PayPal account brings back only the last 90 days of its debits.
- A PayPal purchase categorised by hand as a transfer gives its bank debit back at the next sync,
  or the next recategorize when it is older than 90 days; until then it counts nowhere.
- A connection linked for the first time is processed at its next sync.
- A bank account retyped from `CHECKING` keeps the flags the pass last set; a PayPal account
  retyped from `CHECKING` still pairs, but its purchases leave the expense analysis, which reads
  `CHECKING` accounts only. The accounts of two members are never paired.

### Information architecture (`/budget/*`)

A single `BudgetLayout` (segmented sub-nav on desktop, bottom bar on mobile — same pattern as
`/setup`) owns an `<Outlet/>` over nested routes (`app/routes.tsx`, nav in
`pages/budget/budget-nav.ts`):

| Route | Page | Content |
|-------|------|---------|
| `/budget` (index) | `BudgetOverviewPage` | Hero "left to spend", mini-flow, Review banner (only if items), upcoming subscriptions, top categories |
| `/budget/spending` | `SpendingPage` | Cashflow **flow diagram**: Sankey in a card ≥ 640px, Flow Bars below |
| `/budget/spending/:categoryId` | `CategoryDetailPage` | Per-category drill: transactions with `MerchantAvatar` |
| `/budget/subscriptions` | `SubscriptionsPage` | KPI strip (monthly recurring expenses / income, net of the next 30 days), recurring series **v2** with Detect / Add in the list header: auto-confirm note + runtime/price badges (`SubscriptionCard`), upcoming agenda, then the "recent changes" feed + undo (`ActivityFeed`) |
| `/budget/envelopes` | `EnvelopesPage` | Envelopes + allocation; a parent envelope rolls up its whole subtree (M4) |
| `/budget/couple` | `CoupleBalancePage` | Joint accounts: balance, spending, provisions, runway; contribution simulator; Tricount balances and spending; shared spending by category, for the couple, the joint account or the Tricounts |
| `/budget/review` | `ReviewPage` | Uncategorized inbox — **contextual, not a permanent destination** |
| `/budget/settings` | `BudgetSettingsPage` | Category management, pay cycle, logo opt-in |

> The drill route is keyed by **`categoryId`, not slug**: user-created categories have no slug
> (only seeded defaults do), so the id is the only reliable identifier.

Apple principle: **Review is a nudge, not a tab**. It surfaces as a banner on the Overview only
when there are items to correct; in the ideal "grandmother" case there is nothing to review.

### Scope (`budget/lens.rs`)

`/api/cashflow`, `/cashflow/flow`, `/spending/*`, `/allocation`, `/budgets`, `/recurring`,
`/recurring/calendar` and `/recurring/activity` take two optional parameters, offered by
`BudgetToolbar` on the overview, cashflow, subscriptions and envelopes tabs. The scope is kept from tab
to tab and is `me` again once the section is left or the page reloaded; the off-net-worth switch is kept
for the browser session, with the period:

| Parameter | Value | What counts |
|-----------|-------|-------------|
| `scope` | `me` (default) | Each row for the member's part: `personal_share_percent`, else the account's ownership share |
| | `joint` | The co-owned accounts (a share under 100%, or several owners) and the Tricount co-payer accounts, at 100% |
| | `household` | Every account the member can read, at 100% |
| `include_off_net_worth` | `true` (default), `false` | `false` leaves out the accounts with `exclude_from_net_worth` |

- A Tricount co-payer account stores only the member's part of what somebody else paid; at 100% the
  entry's total counts instead.
- `household` stays inside the accounts the member owns or co-owns. An account another member only
  shares through the family settings shares a balance, not its transactions.
- A recurring series follows the account of its latest linked transaction, else of the latest one of
  the last 760 days that carries its name (a yearly charge is never detected, so never linked). With
  neither, it is left out of `joint`. A series the co-payer pays still counts for the member's part only.
- Each scope has its own envelopes (`budget.scope`, one per category and scope, `V9177`). `GET
  /api/budgets` lists those of the scope asked for, a new one takes the `scope` of its body (`me`
  by default) and an edit keeps the one it has. The envelope shown next to a category spending is
  always the member's own.
- Other writes answer with the member's own view, whatever the scope on screen.
- `GET /api/spending/category/{id}`, `GET /api/transactions` and `PATCH /api/transactions/{id}`
  expose `effectiveSharePercent` whenever a transaction counts for less than 100% under the active
  scope (`personal_share_percent` when set, else the account's `account_ownership.share_percent` in
  `me` scope; omitted at 100% and in `joint`/`household`). For Tricount `IMPORTED_CO_PAYER` rows
  whose `transaction.amount` already holds the member's personal share (`self_share < total_amount`),
  the same endpoints batch-expose `sharedTotalAmount` (signed like `amount`, in EUR) and
  `sharedSharePercent` (`self_share / total_amount * 100`, omitted at 100%, when an explicit
  `effectiveSharePercent` applies, and outside `me` scope). `TransactionRow` displays the percentage
  badge, the personal share (`HALF_UP`-weighted for `effectiveSharePercent`, or `amount` untouched
  for pre-split co-payer rows — never double-divided) and the original total caption in `me` scope,
  omitting them in `joint` and `household` scopes so rows always match the scope totals.

### Shared between partners

Categories belong to a member, so a row of a joint account carries a category of its owner.
`ledger/category_bridge.rs` gives the reader's own: the same slug, else the same name whatever the case,
else the one of the parent. It never crosses a kind, so a transfer stays a transfer. A category that
matches nothing keeps its owner's name. Cashflow, the flow diagram, spending, the category detail,
envelopes and the couple page all read through it.

The `joint` envelopes are those of every member who holds a share of one of your current or savings
accounts. Each partner sees them on their own category and can edit or delete them. There is one per
category: if both partners had made one before sharing, the oldest shows, and the other comes back when
the sharing ends or the first is deleted. An envelope moved to another category becomes the property of
the member who moved it. `me` and `household` envelopes are never shared.

### Fixed and flexible envelopes, rollover (`budget/envelopes.rs`)

- `budget.kind` (`V9179`) is `FLEX` by default. A `FLEX` envelope shows its bar with a mark at
  `cycleProgressPercent`, the share of the cycle gone by, today included. A `FIXED` one, a rent or an
  insurance, shows a status and no bar: overspent above its limit, paid from 90% of it, else pending.
  The page groups the two kinds once both exist.
- `rollover_enabled` carries the leftover of the cycle just before, in the envelope's own scope:
  `rolloverAmount = max(0, monthlyLimit - spent)`. It is computed on read from today's limit and does
  not build up over several cycles. An envelope created after that cycle carries nothing.
- `remaining`, `percent` and `overBudget` read `effectiveLimit`, the limit and the rollover together.
- `GET /api/budgets` takes the same `period`, `anchor`, `from` and `to` as `/api/cashflow`, the current
  cycle by default, and `cycleStart`/`cycleEnd` echo the range. Exactly one cycle, past or current, is
  scored as above. Over any other range the monthly limit counts once per month the range touches, a
  month begun in full, and nothing is carried over: fixed charges fall on one day, so a limit cut by the
  day would show them as overspent. `monthlyLimit` stays the limit of one month, `effectiveLimit` is the
  one to compare with. `cycleProgressPercent` is absent outside the cycle under way, and so is the mark.
- `kind` and `rolloverEnabled` are optional in the request: absent, a new envelope takes the defaults
  and an edited one keeps its own, which is how the MCP tools leave them alone. The form hides the
  rollover of a fixed envelope and turns it off.

### Payday and early salaries (`budget/cycle.rs`)

`cycle_start_day` (1 to 28) already makes a cycle run from payday to payday. `payday_snap_days` (`V9180`,
0 to 7, 3 by default) adds what it lacked: a bank pays before a weekend or a holiday, which left one cycle
with two salaries and the next with none.

- A credit in the `salaire` category, or one of its sub-categories, booked within that many days before
  a cycle starts counts on the first day of that cycle. Any other row, and a salary with no category yet,
  counts on the day it was booked. The row itself never changes: lists show the bank's date.
- It applies to ranges made of whole cycles (cashflow, flow, category detail, averages) and to the
  buckets of a longer range. A range that cuts a cycle, such as the year to date, keeps the booking days.
- On day 1 the cycle is the calendar month, not a payday: nothing moves, and the setting is hidden.
- A `PUT /api/budget/settings` without `paydaySnapDays` keeps the stored value.

### Exceptional income (`transaction.is_exceptional`, `V9180`)

`PATCH /api/transactions/{id}` takes `isExceptional` next to `personalSharePercent`; an absent field keeps
its value, and only a positive amount can be flagged (400 otherwise). The flag changes the overview
insights only: cashflow, flow and averages still count the income.

### Overview insights (`budget/insights.rs`)

`GET /api/budget/insights` takes the period and scope of the other views.

- **Safe to spend** always reads the cycle under way: the `CHECKING` balances less the recurring
  charges due until the cycle ends, over the days left, today included. A detected charge whose date
  passed without showing up on the account still counts; one entered by hand does not, since its
  date never moves.
- **`heldBack`** is already out of it: the exceptional income of the cycle and a salary that landed for
  the next one, less the net transfers that left the `CHECKING` accounts since the first of them came. What
  was spent from a bonus is not told apart, so it lowers the safe-to-spend like any other expense.
- A savings rate under -100% shows as `< -100 %`, the exact one in a tooltip: before the pay day the
  cycle has spending and hardly any income, and the figure means nothing.
- **Savings rates** are fractions of the period's income, less `exceptionalIncome`. The second one adds the principal of the
  loan installments due so far, from the amortization schedule of every `LOAN` account in scope,
  weighted by share. It assumes the installment is booked as an expense: filed under a transfer, it
  already left the spending and its principal counts twice.
- **Top merchants** group the spending by brand, else by label, refunds taken off. The change
  compares with the window just before, cut to the same number of elapsed days while the period runs.

### Duplicates and unusual charges (`budget/anomalies.rs`)

`GET /api/budget/anomalies` lists the charges of the **last 90 days** worth a check, newest first.
Amounts are what the bank booked, in euros, before any share; transfers and budget-neutral rows are
left out.

- `DUPLICATE`: the same account, the same direction, at most 0.05 € apart, at most 3 days apart,
  with **compatible payment channels** (transfers `VIR`/`WERO`/`PAYLIB`, direct debits `PRLV`,
  withdrawals `RETRAIT`/`DAB`, and checks are never paired against card payments
  `PAIEMENT CB`/`PSC`/`CARTE`/`PAYWEB` or against each other; an unprefixed `Unknown` label may
  still pair with a prefixed one, e.g. pending vs booked) and **merchant/beneficiary proximity**
  (same resolved `merchant_brand_id`, exact normalized merchant after stripping bank prefixes,
  masked card numbers, `PAYWEB` codes, `DDMM`/date fragments and alphanumeric reference codes, or
  significant non-generic token overlap). A charge is paired with the nearest earlier matching one
  only, so three in a row give two pairs. The response exposes the twin transaction in both
  `duplicateTransaction` and `duplicateOf` (for backwards compatibility).
- `OUTLIER`: an expense of at least 50 €, above 2.5 times the **median of its category over twelve
  months**, when the category has at least 4 expenses in that window.

Nothing is stored but the dismissals: `POST /api/budget/anomalies/dismiss` takes back the `kind` and
the `fingerprint` (the transaction ids), writes `budget_anomaly_dismissal` (`V9180`) for the member
who dismissed it, and answers 404 for a transaction they cannot read. On a joint account each
partner dismisses for themselves.

`AnomaliesCard` shows them above the categorization inbox, with "Legitimate" and "View transaction".
Duplicate rows show the twin transaction's label, amount and date right in the reason line, and
clicking "View transaction" on a duplicate opens a side-by-side comparison dialog showing both
transactions (initial vs flagged, including raw bank descriptions) with one-click buttons to open
and edit either transaction in `TransactionDetailSheet`. Outliers open `TransactionDetailSheet`
directly. Anomalies count in the badge of that tab, and the overview links to them. The card always
reads the member's own view, whatever the scope selector says.

### Price rises, renewals and smoothed charges (`budget/recurring.rs`)

`GET /api/recurring` adds these to each series, weighed like `expectedAmount`:

- **Price rise**: the latest charge against the median of the three before it (the one before it
  when there are fewer), reported above 3% *and* 1.00 EUR, with `annualizedImpact` over a year. It
  reads the charges, not `previousAmount`: the expected amount is a median that follows a new price
  two charges late. Income and variable series never report one. Charges come from the linked
  transactions, else from those with the series' name within 25% of its amount.
- **`monthlyProvision`**: a quarterly or yearly expense over 3 or 12 months. The page adds up the
  confirmed, non-stale ones. There is no half-yearly cadence.
- **Renewal radar**: computed in the browser from `nextDueDate`, for quarterly and yearly expenses
  due within 30 days; the badge stands out under 14.

### Balance forecast (`budget/forecast.rs`)

`GET /api/budget/forecast?months=12&include_variable=true` (1 to 24 months, plus the scope
parameters) walks calendar months from what the current accounts hold today.

- **Fixed charges** are the dated occurrences of the confirmed series, so a yearly charge weighs on
  its own month only (listed in `dueItems` with the quarterly ones), plus the credit-card payments
  already announced. A detected series whose date passed this month unseen still counts.
- **Income** is the recurring income due that month. Without any recurring income in scope it is the
  average of the last three complete pay cycles; in `joint`, that average includes the net transfers
  into the shared current accounts, since the partners fund the pot that way.
- **Variable spending** is the three-cycle average of what no series paid, Tricount co-payer
  accounts left out. `include_variable=false` drops it.
- The month under way counts averages for the days left only.
- Other transfers are not projected: money moved to savings every month lowers the real balance, not
  the forecast.

The card shows on the overview, in the scope selected, and on the couple page, always `joint`. The
safety threshold stays in `localStorage` (1000 by default) and is cleared at sign-out.

### Couple cockpit (`budget/couple.rs`)

`GET /api/budget/couple-balance` always reads the `joint` scope, whatever the selector says, minus
the Tricount co-payer accounts: what the partner paid there left no joint account.

- **Averages** cover the last 3, 6 and 12 *complete* pay cycles (`budget/history.rs`), fewer when the
  first transaction is younger; `monthsCovered` says how many. The cycle under way never counts.
- **Provisions** are the confirmed quarterly and yearly series of the joint accounts, over 3 and 12
  months. The transactions that paid them leave `everydayRate`, so `monthlyNeed` (`everydayRate` +
  provisions) never counts a yearly charge twice. A series is tied to its payments by its link, else
  by its name and an amount within 25%.
- **Funding** is what the joint `CHECKING` accounts receive from outside, per month: transfers in and
  income. A transfer whose exact opposite left another joint account within three days (joint
  savings, say) only moved money and is left out. `monthlyDelta` is the funding less `monthlyNeed`;
  a deficit shows half of it as each partner's top-up.
- **Balance** is what the shared `CHECKING` accounts hold; **runway** is the balance over the burn
  rate.
- **Income** is the member's own `INCOME` rows over 6 cycles. It prefills the simulator; the
  partner's income is typed, stays in `localStorage` and is cleared at sign-out.
- **Tricount**: paid less owed over every entry of the connection, reimbursements included.
- **Tricount spending** (`tricountMonthlyAvg`, `tricountCategories`) is the total of each expense at
  100%, whoever paid, per month over the same windows; `tricountMonthsCovered` starts at its first
  expense. Reimbursements, income and ignored entries stay out. The category is the one of the linked
  bank transaction, of the second payment when the first has none, or of the imported co-payer row.
- **`combinedCategories`** adds the two. An expense whose bank transaction already counts in the
  joint averages is left out of the Tricount side. The page offers couple, joint account or Tricount;
  the contribution simulator always follows the joint accounts.

An account becomes joint from its own page, with "Share the account"
([ownership shares](account-ownership-shares.md)).

### Picking a category

`components/budget/CategorySelect.tsx` is the only category picker, on the budget screens and in
the transaction dialogs. It groups categories by kind with each sub-category under its parent
(`category-options.ts`), and a search field keeps those whose name, or parent's name, holds every
word typed, whatever the case and accents. Arrow keys, `Enter` and `Escape` work from the field.

### Zero-config categorization

The elegant lever already existed: `CategorizationService.apply()` **never overrides** an existing
category. The offline brand KB therefore slots in as a pure **fallback** after the rule engine,
touching neither the engine nor its invariant. Precedence, highest first:

```
USER rule  >  learned AUTO rule  >  brand KB fallback  >  uncategorized
```

The pipeline for one transaction is `CategorizationService.autoCategorize`:

1. **`enrich(tx)`** — `MerchantNormalizer.normalize(...)` derives the clean `merchant_label`;
   `MerchantKnowledgeBase.match(...)` stamps `merchant_brand_id`. **Always runs**, even if the
   transaction ends up uncategorized.
2. **Existing category?** → leave it (and the enrichment) alone — the `categoryRef != null` guard.
3. **Member's USER/AUTO rules** (`apply`) — first match by priority wins.
4. **Brand fallback** (`applyBrandFallback`) — resolve the matched brand's `default_category_slug`
   against the member's `categoriesBySlug`. **No per-member `BRAND` rows are ever written** — the
   KB is consulted directly in memory, so a member who never wrote a rule is still fully
   categorized.

`recategorizeUncategorized(member)` (`POST /api/categorization-rules/recategorize`) re-runs the
whole pipeline over everything still uncategorized — useful after a new rule, a fresh sync, or a
**KB version bump** (`budget_settings.kb_version`). It deliberately has no empty-rules early-out:
the brand KB alone categorizes a rule-less member. Because `enrich` runs on every uncategorized
row and dirty rows are persisted even when no category is assigned, running recategorization also
recomputes stale `merchant_label` and `merchant_brand_id` values after a normalizer fix (such as
masked card numbers in #827) without needing a database migration; already-categorized rows are
left untouched.

### Merchant normalization & the knowledge base

- **`MerchantNormalizer`** (`backend-rs/src/ledger/merchants.rs`) — a **pure, static,
  Spring-free** class, the single piece of intelligence behind clean names *and* brand matching.
  `normalize(counterparty, description)` removes masked card numbers (e.g. `123456******7`)
  before stripping the payment-processor wrapper (`PAYPAL *…`, `SUMUP *…` — keep what follows the
  last `*`) so a masked PAN's final `*` is not mistaken for a processor separator, then removes
  leading transaction-type noise (`CB`, `ACHAT`, `PRLV SEPA`, `VIREMENT`…), card/reference digit
  runs, date fragments and stray punctuation, drops known glued processor prefixes (such as
  Lemonway's `LMW` in `LMWSNCF CONNECT`) when they start the first word and are immediately
  followed by at least three letters, and finally title-cases the result. Only two or more digits
  followed by two or more `*` count as a masked card number, so `****1234` and `Top-up by *6960`
  keep their shape. `matchKey(label)` produces a lower-cased, **accent-stripped**,
  whitespace-collapsed key so matching never depends on casing or accents
  (`MCDONALD'S → mcdonalds`). 100% unit-tested in isolation.
- **`MerchantKnowledgeBase`** (`backend-rs/src/ledger/merchants.rs`, `@Component`) — loads
  `merchant_brand` + `merchant_alias` **once** at startup into an **immutable `Snapshot`**
  published through a single `volatile` reference; `reload()` (also `@PostConstruct`) builds a new
  snapshot and swaps it atomically (a KB-version bump can call it). **Zero per-transaction I/O.**
  `match(matchKey)` tries multi-word **PHRASE** aliases first (longest pattern first, so
  `carrefour market` beats a bare `carrefour`), then single **WORD** aliases against each token,
  using word-boundary containment so `paul` ≠ `paula`.

### Schema (Flyway, member-owned where applicable)

> The redesign migrations start at **V38**: the budget foundation owns V33–V35, while V36
> (`transaction.name`) and V37 (`access_keys` / embedded MCP) were merged in from the 1.0.x line.

- **`V38__budget_categorization_foundation.sql`** — shared foundation:
  - `category` `+ parent_id BIGINT` (self-FK `ON DELETE SET NULL`), `+ slug VARCHAR(60)`; unique
    index `(member_id, slug) WHERE slug IS NOT NULL`, index `(parent_id)`; backfills
    slugs on the seeded default categories.
  - `transaction` `+ merchant_label VARCHAR(255)`.
  - `budget_settings` `+ kb_version INT` (per-member KB gate), `+ logo_fetch_enabled BOOLEAN NOT
    NULL DEFAULT false` (logos are opt-in, off by default).
- **`V39__merchant_knowledge_base.sql`** — **global** (not member-scoped) brand KB:
  - `merchant_brand (id, slug UNIQUE, display_name, default_category_slug, color, monogram,
    logo_domain)`.
  - `merchant_alias (id, brand_id FK CASCADE, pattern, match_type VARCHAR)` — `match_type` is
    `WORD | PHRASE`; patterns are stored **pre-normalized** (lower-case, accent/apostrophe-free).
  - `transaction` `+ merchant_brand_id BIGINT` (FK `ON DELETE SET NULL`) + index.
  - **Seeds 137 FR/EU brands** + a large alias set, mapping each to a `default_category_slug`.
- **`V92__default_category_impots.sql`** — adds `impots` / *Impôts & taxes* (EXPENSE) to
  `CategoryService.DEFAULTS` and backfills it for every already-seeded member. `ensureSeeded`
  only fires for a member with **zero** categories, so any later addition to the default set
  needs its own backfill migration. The row is appended at `MAX(sort_order) + 1` per member
  rather than slotted into the seed position, so a member's own ordering is left untouched.

### Cashflow flow diagram (Sankey)

- Cashflow, the diagram, spending totals and allocation read only the account, date, amount,
  currency, category and external ID of each movement. The external ID links mirrored trade
  legs. Convert and round each foreign amount before summing to preserve the cents. Detail
  views and recurring detection still read complete transactions.
- Allocation loads positions together for the eligible accounts. It prices each account at
  most once, when the pocket rules need its value.
- **`CashflowFlowService`** (`backend-rs/src/budget/flow.rs`) — aggregates income sources
  → a central **hub** → sinks into a node/link graph, excluding `TRANSFER` from income/expense
  exactly as `CashflowService` does (so `income`/`expense`/`net` still equal the cashflow totals).
  - **Transfers are netted, never summed gross.** One query returns every `TRANSFER` leg (both
    signs) on the member's accounts. Why net: counting only incoming legs made a €1,000 out-and-back on
    a Livret A look like €1,000 saved.
    - Per savings/investment account (`AssetClass.tracksContributions()`), `net = Σ signed legs`.
      `net > 0` → a **`SAVINGS`** sink (key `acct:<accountId>`, account name/colour, `assetClass`
      `SAVINGS` or `INVESTMENT`; the UI prefixes "Savings ·" / "Investment ·"). `net < 0` → a
      **`WITHDRAWAL`** source on the left (same `acct:<id>` key, "From · Livret A"): money taken out
      of savings to fund the period. `net == 0` → no node. A Livret A → PEA move is therefore a
      withdrawal source plus a savings sink and does not touch the current balance.
    - **External net** `ext = −Σ(every TRANSFER leg)`. Transfers between two linked accounts have both
      legs and cancel exactly; what remains left or entered the linked perimeter. `ext > 0` →
      **`TRANSFER_OUT`** sink (`__transfer_out__`, "Transferred out"); `ext < 0` → **`TRANSFER_IN`**
      source (`__transfer_in__`, "Transferred in"). This covers a transfer to/from an account Picsou
      does not see (e.g. an external Livret). It is deliberately *not* called savings — we can't know.
    - **Trade Republic trades** book both the cash leg (`<externalId>_cash`) and the mirrored
      investment leg (`<externalId>_inv`) under `investissement` (`TRANSFER`), so buys and sales
      stay out of spending/income, cancel out in external transfers, and appear as `SAVINGS` or
      `WITHDRAWAL` on the target investment account. As a safety net, if a member manually
      reclassifies a `_cash` leg out of `TRANSFER`, `trade_republic_cash_legs` /
      `consume_mirrored_leg` excludes its matching `_inv` transfer leg (same Trade Republic
      provider, external-id stem, date, and opposite amount) from both per-account and external
      transfer sums so the trade is counted once and never invents an external transfer. An
      unmatched investment leg keeps the normal transfer treatment; no counterparty is inferred.
  - **Sources**: income categories, `WITHDRAWAL` nodes (largest first), `TRANSFER_IN`, then a
    **`SHORTFALL`** source (`__shortfall__`, "taken from balance") when `out > in`.
  - **Sinks**: expense categories (top 8 + rollup), `SAVINGS` nodes (largest first), `TRANSFER_OUT`,
    then an **`UNSPENT`** node (`__unspent__`) when `in > out`.
  - With `in = income + withdrawn + transferredIn` and `out = expense + saved + transferredOut`:
    `unspent − shortfall == income − expense + Σ legs on non-tracked accounts`, i.e. the net change of
    the current accounts' balance. Surplus left on the checking account is `UNSPENT`, never "savings".
    When net transfer inflows exceed transfer outflows (`withdrawn + transferredIn > saved +
    transferredOut`, compared in integer cents via `isUnspentFromTransfers`), the frontend labels the
    `UNSPENT` sink "Added to balance" ("Ajouté au solde") instead of "Unspent" ("Non dépensé") across
    the Sankey, its `sr-only` data table, and `FlowBars`, and adds an explanatory hint in the tooltip
    so a deficit month funded by a savings withdrawal never reads as unspent income.
  - `CashflowFlowResponse` carries `saved`, `withdrawn`, `transferredOut`, `transferredIn` (all ≥ 0;
    at most one of the last two is non-zero); `net` stays `income − expense`.
  - Conservation invariant (test-locked): `intoHub == outOfHub == max(in, out)`.
  - **Known limits**: the two legs of one transfer booked on either side of a cycle boundary show up as a
    small transfer in/out in each cycle. Both legs of an internal transfer must be categorised
    `TRANSFER`. After each sync, `InternalTransferPairingService` pairs the legs it can prove
    (see *Internal transfer pairing* below); a leg it leaves alone (ambiguous, manual, more than
    three days apart) still shows as an external transfer or as spending. The allocation view
    (`AllocationService`) keeps its own gross
    rule (incoming legs only) and is not changed here, so its contributions can differ from the Sankey's
    net per-account figures.
- **Endpoints** (member-scoped, under `/api/`):
  - `GET /api/cashflow/flow?period=` → `CashflowFlowResponse` (nodes + links) — `CashflowController`.
  - `GET /api/spending/by-category?period=` → ranked expense list — `SpendingController`.
  - `GET /api/spending/category/{categoryId}?period=` → per-category drill — `SpendingController`.
- **Frontend**: `CashflowSankey` measures its card with a `ResizeObserver` and draws the Recharts
  `Sankey` (OKLCH `--chart-*` tokens) only when it is at least 640px wide: two 200px label columns
  plus a 240px diagram. A narrower card (phones, or a 768px window with the sidebar open, about
  392px) gets `FlowBars` (envelope-style progress bars) instead; with less room than the label
  columns Recharts would lay the columns out right to left. Pure mapping logic lives in
  `components/shared/flow-utils.ts` (unit-tested), keeping the component files Fast-Refresh-clean.
  Every Sankey node except the hub carries its name and amount. Recharts sizes nodes by
  `(height − (n−1)·nodePadding) / total`, so the padding stays fixed at one label line (18px) and the
  diagram grows 30px per node in its busiest column past a 360px minimum: a long sink list can't
  squeeze the nodes, and the labels, to nothing. The `FlowBars` sink list is titled "Income allocation"
  ("Répartition du revenu"), not "Out": it also holds savings, transfers and money left unspent, so it
  must not share a label with the expense KPI. When `hasTransferMovements(flow)` is true,
  `SpendingPage` shows a "Savings and transfers" switch in the diagram card header (default on);
  turning it off projects the graph client-side onto income and expenses only (`flowWithoutTransfers`,
  re-balanced with the backend's exact `net` via `SHORTFALL` or `UNSPENT` while preserving
  `__expense_more__` order) without refetching, and keeps the switch visible on transfers-only periods
  so the user can turn it back on.
- **Narrow cards never cut a name or an amount.** An envelope card keeps the category name alone in
  its header (up to two lines) and puts the remaining amount after the spent / limit pair under the
  bar: side by side from a 23rem card, stacked below that, so every card of a grid row has the same
  layout. A spending-breakdown row lets its transaction count drop under the name, and the allocation
  legend puts share and amount under the asset class on a card narrower than 20rem. The allocation
  donut, like the dashboard's, sets its radii as a share of the chart box, so a two-column card at
  768px shrinks the ring instead of clipping it. Grids take their columns from the tab's width, not
  the screen's, since the sidebar takes 300px of it: the overview recap is two columns from 24rem
  and four from 48rem, the recurring KPI strip three from 36rem (with "per month" wrapping under a
  long amount), and a to-categorize row puts its controls beside the title only from a 54rem list.
  `e2e/narrow-cards.spec.ts` checks these at 360, 768 and 1024px, with a check that no text in the
  page is cut by its card or drawn over other text.
- **`MerchantAvatar`** (`components/shared/MerchantAvatar.tsx`) — initial-monogram with a
  **deterministic colour derived from the name**, fully offline; switches to a proxied `<img>` only
  when `logo_fetch_enabled` (M5). Used across every transaction list.

### Internal transfer pairing

`InternalTransferPairingService.pairRecent(memberId, today)` finds the two legs of a transfer
between two of a member's own or co-owned accounts and categorises both `virement-interne` (#450). It runs
through `ReceivedDividendClassifier` once an import has committed, right after dividend classification:
after every member sync (`MemberSyncService`) and at the end of each Fortuneo and BoursoBank job.

- **Window**: the last 90 days of the member's owned and co-owned, visible accounts (the bank sync lookback),
  loaded 3 days wider on both sides. A row outside the window is never paired, but it still makes
  its group ambiguous, so a leg at the edge is not taken for unique because its rival was not read.
  Hidden accounts (often a second connector's copy) and loan and peer-loan accounts are left out:
  a repayment stays a `credit` expense.
- **Legs**: a debit and a credit on two different accounts, same currency, exactly opposite
  amounts, booked at most 3 days apart. Only cash legs qualify: no buy, sell, dividend or fee,
  no Trade Republic `TRADING` row, no budget-neutral row.
- **Manual wins**: a leg with `category_manual = true`, or a hand-entered row saved with a
  category, never takes part, so its partner is not paired either.
- **Ambiguity**: a pair is taken only when each leg is the other's single candidate. Two debits
  for one credit, or two credits for one debit, leave every leg of that group alone. A manual,
  typed or same-account leg counts as a candidate too (a refund on the same account, the real
  partner categorised by hand), so it blocks a guess without ever being paired itself.
- **Idempotent**: a leg already in a `TRANSFER` category (`epargne`, `investissement`, a previous
  pairing) keeps its category, so a second run writes nothing. An `EXPENSE`/`INCOME` category set
  by a rule, the brand base or the AI is replaced, and a pending AI suggestion is cleared.
- **Joint accounts**: the current and savings accounts the member co-owns take part, so paying one's
  share into the joint account is a transfer. Each leg gets the transfer category of the member who owns
  its account. Two partners who pay the same sum within three days are two transfers, as long as
  there are no more credits than holders and no more debits than credits. A row of the member whose label or
  counterparty holds the IBAN of a joint account is a transfer too, even without its other leg.
- **Known limits**: it never reads an account the member holds no share of. Manual and file imports (CSV, HomeBank, Actual
  Budget) are paired by the next sync, not at import time. A transfer whose legs differ (fees,
  currency conversion) is not detected. Deferred-debit card settlements (#363) are out of scope.

### Period navigation

All six period-aware budget views — Overview, Cashflow/Spending flow, Envelopes, Allocation,
Spending breakdown, and the per-category drill — follow one **`PeriodNavigator`**. It sits
next to the Cycle / Year toggle and lets the user step through past periods without leaving the page.

Both are part of `BudgetToolbar`, the one toolbar `BudgetLayout` puts above the figures: scope and
off-net-worth switch on the left, period on the right. It takes one row from 1024px and two below; with a payday cycle, the dated label wraps the period
part to a second row on desktops around 1280px.
`budget-nav.ts` says which tabs show it (`scoped`) and which show its period part (`periodic`), so
a page only reads `useBudgetPeriod()`. The period's bounds come from the overview's own cashflow
query. The tabs marked `secondary` collapse in the "More" menu of the tab bar, which scrolls on one
line on a phone.

**Backend: optional `anchor` query parameter**

Every period endpoint accepts `?anchor=YYYY-MM-DD` (default: today):

| Endpoint | Cycle window | Year (YTD) window |
|---|---|---|
| `GET /api/cashflow` | `cycleFor(anchor)` | Jan 1 → anchor |
| `GET /api/cashflow/flow` | `cycleFor(anchor)` | Jan 1 → anchor |
| `GET /api/budgets` | `cycleFor(anchor)` | Jan 1 → anchor |
| `GET /api/allocation` | `cycleFor(anchor)` | Jan 1 → anchor |
| `GET /api/spending/by-category` | `cycleFor(anchor)` | Jan 1 → anchor |
| `GET /api/spending/category/{id}` | `cycleFor(anchor)` | Jan 1 → anchor |

The computed `from`/`to` dates are echoed in every response; `PeriodNavigator` derives the display
label and step size from them. It only recomputes cycle bounds (`cycleOf`) to name the items of its
dropdown, and the running cycle until the first response lands.

**Year semantics**

- **Current year**: `from` = Jan 1, `to` = today (partial).
- **Past years**: `from` = Jan 1, `to` = Dec 31 (full year).

**Frontend: `PeriodNavigator`**

- **Label** — rendered from response `from`/`to` ("May 2026", "2024"). A pay cycle is named after
  the month it **ends** in, followed by its dates when `cycleStartDay` is not 1
  ("December 2026 · Nov 26 → Dec 25"); the narrow trigger keeps the short month only
  ("Dec 2026"). `cycleLabel` in `period-navigator-helpers.ts` is the one place that names a cycle,
  and `series[].label` of `GET /api/cashflow` carries the same end month (`YYYY-MM`).
- **Prev / Next arrows** — step to the immediately preceding or following cycle (month) or year.
- **Jump dropdown** — lists a fixed set of recent months (cycle mode) or years (year mode) for
  direct navigation without repeated clicking.
- **No future periods** — the Next arrow is disabled when the current anchor is at or past the
  current period; the user cannot navigate into the future.
- **Cycle↔Year reset** — switching the Cycle / Year toggle resets the anchor to today so the
  user always lands on the current period after a mode change.
- **`keepPreviousData`** — the prior period's data remains visible while the next one loads,
  eliminating blank-flash transitions during stepping.

**Shared period state across tabs**

Previously each budget page held its own local `useState` for the period mode, anchor, and custom
date range, lost on tab switch or category drill-down (`Outlet` remount). The full period selection
is **shared and persisted**:

- `BudgetPeriodProvider` (mounted in `BudgetLayout`,
  `frontend/src/pages/budget/BudgetPeriodContext.tsx`) exposes `useBudgetPeriod()` —
  `{ period, setPeriod, anchor, setAnchor, customFrom, setCustomFrom, customTo, setCustomTo, customRange }`
  — consumed by every period-aware nested route page (`OverviewTab`, `SpendingPage`,
  `CategoryDetailPage`, `EnvelopesTab`, `AllocationTab`).
- All four fields are backed by `sessionStorage` (`picsou_budget_period`, `picsou_budget_anchor`,
  `picsou_budget_custom_from`, `picsou_budget_custom_to`), so the active filter survives category
  drill-downs, tab switches within the same browser session, and page reloads.
- URL `?anchor=` query-param sync is a future enhancement (out of scope).

### Sub-categories (the category tree)

Categories nest **one level deep** — a parent with leaf children (e.g. *Logement* → *Loyer*,
*Énergie*). Transactions **only ever attach to a leaf**; a parent is a pure grouping node. That
single rule is what keeps every total honest.

- **Settings** (`pages/budget/ManageTab.tsx`) — `CategoryForm` carries a *parent* `<select>` listing
  same-kind root categories; the list renders children indented under their parent with a
  *sub-category* badge. The selector is **disabled once a category already has children** (a parent
  can't become a child), mirroring the server's two-level cap.
- **Structural invariants** (enforced in `CategoryService`, test-locked in `CategoryServiceTest`):
  a parent and its children **share the same `kind`**; a category **cannot become its own ancestor**,
  and a parent that has children cannot itself be re-parented (so there are never grandchildren);
  **archiving a parent cascades to its children** (un-archiving likewise). `parent_id` is a self-FK
  `ON DELETE SET NULL`, so deleting a parent re-roots its children rather than cascade-deleting them.
- **The spending breakdown stays per-category on the server** (`CashflowFlowService.spendingByCategory`).
  The server aggregates strictly per `category_id` and annotates each child row with
  `parentId/parentName/parentColor`; the **client** (`spending-breakdown.ts`, `buildSpendingDisplay`)
  groups active sub-categories under their parent and folds any transactions filed directly on that
  parent into the same group so a parent never appears twice at root level. The group header sums
  direct and child spend/count/share and drills into `/budget/spending/:parentId` (whole subtree);
  the parent's direct transactions appear inside the group as a "General" (`budget.flow.directCategory`)
  sub-row that drills into `/budget/spending/:parentId?direct=true`. A category with no active
  sub-categories in the period remains a simple standalone row with no "General" sub-row. Each
  parent group carries a discrete collapse/expand chevron beside the row link (without affecting
  the row drill-down), and when at least one parent group exists the card header offers a
  "Collapse all / Expand all" button; collapsed parent category IDs persist in `localStorage`
  under `picsou.spending.collapsedCategories`. There is still one server row per category, so no
  euro is ever double-counted.
- **Parent drill** (`CashflowFlowService.categoryDetail`, `pages/budget/CategoryDetailPage.tsx`) is
  the *one* spending path that sums a subtree: anchored on a single category, it queries
  `category_id IN (parent + children)` and returns a per-child rollup (`children: ChildSpend[]`)
  plus `directTotal`/`directCount` when direct parent transactions exist alongside children, above
  the subtree-wide transaction list; each sub-row drills one level deeper (`?direct=true` queries
  only `category_id = parent` and hides `children`). A leaf drill has no children and falls back to
  the flat list.
- **Parent envelopes roll up** (`BudgetService.toResponse`, badge in `EnvelopesTab.tsx`). `rollup` is
  **computed on read** (`!children.isEmpty()`), so an envelope on a parent automatically scores its
  whole subtree the moment a child exists — no stored flag. To stop a child's spend being counted
  twice, `assertNoEnvelopeOverlap` forbids a parent **and** any of its children both holding an
  envelope.

No migration was needed: `category.parent_id` + `slug` shipped in `V38` (M0) as foundation; M4 made
the tree user-facing across Settings, the Spending breakdown, the drill, and Envelopes.

### Recurring v2 — detection, auto-confirm & the activity feed

The pre-1.1.0 detector drifted on the raw `counterparty` and never auto-acted. M3 rebuilds it
around the canonical `merchant_label` identity and lets it **confirm high-confidence series
silently**, with a safety net so silent ≠ unexplained.

- **Recurring detector** (`backend-rs/src/budget/detection.rs`) — `group_by_identity` groups
  transactions by normalized merchant identity resolved in order: `merchant_label`, then
  `counterparty`, then `merchants::normalize(None, Some(&tx.description))` (shared with the
  series display label). Unenriched rows (such as imports or manual entries without a stored
  `merchant_label` or `counterparty`) therefore still group across varying dates and reference
  numbers and merge with later enriched rows; blank descriptions are skipped, while opaque dated
  rows whose stripping removes everything fall back to their trimmed text and stay separate.
  `analyse(transactions)` then scores a `Candidate`:
  `confidence = 0.45·regularity + 0.35·amountStability + 0.20·volume`. Amounts are classified
  `FIXED` (≤ 0.15 spread) / `VARIABLE` (≤ 0.40) / `UNSTABLE` (rejected). A series **auto-confirms**
  only with **≥ 3 occurrences, regular intervals, FIXED amount, and confidence ≥ 0.80**. `match_known`
  finds the series a candidate continues (see below) and `upsert` **never resurrects an `IGNORED`
  series**, auto-confirms only what is still `SUGGESTED`, and on a price step stamps `previous_amount` + `price_changed_at`, while
  linking every grouped row via `transaction.recurring_series_id`.
- **Several subscriptions under one merchant** (`series_of_group`) — `APPLE.COM/BILL` bills iCloud
  at 2.99 € and CapCut at 11.99 €, `FREE` a phone and a box. Each group is split in amount tiers
  (same direction, at most 15% above the smallest charge of the tier):
  - two or more tiers that are regular, fixed and **run at the same time** are as many series, when
    they explain every charge of the merchant;
  - a tier that ends before another starts is a **price change**: the new tier inherits its charges
    and its series;
  - otherwise the group is analysed whole, as a single subscription or a variable bill is. When that
    fails because one-off purchases surround a subscription, the tiers whose last three charges are
    equal to the cent are kept.

  A split series auto-confirms only when its last three charges are equal to the cent, so regular
  groceries stay suggestions. Labels are unique per member: the first series keeps the merchant's
  name, the next ones add their price (`APPLE.COM/BILL · 11.99 €`, `recurring::priced_label`), which
  follows a price change unless the member renamed the series. `match_known` pairs a candidate with
  the series of that name within 15% of its price, else with the one its charges are linked to, else
  with the only one of that name. Known limit: one of several subscriptions that moves by more than
  15% keeps its former price until the third new charge.
- **Price-change detection** — `isPriceChange(prev, curr)` fires only on a step that is **both**
  ≥ 0.01 absolute **and** > 5% relative, so cent-level drift on a "fixed" subscription stays quiet.
- **Runtime status is computed, never stored** — `recurring_status` is a native PG enum
  (append-only), so `LATE` / `DUE_SOON` / `SCHEDULED` / **`STALE`** are derived in
  `RecurringSeriesResponse.from(s, today)` from `nextDueDate` (DUE_SOON window = 7 days). **`STALE`**
  takes precedence over `LATE`: a CONFIRMED series whose `nextDueDate` is ≥ `STALE_MISSED_PERIODS`
  (= 2) cadence steps before today (computed via `Cadence.next()`) is marked STALE — excluded from
  `upcoming()` but still listed in `findAll()` with an "Inactive" badge. It auto-reactivates (reverts
  to the appropriate active status) when the detector refreshes the series on the next sync. Same for
  the DTO-only `RecurringRuntimeStatus` / `RecurringActivityType` enums.
- **Activity feed (the safety net)** — `RecurringSeriesService.activity(member, today)` derives a
  newest-first "what changed" list from series state over a 60-day lookback (no new table): a recent
  `priceChangedAt` emits a `PRICE_CHANGE` entry, else a recent silently-auto-confirmed `CONFIRMED`
  series emits an `AUTO_CONFIRMED` entry (price change preferred; one entry per series). `undo(id)`
  is **context-aware and idempotent**: a price change is *acknowledged* (clear `previousAmount` +
  `priceChangedAt`, keep the new amount); a silent auto-confirm is *rejected* (→ `IGNORED`, so
  re-detection won't re-confirm it).
- **Endpoints** (member-scoped): `GET /api/recurring` (now carries the v2 fields + runtime status),
  `GET /api/recurring/activity`, `POST /api/recurring/{id}/undo`, plus the existing
  detect/confirm/ignore/CRUD.
- **Frontend**: `SubscriptionCard` renders the v2 signals (runtime chip, "variable amount" tag,
  silent-auto-confirm note with the confidence %, price-from→to line) over the existing
  confirm/ignore/delete actions; `ActivityFeed` renders the feed and **nothing at all when empty**
  (Apple principle — no permanent review chore). Both are mobile-responsive via `flex-wrap`. New
  TanStack hooks `useRecurringActivity` / `useUndoRecurring` invalidate `['budget','activity']`
  (also swept by `useDetectRecurring`).
- **Editing a series**: the card's overflow menu has **Edit**, which opens `RecurringForm` (the same
  dialog as Add) filled with the series. Saving sends `PUT /api/recurring/{id}` with every editable
  field: the backend replaces label, counterparty, amount, cadence, next due date and category, so
  an emptied field is sent absent and cleared. The status is left as it was. The form is mounted
  only while open, so it always starts from the series as listed, and it keeps an archived
  category listed when the series still points at one. With hidden amounts, the edit dialog
  keeps the saved amount out of the input until you reveal it. You can edit other fields
  without revealing the amount. Closing the form resets the reveal for the next edit.
- **Recurring page layout (1.2.2 redesign)**: a three-card KPI strip on top, computed client-side
  by `pages/budget/recurring-summary.ts` — monthly totals normalise each cadence to a month and
  count only `CONFIRMED` series that are not `STALE` (the same set the upcoming calendar projects);
  the third card nets the calendar occurrences up to the 30th local day. Rows show a neutral
  directional tile instead of the category-coloured `MerchantAvatar`, and a status badge only when it
  is not `CONFIRMED`. Labels go through `lib/bank-label.ts` (`formatBankLabel`), which hides SEPA
  creditor / mandate / reference noise and rewords French transfer labels for display only; the raw
  label stays in the `title` attribute, and any synthesized wording comes from
  `budget.recurring.labels.*`, so it follows the interface language.

### Opt-in brand logos (M5)

Logos are a purely cosmetic, **off-by-default** layer over the offline `MerchantAvatar` monogram and
bank institution icons — they **never feed categorization** (ADR
[2026-06-09](../decisions/2026-06-09-merchant-kb-and-budget-ia.md)). The switch is surfaced in both
**Settings → Appearance** and **Budget → Manage** because the same `budget_settings.logo_fetch_enabled`
flag governs both merchant logos and bank/institution logos. When a member flips
`budget_settings.logo_fetch_enabled`, `MerchantAvatar` points its `<img>` at the
proxy and still falls back to the monogram on any load error, so a disabled or broken proxy is
visually indistinguishable from "this brand has no logo".

- **Port/adapter seam.** `MerchantLogoPort.fetch(domain)` is the abstraction; `DuckDuckGoLogoProvider`
  (`adapter/`) implements it against DuckDuckGo's keyless public icon service
  (`https://icons.duckduckgo.com/ip3/{domain}.ico`) — the privacy-aligned choice for a self-hosted
  app. Swap providers (Google s2, Brandfetch) by implementing the port; callers never change.
- **No SSRF surface.** The `logoDomain` always comes from the **seeded, bundled `merchant_brand`
  table** — never from user input — so the proxy can't be steered at an arbitrary host. The fetch is
  defensive regardless: a 5 s timeout, a 1 MB body cap, and a catch-all mapping every failure to
  `Optional.empty()`, so a flaky upstream can't break a page or pin a request thread.
- **In-memory TTL cache** (`MerchantLogoService`, mirroring `PriceService`): keyed by **global brand
  id**, hits cached 24 h, **misses cached 1 h** (so an unknown or temporarily-failing logo isn't
  re-fetched on every render). `brandId → logoDomain` resolves through the in-memory
  `MerchantKnowledgeBase` snapshot — zero DB I/O per request.
- **Three gates in the controller** (`MerchantController`, `GET /api/merchants/{id}/logo`), in order:
  a **per-IP rate limit** (→ 429, so the proxy can't be abused as an open relay), the **per-member
  opt-in** (→ 404 when off, so the avatar falls back exactly as for a missing logo), then the
  cache/fetch (→ 404 for an unknown or logo-less brand). Authentication is enforced upstream by
  `SecurityConfig`; the response carries `Cache-Control: private, max-age=1d` so the browser caches
  per user.

### Key files

**Foundation (ingestion + categorization)**
- `backend-rs/src/ledger/model.rs` (`+ parentId` self-`@ManyToOne`, `+ slug`), `Transaction.java`
  (`+ merchantLabel`, `+ merchantBrandId`), `backend-rs/src/ledger/model.rs`,
  `backend-rs/src/ledger/model.rs`, `backend-rs/src/ledger/model.rs`
- **New**: `backend-rs/src/ledger/model.rs`, `backend-rs/src/ledger/model.rs` (+ Spring Data repos)
- `backend-rs/src/ledger/merchants.rs` (pure), `backend-rs/src/ledger/merchants.rs`
  (`@Component`, in-memory snapshot)
- `CategorizationService.java` — `autoCategorize` (enrich → rules → brand fallback),
  `learnRule`, `recategorizeUncategorized`, `categoriesBySlug`
- `CategoryService.java` — CRUD + `ensureSeeded(member)` (seeds defaults + slugs);
  categories are archived, never deleted
- Ingestion: `backend-rs/src/sync/enable_banking/` (dedup, then `autoCategorize`),
  `backend-rs/src/ledger/manual_transactions.rs`

**Spending / flow:** `backend-rs/src/budget/flow.rs`, `CashflowController.java`
(`/flow`), `SpendingController.java`, DTOs `CashflowFlowResponse`,
`SpendingByCategoryResponse`, `SpendingDetailResponse`.

**Recurring v2** (M3): `RecurringSeries.java` (+ `confidence`, `amountMin/Max`, `variable`,
`previousAmount`, `priceChangedAt`, `autoConfirmed`); `backend-rs/src/budget/detection.rs`
(identity/auto-confirm rewrite), `backend-rs/src/budget/recurring.rs` (activity + undo +
runtime mapping), `backend-rs/src/budget/recurring.rs`; DTOs `RecurringSeriesResponse` (extended),
**new** `RecurringActivityResponse`, `RecurringActivityType`, `RecurringRuntimeStatus`;
`RecurringSeriesRepository.java`; migration `V40__recurring_v2.sql`.

**Envelopes / Allocation** (pre-1.1.0 logic under the new IA; parent-envelope subtree rollup +
overlap guard added in M4): `Budget.java` + `BudgetService` + `BudgetController`;
`backend-rs/src/budget/`; `backend-rs/src/budget/allocation.rs` + `AllocationController`.

**Sub-categories** (M4): `backend-rs/src/ledger/model.rs` (`parentId` self-FK), `CategoryService.java`
(tree invariants, archive cascade), `CashflowFlowService` (leaf-based annotation + parent drill),
`BudgetService` (rollup); frontend `pages/budget/{ManageTab,SpendingPage,CategoryDetailPage,EnvelopesTab}.tsx`.

**Opt-in logos** (M5): `MerchantLogoPort.java`, `DuckDuckGoLogoProvider.java`,
`backend-rs/src/budget/logos.rs` (TTL cache), `backend-rs/src/budget/logos.rs`
(rate-limit → opt-in → fetch gates); `backend-rs/src/http/rate_limit.rs` (`logoBuckets`);
`backend-rs/src/ledger/model.rs` + `BudgetSettingsService`/`-Request`/`-Response` (`logoFetchEnabled`).

**Frontend:** `pages/budget/BudgetLayout.tsx` (mounts `BudgetPeriodProvider`) +
`pages/budget/BudgetPeriodContext.tsx` (`BudgetPeriodProvider` / `useBudgetPeriod()`,
`sessionStorage`-backed period mode, anchor, and custom range) + `budget-nav.ts` + the nested pages above;
`pages/budget/{RecurringTab,SubscriptionCard,ActivityFeed}.tsx` + `recurring-summary.ts` (KPI strip) +
`budget-meta.ts` (runtime/activity lookups); `lib/bank-label.ts` (display-only label cleanup);
`features/budget/{api,hooks}.ts` (TanStack Query, cascade invalidations rooted at `['budget']`);
`components/shared/{MerchantAvatar,CashflowSankey,FlowBars,flow-utils}.ts(x)`;
`pages/settings/SettingsPage.tsx` (Appearance brand & bank logos switch);
`types/api.ts`; demo mocks in `demo/data/budget.ts` + `demo/index.ts`.

### Flow

```
Enable Banking sync ─▶ SyncService.fetchTransactions ─▶ dedup ─▶ persist (isManual=false)
                                                                      │
                              CategorizationService.autoCategorize    │
                              enrich (label + brand) → rules → KB      │
                                                                      ▼
                  transaction (category_id, merchant_label, merchant_brand_id, counterparty)
                       │            │             │            │             │
                   Overview      Spending      Envelopes   Allocation    Recurring
                   (left to     (flow Sankey /  (cycle      (stock+flux)  (detect)
                    spend)       Flow Bars)      spent)
```

SimpleFIN rows take the same path: `bank_import` categorizes the rows it is about to insert, and
never touches a stored one, so a category already set survives every sync.

## Technical choices

| Choice | Why | Rejected alternative |
|--------|-----|----------------------|
| Embedded **offline** brand KB | Zero-config auto-categorization without ML; privacy-preserving for a self-hosted app | External / ML categorization service (ADR 2026-06-02) |
| KB as a **direct fallback** (no stored `BRAND` rows) | No per-member row proliferation; precedence preserved by run-order + the `categoryRef != null` guard alone | A `RuleSource.BRAND` rule per member-merchant |
| `enrich` always stamps label + brand | Clean names & brand links are universal, even for uncategorized transactions | Stamp only when categorized |
| In-memory KB snapshot, `volatile` swap | Thread-safe, zero per-transaction I/O, hot-reloadable on version bump | Query the DB per transaction |
| Category **tree** (`parent_id`) + `slug` | Sub-categories; stable join key between global brands and member categories | Flat category list / match on names |
| **Leaf-only** spend aggregation + client-side parent grouping | One row per leaf can't double-count under both parent and child; the client groups and ranks by rolled-up total | Server-side subtree rollups for the breakdown |
| Nested-route IA (`BudgetLayout`) | Clean, scalable navigation; Review becomes contextual | Single 7-tab page |
| Sankey from a 640px card, Flow Bars below (by measured card width) | The Sankey needs its two label columns plus a readable diagram; a viewport breakpoint misses the sidebar eating the width | One chart for all sizes / CSS hide / viewport `md` breakpoint |
| Configurable `cycleStartDay` (1–28) | Budgets track the pay cycle, not the calendar month | Fixed calendar month |
| `CategoryKind` pivot (INCOME/EXPENSE/TRANSFER) | Transfers between own accounts must not count as spend/income | Single flat list |
| **Silent auto-confirm** of high-confidence recurring series | Zero-config "grandmother" UX — nothing to triage in the ideal case | Always leave detections as `SUGGESTED` for manual review |
| Safety net: activity feed + per-item undo + price alerts | Silent ≠ unexplained; every silent action is reversible and surfaced | Trust the math with no recourse |
| Recurring identity = `merchant_label` → `counterparty` → `merchants::normalize(description)` | Stable grouping for enriched rows, while unenriched imports/manual rows with only a `description` still detect and merge cleanly without grouping opaque dated rows | Group only on `merchant_label`/`counterparty` (drops unenriched rows) or on raw bank strings (drifts on dates/references) |
| Runtime status (`LATE`/`DUE_SOON`/`STALE`) computed in the DTO | `recurring_status` is an append-only PG enum; transient states aren't persisted; `STALE` auto-reactivates without a DB write | Store every transient state as an enum value |
| Opt-in logos via a **server-side proxy** (off by default) | Enabling logos never leaks the member's IP or the list of brands they spend at to a third party on every render; lets us cache, gate, and rate-limit centrally | Browser `<img>` straight to a logo CDN |
| **DuckDuckGo** keyless icon service behind `MerchantLogoPort` | No API key or quota to manage in a self-hosted app; privacy-aligned; swappable in a single adapter | Google s2 favicons (routes every brand through Google), Clearbit / Brandfetch (API key + commercial terms) |

## Gotchas / Pitfalls

- **Budgets are in euros.** A transaction in another currency (SimpleFIN, a manual or imported row) is converted with the current EUR rate before any envelope, cashflow, flow, spending, allocation or recurring-detection total (`budget::repo::amounts_in_eur`, and per-currency SQL sums for envelopes). Without a rate the amount stays unconverted and is logged, like every other ledger total.
- **Lazy seeding writes from a read path — the read method must be writable.**
  `CategoryService.findAll`/`ensureSeeded` and `BudgetSettingsService.get` create default rows on
  first access. The services are `@Transactional(readOnly = true)` at class level, and the seed
  runs via an *internal* call Spring's proxy **cannot intercept**, so it inherits the caller's
  transaction. The read methods are annotated `@Transactional` (read-write) on purpose, and seed
  helpers use `Propagation.REQUIRES_NEW` so external callers in a read-only transaction still get a
  writable one. `CategorizationService.loadContext`/`categoriesBySlug` are `@Transactional` for the
  same reason (they may trigger `ensureSeeded`). Drop an annotation and the first load 500s with
  Postgres `25006 cannot execute INSERT in a read-only transaction`. **H2 (the test profile)
  ignores read-only transactions and hides this — only the Dockerized Postgres stack surfaces it.**
- **The brand KB is read-only at match time** but `recategorizeUncategorized` *writes* — it must
  run in a writable transaction (same Postgres-only failure mode as above).
- **Sub-category totals never double-count because aggregation is leaf-only.** `spendingByCategory`
  returns one row per leaf (annotated with its parent) and the client groups; only single-anchored
  subtree ops — the parent drill (`category_id IN (parent + children)`) and a parent envelope's
  rollup — ever sum a subtree, and `assertNoEnvelopeOverlap` stops a parent *and* its child both
  holding an envelope. Add any new "spending by parent" query the same way (anchored on one node) or
  totals will drift. The tree is **two levels only** (`CategoryService` rejects grandchildren), and a
  transaction always lands on a **leaf** — never a parent.
- **`categoryRef != null` is the only thing protecting a user's choice.** Every categorization path
  goes through `apply`/`autoCategorize`, which short-circuits on an existing category. Don't add a
  path that assigns a category without that guard.
- **KB matching keys are pre-normalized.** Alias patterns in `merchant_alias` are stored
  lower-cased and accent/apostrophe-free; they are matched against `MerchantNormalizer.matchKey`,
  *not* the raw bank string or the display label. PHRASE aliases are tried before WORD so a
  sub-brand (`uber eats`) outranks its parent (`uber`).
- **A credit in an `EXPENSE` category is a refund, not income.** `Movement::spent` (`budget/repo.rs`)
  decides the side of a row and `Sides` (`budget/flow.rs`) nets refunds per leaf category, for
  Cashflow, the flow and the spending breakdown alike. What refunds exceed the category's spending
  by moves to income under that category, so no band is ever negative and `income - expense` stays
  the sum of the rows. Uncategorized rows still split by sign. Totals net over the whole period and
  each `series` bucket over its own cycle: a refund booked a cycle after its purchase makes the
  buckets add up to more than the totals on both sides, with the same net.
- **Transfers are excluded** from cashflow/flow/envelopes but **feed allocation** — a transfer is a
  move between your own accounts, not spending.
- **Allocation stock uses the same EUR valuation as the dashboard (`liveBalanceEur`)**: FX, ticker
  price, live holdings. A sub-account (`parentAccountId != null`: Revolut pocket or money-box) is
  already inside its parent wallet's balance, so it is counted in its own class and the same amount
  is taken out of the parent's, never more than is left of the parent (a sub-account's stored
  balance can be older than its wallet's); a sub-account whose parent is not listed is skipped, as
  on the dashboard. A sub-account in its parent's own class stays in the wallet, a negative one
  moves nothing, and a skipped account is never valued, so its failing lookup cannot break the
  view. Summing `currentBalance` directly mixed currencies, coin quantities and stale holding
  totals.
- The cycle is **not** the calendar month; `cycleStartDay` 28 clamps to a short month's last day.
- Recurring detection needs **≥3 regular occurrences** with a stable amount; auto-confirm
  additionally requires a **FIXED** amount class and **confidence ≥ 0.80**. Identity resolves
  `merchant_label` → `counterparty` → `merchants::normalize(None, Some(&tx.description))`,
  deduped case-insensitively per member via `(member_id, lower(label))`.
- **`IGNORED` is durable on purpose.** Re-detection (`upsert`) skips `IGNORED` series so a user's
  rejection — including an undone auto-confirm — is never silently re-confirmed on the next sync.
- **`STALE` is computed, not stored; it auto-heals.** A CONFIRMED series whose `nextDueDate` is ≥
  `STALE_MISSED_PERIODS` (2) cadence steps in the past is shown STALE and omitted from `upcoming()`.
  It reverts to a normal status on the next detection run — no DB write required. STALE takes
  precedence over LATE so a long-lapsed series is not misleadingly flagged as merely late.
- **Activity-feed recency keys on domain `LocalDate`s, not audit `Instant`s.** `AuditableEntity`
  exposes `createdAt`/`updatedAt` as read-only (no setters, populated only by the JPA auditing
  listener), so they can't be set in pure-Mockito unit tests. The feed therefore keys recency on
  `lastSeenDate` / `priceChangedAt` (settable domain fields) — keep it that way or the service tests
  can't construct fixtures.
- **`undo` is context-aware *and* idempotent.** It branches on series state (price change →
  acknowledge; silent auto-confirm → reject), not on a client-supplied action, so a double-tap or a
  stale client can't drive it into a wrong state.
- **The logo opt-in is gated in the *controller*, not `MerchantLogoService`.** The cache is keyed by
  **global brand id** and is identical for every member who has logos on, so the per-member
  `logoFetchEnabled` check lives in `MerchantController` (→ 404 when off). Don't push the gate into
  the service, or you'll either serve the shared cache to opted-out members or fragment it per member.
  A disabled feature returns **404, not 403**, on purpose — indistinguishable from "this brand has no
  logo", so `MerchantAvatar` falls back to its monogram with no special-casing.
- **Logo *misses* are cached too (1 h TTL; hits 24 h).** Adding a `logo_domain` to a brand — or
  recovery from a flaky upstream — won't surface until the miss entry expires or `clearCache()` runs.
  Deliberate (no re-fetch storm on a page full of avatars), but it will surprise you in manual testing.
- **The logo `logoDomain` is never user input.** It is read from the seeded `merchant_brand` table
  via the in-memory KB, which is what makes the proxy SSRF-safe. If you ever let a caller pass a
  domain, you reintroduce the SSRF surface the design specifically avoids — add an allowlist instead.

## Tests

- `MerchantNormalizerTest` — pure, real-world cases (`PAYPAL *SPOTIFY`, `CB CARREFOUR … PARIS`, …)
- `MerchantKnowledgeBaseTest` — PHRASE-before-WORD precedence, word-boundary matching, reload
- `CategorizationServiceTest` — brand fallback **after** USER/AUTO, `categoryRef` guard never
  overridden, `merchant_label` always stamped
- `CashflowFlowServiceTest` — hierarchy, conservation invariant, `TRANSFER` exclusion, UNSPENT /
  SHORTFALL / per-account net SAVINGS sinks and WITHDRAWAL sources, TRANSFER_IN/OUT for unlinked accounts
  (out-and-back and Livret A → PEA covered), **leaf rows
  annotated with their parent**, and **parent-drill child rollup** (incl. a child with zero spend)
- `CategoryServiceTest` — tree invariants: parent attach/reparent, same-`kind` rule, two-level cap
  (no grandchildren), archive/un-archive cascading to children
- `RecurringDetectionServiceTest` (rewritten for v2) — stable identity, confidence math at the
  auto-confirm threshold, FIXED/VARIABLE classification, price-step detection, `IGNORED` never
  resurrected, `recurring_series_id` populated
- `RecurringSeriesServiceTest` — runtime status relative to "today" (incl. `STALE` at ≥2 missed
  periods, STALE precedence over LATE, excluded from `upcoming()`), activity feed (newest-first,
  price-change preferred, stale/user-confirmed excluded), context-aware undo
- `BudgetCycleTest`, `BudgetServiceTest` (incl. **parent-envelope subtree rollup** + the
  **overlap guard** rejecting a parent/child both budgeted), `CashflowServiceTest`,
  `AllocationServiceTest`, `SyncService` ingestion tests
- `MerchantLogoServiceTest` — per-brand TTL cache, hits/misses cached separately, opt-in gate lives
  in the controller (not the service), graceful empty on a failing provider
- Frontend: `flow-utils.test.ts`, `MerchantAvatar.test.tsx`, `features/budget` hooks via
  `make test-frontend`
- **`BudgetSeedWriteOnReadPostgresTest`** — the one Testcontainers integration test (real Postgres
  16, self-skips without Docker): seeding/recategorizing from a read-only caller must escape via
  `REQUIRES_NEW`, a write-on-read trap H2 masks but Postgres rejects with SQLSTATE `25006`. See
  [`docs/conventions/testing.md`](../conventions/testing.md).

## Links

- Related ADRs: [merchant-kb-and-budget-ia](../decisions/2026-06-09-merchant-kb-and-budget-ia.md)
  (1.1.0 redesign), [budget-cycle-and-categorization](../decisions/2026-06-02-budget-cycle-and-categorization.md)
  (original foundation)
- Updated: [bank-sync](./bank-sync.md) (transaction ingestion now included)
- American Express card payments appear as one-off upcoming charges when an amount and due date are available; see [amex-sidecar](./amex-sidecar.md).
