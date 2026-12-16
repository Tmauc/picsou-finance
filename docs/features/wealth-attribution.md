# Feature: Net worth attribution and FIRE simulator

> Last updated: 2026-12-16

## Context

The net worth chart shows that the wealth moved, not why: money set aside, loan principal paid, or
markets. And the projection tab knew neither the real spending nor the loans that end one day.
Analysis → Change & FIRE answers both, for the member or for the household.

## How it works

`GET /api/wealth/attribution?period=1m|3m|6m|1y|ytd|all&scope=me|household` (`budget/attribution.rs`,
`1y` and `me` by default). It sits in the budget module because it reads the budget's average spending.

### Perimeter

Every account the member can read that is displayed, in the net worth and no pocket of another one.
`me` weighs each by `account_ownership.share_percent`; `household` counts them at 100%, as the budget
does. An account another member only shares as a balance stays out. `joint` is refused (400).

### The bridge

- `startNetWorth` is the last snapshot on or before the start, at its close; `ytd` starts on 31
  December, `all` on the oldest snapshot. `endNetWorth` is the live valuation the dashboard uses.
- `mortgagePrincipalPaid`: what each loan, property or not, owed less what it owes. A loan with a
  schedule reads it at both ends, another one its snapshots.
- `financialSavings`: the change in what was put in. That is the cost basis for investments, the
  balance for cash accounts, the purchase cost of a property bought during the period. What was
  borrowed during the period is taken off, so buying on credit is no saving.
- `marketAndPropertyEffect` is the rest: prices, revaluations and purchase fees. Loan interest left an
  account, so it lowers the savings. Each published part is rounded to the cent *before* this subtraction,
  so the three add up to `totalDelta` exactly.
- An account first recorded during the period starts from its first record, not from zero: connecting a
  bank is no saving. It starts from zero only when its own date (`opened_at`, the purchase date, the
  loan's start) says it began then. `partialAccounts` counts the first case.
- An account closed during the period gives back what it last held.

### Figures of today

- `realEstateNetEquity`: properties less the loans linked to them. `liquidNetWorth` is the rest, SCPI
  included, so a loan linked to no property lowers it. The page says so when there is one.
- `cashReserve`: current and savings accounts. `emergencyFundMonths` divides it by `monthlyBurnRate`,
  the average spending of the last 12 complete pay cycles at most (`trailingMonths` says how many),
  accounts outside the net worth included. Absent without any spending.
- `activeLoans`: what is left, the payment and the remaining months, weighed by the share.
- `taxBuckets`: `CTO` at 31.4% (securities, crypto, precious metals, SCPI, crowdfunding), `PEA_AV` at
  18.6% (PEA, life insurance, PER, employee savings), `TAX_FREE` for the rest. The rate applies to the
  accounts in gain only. `TAX_FREE` is the net worth less the two others, so the three add up to it.

### Simulator

`simulateFire()` in `frontend/src/pages/analysis/fire.ts` is a pure function; nothing is stored.

1. Lasting spending is the yearly spending less the payments of every loan that has an end.
2. The capital needed is that spending over the withdrawal rate, plus the payments still due that month
   on loans linked to a property. The balance of another loan already lowers the capital.
3. Each month the capital earns the return, then receives the savings plus the payments of the loans
   already repaid. The first month that covers the need is the answer, "not with these figures" past 60
   years.
4. A stated target replaces step 2. The net view takes the latent tax off today's capital.

## Technical choices

| Choice | Why | Rejected alternative |
|---|---|---|
| The market effect is the remainder | Exact by construction, whatever the sources miss | Summing price moves, which never closes |
| Return above inflation | Every amount reads in today's euros | A nominal return and an inflation setting |
| A bridge scaled on the levels reached | A month's savings would be invisible next to the wealth | Bars from zero |

## Gotchas / Pitfalls

- A realised gain withdrawn from an investment account counts as savings: the snapshots keep the cost
  basis, not the cause of its change.
- Loan payments are assumed to be booked as expenses. Filed under a transfer, they are not in the
  spending, and the simulator would take them off a second time.
- Both ends of a scheduled loan convert at today's rate: a foreign currency loan shows no currency effect.
- The two tax rates are constants, the French ones of 2026 (12.8% of income tax and 18.6% of social
  levies), orders of magnitude and not a tax return. `PEA_AV` has one rate for all its accounts, while
  life insurance is reported to stay at 17.2%: its latent tax is then slightly overstated. The simulator
  shows the rates beside the toggle and details them in a tooltip.

## Tests

- `backend-rs/tests/integration/wealth/attribution.rs`: the identity to the cent, shares, household,
  isolation of a second member, excluded and archived accounts, accounts opened or closed on the way.
- Unit tests in `attribution.rs`: a purchase on credit, a closed account, loans.
- `frontend/src/pages/analysis/fire.test.ts` and `AttributionSection.test.tsx`.

## Links

- Related: [budget](./budget.md), [ownership shares](./account-ownership-shares.md),
  [wealth simulations](./wealth-simulations.md), [loans](./loans.md)
