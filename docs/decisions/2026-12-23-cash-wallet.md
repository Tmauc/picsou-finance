# ADR: A cash wallet derived by reconciliation

> Date: 2026-12-23
> Status: ✅ Active

## Context

Cash expenses could not be tracked without counting the withdrawal and the expense twice.

## Decision

A manual account marked by its `external_account_id`, whose computed rows are recomputed from their
sources by one idempotent reconciliation.

## Alternatives considered

### A new account type and a table of allocations

- **Pros**: explicit links between a withdrawal and what it paid.
- **Cons**: a migration on both engines and state to keep in step with bank corrections.

### Plain hand-typed operations

- **Pros**: no code.
- **Cons**: a corrected or removed withdrawal, an edited Tricount expense or a second click leave
  wrong or double rows.

## Trade-offs accepted

The wallet's computed rows cannot be edited but for their category and share, and the original
category of a withdrawal is kept in the raw `category` column of its credit.
