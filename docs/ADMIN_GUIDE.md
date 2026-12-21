# Admin Guide

This guide covers every admin-facing entrypoint in the DAO contract: who may
call it, what it changes, what events it emits, and which errors it can return.
For the meaning of each loan parameter, see
[LOAN_POLICY_GUIDE.md](./LOAN_POLICY_GUIDE.md). For emergency response, see
[INCIDENT_RUNBOOK.md](./INCIDENT_RUNBOOK.md). For the full migration procedure
that uses the `seed_*` and `lock_seeding` entrypoints, see
[MIGRATION.md](./MIGRATION.md).

---

## Roles

| Role | How it is granted | What it can do |
|---|---|---|
| **Admin** | `initialize` (initial set) or `add_admin` | Every admin entrypoint below, plus `pause`. |
| **Pauser** | `set_pauser` (one address at a time) | `pause` only. Cannot unpause, change policy, or manage admins. |
| **Member** | `register_member` | No admin powers. |

Every admin entrypoint calls `require_auth` on the caller and then checks the
admin list. A non-admin receives `NotAdmin` (error 11). `pause` is the only
entrypoint that also accepts a pauser.

Admin changes take effect immediately. Policy changes do not; they go through a
48-hour timelock (see [Policy updates](#policy-updates-timelocked)).

---

## Entrypoint reference

### `initialize(admins, consensus_threshold, membership_fee, token, policy)`

**Who:** anyone, once. **Effect:** sets the admin list, consensus threshold,
membership fee, DAO token, and loan policy; starts the contract unpaused with
zero members.

**Validation**

- `admins` must be non-empty and contain no duplicates.
- `consensus_threshold` must be in `1..=10_000` basis points.
- `membership_fee` must be greater than zero.
- `policy` must pass the policy checks listed under [`set_loan_policy`](#set_loan_policycaller-policy).
- `token` must answer a read-only `balance` call. A wrong address is rejected
  here rather than failing on the first transfer.

**Event:** `init` with `(admins, consensus_threshold, membership_fee, token)`.

**Errors:** `AlreadyInitialized`, `InvalidThreshold`, `InvalidAmount`,
`NotAuthorized` (no admins), `AlreadyAdmin` (duplicate admin), `InvalidLoanPolicy`,
`InvalidToken`.

---

### `add_admin(caller, admin)`

**Who:** admin. **Effect:** appends `admin` to the admin list.

**Event:** `admin_add` with `admin`.

**Errors:** `NotAdmin`, `AlreadyAdmin`.

---

### `remove_admin(caller, admin)`

**Who:** admin. **Effect:** removes every entry matching `admin`.

The last admin can never be removed. This keeps the DAO from being left with no
one able to pause, unpause, or change policy.

**Event:** `admin_rem` with `admin`.

**Errors:** `NotAdmin` (caller), `CannotRemoveLastAdmin`, `NotAdmin` (target not in the list).

> Removing an admin does not remove any pending policy update they proposed.
> Anyone still in the admin list can execute or cancel it.

---

### `set_pauser(caller, pauser)`

**Who:** admin. **Effect:** sets the single pauser address, replacing any
previous one. The pauser can call `pause` but nothing else admin-only.

**Event:** `pset` with `pauser`.

**Errors:** `NotAdmin`. Also returns `AlreadyPauser` when the address is already
the pauser.

Use this to give an on-call responder the ability to stop the contract without
granting them governance power.

---

### `revoke_pauser(caller)`

**Who:** admin. **Effect:** clears the pauser.

**Event:** `prev` with the caller's address.

**Errors:** `NotAdmin`. Also returns `NotPauser` when no pauser is set.

---

### `set_consensus_threshold(caller, threshold)`

**Who:** admin. **Effect:** sets the member-voting consensus threshold, in
basis points (for example `5_100` = 51%).

**Validation:** `threshold` must be in `1..=10_000`.

**Event:** `threshold` with `threshold`.

**Errors:** `NotAdmin`, `InvalidThreshold`.

---

### Policy updates (timelocked)

Loan policy changes are two steps: propose, then execute after a delay. The
delay is `TIMELOCK_DURATION` = 48 hours (`48 * 60 * 60` seconds). It gives
members time to see a pending change and object before it takes effect.

#### `set_loan_policy(caller, policy)`

**Who:** admin. **Effect:** this is an alias for `propose_policy_update`. It
does **not** change the live policy. It stores a pending update whose
`execution_time` is `now + 48h`, replacing any earlier pending update.

**Validation** (checked at proposal time, and again by `initialize`):

- `membership_contribution` > 0
- `max_loan_duration` in `1..=365 days`
- `min_interest_rate` ≤ `max_interest_rate` ≤ 10_000
- `max_loan_to_treasury_ratio` in `1..=10_000`
- `default_penalty_bps` ≤ 10_000
- `editing_period` and `voting_period` in `1..=30 days`
- `min_membership_duration`, `cooldown_period`, `default_grace_period` ≤ 30 days
- `treasury_threshold` in `1..=10_000`
- `quorum_bps` ≤ 10_000 (`0` means "use `consensus_threshold`")

**Event:** `pol_prop` with `(caller, execution_time)`.

**Errors:** `NotAdmin`, `InvalidLoanPolicy`.

#### `propose_policy_update(caller, policy)`

Same as `set_loan_policy`. Use whichever name your tooling expects.

#### `execute_policy_update(caller)`

**Who:** admin. **Effect:** once `now >= execution_time`, copies the pending
policy into the live policy and clears the pending slot. Anyone in the admin
list can execute it, not only the proposer.

**Event:** `policy` (no payload).

**Errors:** `NotAdmin`, `NoPendingPolicy`, `TimelockNotExpired`.

#### `cancel_policy_update(caller)`

**Who:** admin. **Effect:** discards the pending update. The live policy is
unchanged.

**Event:** `pol_canc` with `caller`.

**Errors:** `NotAdmin`, `NoPendingPolicy`.

#### `get_pending_policy_update()` (view)

Returns the pending update, including `proposed_at` and `execution_time`, or
`None`. Check this before and after a proposal to confirm what members will see.

**Operational note:** the timelock applies per proposal. A second
`set_loan_policy` call replaces the first and restarts the 48-hour clock.

---

### `pause(caller)`

**Who:** admin **or** pauser. **Effect:** sets the global paused flag. While
paused, state-changing entrypoints are blocked. Loan repayments stay available,
so borrowers are not pushed into default by an emergency stop.

The caller must authorize the call directly (`require_auth`).

**Event:** `paused` (no payload).

**Errors:** `NotAdmin` (caller is neither admin nor pauser), `Paused` (already paused).

> `mark_loan_defaulted` is blocked while paused. A loan can pass its grace
> period during a pause and become markable immediately after `unpause`. See
> [INCIDENT_RUNBOOK.md](./INCIDENT_RUNBOOK.md).

---

### `unpause(caller)`

**Who:** admin only. A pauser cannot unpause. **Effect:** clears the paused flag.

**Event:** `unpaused` (no payload).

**Errors:** `NotAdmin`, `NotPaused`.

---

### Migration seeding

These entrypoints populate a freshly deployed contract during the one-time
pre-activation window between `initialize` and `lock_seeding`. Every `seed_*`
call is admin-only (`auth_admin`), rejected once `lock_seeding` has run, and
idempotent per key so a bad chunk can be overwritten before locking. For the
full migration procedure, ordering rules, and verification requirements, see
[MIGRATION.md](./MIGRATION.md).

#### `seed_members(caller, members)`

**Who:** admin (only before `lock_seeding`). **Effect:** writes each `Member`
record and updates the member address list and aggregate counters
(`TotalMembers`, `ActiveMembers`, `ActiveContributions`). Re-seeding an existing
address subtracts its previous counts/contribution before applying the new
record.

**Validation:** caller must be an admin and seeding must still be open.

**Event:** none.

**Errors:** `NotAdmin`, `SeedingLocked`.

#### `seed_stakes(caller, stakes)`

**Who:** admin (only before `lock_seeding`). **Effect:** writes each member's
stake amount and `StakeTime` (`last_stake`) entry, keeping `TotalStaked` equal
to their sum (subtracting a re-seeded member's previous stake first).

**Validation:** caller must be an admin, seeding must still be open, and no
entry in `stakes` may have a negative `amount` (the entire batch is rejected
before any write).

**Event:** none.

**Errors:** `NotAdmin`, `SeedingLocked`, `InvalidAmount`.

#### `seed_pending_yield(caller, yields)`

**Who:** admin (only before `lock_seeding`). **Effect:** writes each member's
base-token yield snapshot as `accumulator - amount.max(0)` so
`get_pending_yield` returns the seeded `amount` immediately regardless of the
current accumulator value. Negative amounts seed `0`.

**Validation:** caller must be an admin, seeding must still be open, and
`accumulator - amount.max(0)` must not overflow `i128`.

**Event:** none.

**Errors:** `NotAdmin`, `SeedingLocked`, `ArithmeticOverflow`.

#### `seed_loans(caller, loans)`

**Who:** admin (only before `lock_seeding`). **Effect:** writes each `Loan`
record, adjusts per-asset outstanding principal relative to any previously
seeded loan with the same id, and advances `NextProposalId` past `loan.id` so
future proposals do not collide.

**Validation:** caller must be an admin and seeding must still be open. For
every loan with status `Active`, the borrower must already be seeded with
`has_active_loan == true`; otherwise the whole batch is rejected.

**Event:** none.

**Errors:** `NotAdmin`, `SeedingLocked`, `SeedLoanMemberMismatch`.

#### `seed_names(caller, names)`

**Who:** admin (only before `lock_seeding`). **Effect:** writes each
`(name, owner)` entry into the name registry. Re-seeding an owner with a
different name releases that owner's previous name.

**Validation:** caller must be an admin and seeding must still be open.

**Event:** `name_rel (old_name, owner)` when a previously-seeded name is
released; no event is emitted for an initial or same-name seed.

**Errors:** `NotAdmin`, `SeedingLocked`.

#### `seed_docs(caller, docs)`

**Who:** admin (only before `lock_seeding`). **Effect:** stores each proposal
document hash for `(kind, proposal_id)`, advances `NextProposalId` (for `Loan`)
or `NextTreasuryId` (for `Treasury`) past `proposal_id`, and records any
not-yet-present id so `lock_seeding` can verify no orphaned document remains.

**Validation:** caller must be an admin, seeding must still be open, and `kind`
must be `Loan` or `Treasury` (`LoanExtension` is rejected).

**Event:** none.

**Errors:** `NotAdmin`, `SeedingLocked`, `InvalidProposal`.

#### `lock_seeding(caller)`

**Who:** admin. **Effect:** **irreversibly** sets the `MigrationSeedingLocked`
flag, permanently closing the seeding window so all `seed_*` entrypoints reject
subsequent calls. There is no unlock entrypoint. Call this only after the
independent verification step in [MIGRATION.md](./MIGRATION.md) is complete.

**Validation:** caller must be an admin, seeding must not already be locked,
and every document id recorded by `seed_docs` must correspond to an existing
loan/loan-proposal (for `Loan`) or treasury-proposal (for `Treasury`) record.

**Event:** none.

**Errors:** `NotAdmin`, `SeedingAlreadyLocked`, `InvalidProposal`.

#### `is_seeding_locked()` (view)

**Who:** anyone (read-only). **Effect:** returns whether `lock_seeding` has been
called (`false` while the seeding window is open, `true` once it is permanently
closed).

**Validation:** none.

**Event:** none.

**Errors:** none.

---

## Quick reference

| Entrypoint | Caller | Immediate? | Event |
|---|---|---|---|
| `initialize` | anyone (once) | Yes | `init` |
| `add_admin` | admin | Yes | `admin_add` |
| `remove_admin` | admin | Yes | `admin_rem` |
| `set_pauser` | admin | Yes | `pset` |
| `revoke_pauser` | admin | Yes | `prev` |
| `set_consensus_threshold` | admin | Yes | `threshold` |
| `set_loan_policy` / `propose_policy_update` | admin | No (48 h) | `pol_prop` |
| `execute_policy_update` | admin | After timelock | `policy` |
| `cancel_policy_update` | admin | Yes | `pol_canc` |
| `pause` | admin or pauser | Yes | `paused` |
| `unpause` | admin | Yes | `unpaused` |
| `seed_members` | admin (pre-lock) | Yes | none |
| `seed_stakes` | admin (pre-lock) | Yes | none |
| `seed_pending_yield` | admin (pre-lock) | Yes | none |
| `seed_loans` | admin (pre-lock) | Yes | none |
| `seed_names` | admin (pre-lock) | Yes | none |
| `seed_docs` | admin (pre-lock) | Yes | none |
| `lock_seeding` | admin (once, irreversible) | Yes | none |
| `is_seeding_locked` | anyone (view) | Read-only | none |

Event names and payloads are part of the public ABI and must not be renamed.
The indexer depends on them.

---

## Operational checklist

- **Keep at least two admins.** `remove_admin` will refuse to remove the last
  one, but two keeps a single lost key from blocking emergency actions.
- **Give responders the pauser role, not admin.** Pausing is fast to undo only
  by an admin, so keep `unpause` with the admin set.
- **Publish policy changes before proposing.** Share the before and after values
  and the worked numbers from [LOAN_POLICY_GUIDE.md](./LOAN_POLICY_GUIDE.md)
  during the 48-hour window.
- **Check the pending update after every proposal** with
  `get_pending_policy_update`, and cancel and re-propose if the values are wrong.
- **Use `get_admins` and `is_admin`** to confirm the admin set after any change.

---

## Error codes referenced here

| Code | Name | Returned by |
|---|---|---|
| 1 | `AlreadyInitialized` | `initialize` |
| 3 | `InvalidThreshold` | `initialize`, `set_consensus_threshold` |
| 4 | `InvalidAmount` | `initialize`, `seed_stakes` |
| 5 | `InvalidLoanPolicy` | `initialize`, `set_loan_policy` |
| 6 | `Paused` | `pause` |
| 7 | `NotPaused` | `unpause` |
| 10 | `NotAuthorized` | `initialize` (empty admin list) |
| 11 | `NotAdmin` | every admin entrypoint |
| 13 | `AlreadyAdmin` | `initialize`, `add_admin` |
| 15 | `CannotRemoveLastAdmin` | `remove_admin` |
| 75 | `InvalidToken` | `initialize` |
| 76 | `TimelockNotExpired` | `execute_policy_update` |
| 77 | `NoPendingPolicy` | `execute_policy_update`, `cancel_policy_update` |
| 80 | `InvalidProposal` | `seed_docs`, `lock_seeding` |
| 81 | `AlreadyPauser` | `set_pauser` |
| 82 | `NotPauser` | `revoke_pauser` |
| 88 | `SeedingLocked` | every `seed_*` entrypoint |
| 89 | `SeedingAlreadyLocked` | `lock_seeding` |
| 100 | `ArithmeticOverflow` | `seed_pending_yield` |
| 101 | `SeedLoanMemberMismatch` | `seed_loans` |

Codes are from `error.rs`, which is the source of truth. Codes are part of the
public ABI and must never be renumbered.
