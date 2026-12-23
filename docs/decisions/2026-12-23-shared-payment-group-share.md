# ADR: One share per group of linked Tricount entries and transactions

> Date: 2026-12-23
> Status: Accepted

## Context

A payment entered in Tricount as several expenses could explain only one of them.

## Decision

A link stays a plain (entry, transaction) pair, no longer unique per transaction. Everything linked,
directly or not, is weighed as one: share = (transactions - other parts) / transactions, the gap is
transactions less entries, shown once. Only a link made by hand shares a transaction.

## Alternatives Considered

### An amount of the payment allotted to each expense
- **Why rejected**: a figure to type on every link, and nothing in Tricount or the bank to check it against.

## Consequences

- No new data: removing a link and weighing again is enough.
- A release older than V9183 / V9029 refuses to start on a migrated database (unknown migration). Going
  back means removing the migration row and, for SQLite or PostgreSQL alike, restoring the unique
  constraint, which needs that no transaction is shared any more; restoring a backup is simpler.
