/// Migration seed entrypoints (#332 / #333).
///
/// These functions are only callable during the pre-activation window — the
/// period between `initialize()` and the first call to `lock_seeding()`. They
/// let an admin populate a freshly-deployed contract with state migrated from a
/// decommissioned deployment, as described in `docs/MIGRATION.md`.
///
/// All seed functions are:
///   - Admin-only (`auth_admin`).
///   - Rejected with `Paused` while the contract is paused (#805).
///   - Gated behind the `MigrationSeedingLocked` flag; rejected once
///     `lock_seeding()` has been called.
///   - Idempotent per key: re-seeding the same address/id overwrites, so a
///     bad batch can be corrected by re-sending it before `lock_seeding`.
use soroban_sdk::{symbol_short, Env, Vec};

use crate::error::Error;
use crate::storage::{self};
use crate::types::{
    Loan, LoanStatus, Member, MemberStatus, SeedDocEntry, SeedNameEntry, SeedStakeEntry,
    SeedYieldEntry,
};
use crate::util;

fn require_seeding_open(env: &Env) -> Result<(), Error> {
    util::require_not_paused(env)?;
    if storage::is_seeding_locked(env) {
        Err(Error::SeedingLocked)
    } else {
        Ok(())
    }
}

/// Seeds member records. Maintains the address list and aggregate counters
/// (`TotalMembers`, `ActiveMembers`, `ActiveContributions`) correctly for
/// idempotent batches: if the member is already in the list its previous
/// contribution is subtracted before the new record is written.
#[allow(deprecated)]
pub fn seed_members(
    env: &Env,
    caller: soroban_sdk::Address,
    members: Vec<Member>,
) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    require_seeding_open(env)?;
    storage::extend_instance(env);

    let mut member_list = storage::get_members(env);
    let mut total = storage::get_total_members(env);
    let mut active = storage::get_active_members(env);
    let mut active_contributions = storage::get_active_contributions(env);

    for m in members.iter() {
        let already = storage::get_member(env, &m.address);

        // Undo counters for the existing record before overwriting.
        if let Some(ref prev) = already {
            if prev.status == MemberStatus::ActiveMember {
                active = active.saturating_sub(1);
                active_contributions =
                    active_contributions.saturating_sub(prev.contribution.max(0));
            }
            total = total.saturating_sub(1);
        } else {
            // New address — add to the list.
            member_list.push_back(m.address.clone());
        }

        // Apply counters for the incoming record.
        total += 1;
        if m.status == MemberStatus::ActiveMember {
            active += 1;
            active_contributions += m.contribution.max(0);
        }

        storage::set_member(env, &m);
    }

    storage::set_members(env, &member_list);
    storage::set_total_members(env, total);
    storage::set_active_members(env, active);
    storage::set_active_contributions(env, active_contributions);

    Ok(())
}

/// Seeds per-member stakes and keeps `TotalStaked` equal to their sum,
/// subtracting a re-seeded member's previous stake first. Rejects the whole
/// batch with `InvalidAmount` if any amount is negative, so a member's stake
/// and the aggregate can never disagree (#720).
#[allow(deprecated)]
pub fn seed_stakes(
    env: &Env,
    caller: soroban_sdk::Address,
    stakes: Vec<SeedStakeEntry>,
) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    require_seeding_open(env)?;
    storage::extend_instance(env);

    // A stake can never be negative on any other path, so a negative seed
    // amount is a bad payload: reject the whole batch before writing (#720).
    if stakes.iter().any(|entry| entry.amount < 0) {
        return Err(Error::InvalidAmount);
    }

    let mut total_staked = storage::get_total_staked(env);
    for entry in stakes.iter() {
        let prev = storage::get_stake(env, &entry.address);
        total_staked = total_staked.saturating_sub(prev) + entry.amount;
        storage::set_stake(env, &entry.address, entry.amount);
        // Write the StakeTime entry to enforce cooldown period on unstaking (#609).
        env.storage().persistent().set(
            &crate::storage::DataKey::StakeTime(entry.address.clone()),
            &entry.last_stake,
        );
    }
    storage::set_total_staked(env, total_staked);

    // Indexers can't see who changed stakes, or by how much, without replaying storage (#792).
    let batch_total: i128 = stakes.iter().map(|entry| entry.amount).sum();
    env.events()
        .publish((symbol_short!("stk_seed"), caller), batch_total);

    Ok(())
}

/// Seeds pending base-token yield. Stores `accumulator - amount` as the
/// member's yield snapshot, so `get_pending_yield`'s formula
/// `(accumulator - snapshot).max(0)` returns exactly `amount` right after
/// seeding, whatever the accumulator holds. Interest paid on the new
/// contract before seeding (a nonzero accumulator) therefore neither adds to
/// nor erases the seeded amount (#722). Negative amounts seed 0.
pub fn seed_pending_yield(
    env: &Env,
    caller: soroban_sdk::Address,
    yields: Vec<SeedYieldEntry>,
) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    require_seeding_open(env)?;
    storage::extend_instance(env);

    let base_asset = storage::get_token(env)?;
    let accumulator = storage::get_yield_accumulator(env, &base_asset);
    for entry in yields.iter() {
        let snapshot = accumulator
            .checked_sub(entry.amount.max(0))
            .ok_or(Error::ArithmeticOverflow)?;
        storage::set_yield_snapshot(env, &entry.address, &base_asset, snapshot);
    }

    Ok(())
}

/// Seeds loan records. Advances `NextProposalId` past every seeded loan id so
/// fresh proposals never collide with seeded ones.
///
/// Every `Active` loan's borrower must already be seeded (via `seed_members`)
/// with `has_active_loan == true`; otherwise the whole batch is rejected with
/// `SeedLoanMemberMismatch` so invariant L2 can't be broken from the first
/// block (#455). Seed members before loans.
pub fn seed_loans(env: &Env, caller: soroban_sdk::Address, loans: Vec<Loan>) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    require_seeding_open(env)?;
    storage::extend_instance(env);

    for loan in loans.iter() {
        if loan.status == LoanStatus::Active {
            match storage::get_member(env, &loan.borrower) {
                Some(m) if m.has_active_loan => {}
                _ => return Err(Error::SeedLoanMemberMismatch),
            }
        }
        // Keep the per-asset outstanding principal (#288) in step. Re-seeding
        // an id replaces what it contributed before rather than adding to it.
        let before = storage::get_loan(env, loan.id)
            .map(|prev| crate::loans::principal_outstanding(&prev))
            .unwrap_or(0);
        storage::set_loan(env, &loan);
        storage::adjust_outstanding_principal(
            env,
            &storage::get_loan_asset(env, loan.id)?,
            crate::loans::principal_outstanding(&loan) - before,
        );
        // Ensure the next-id counter won't reuse this id.
        storage::set_next_proposal_id_at_least(env, loan.id + 1);
    }

    Ok(())
}

pub fn seed_names(
    env: &Env,
    caller: soroban_sdk::Address,
    names: Vec<SeedNameEntry>,
) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    require_seeding_open(env)?;
    storage::extend_instance(env);

    for entry in names.iter() {
        // Maintain the 1:1 name invariant: if this owner already has a
        // different name recorded, remove the stale `Name(old)` entry so
        // `resolve_name` can't return the old name after the correction,
        // matching the release logic in `registry::register_name` (#712).
        if let Some(old) = storage::get_name_of(env, &entry.owner) {
            if old != entry.name {
                env.storage()
                    .persistent()
                    .remove(&crate::storage::DataKey::Name(old.clone()));
                env.events()
                    .publish((crate::events::NAME_REL,), (old, entry.owner.clone()));
            }
        }
        storage::set_name(env, &entry.name, &entry.owner);
    }

    Ok(())
}

pub fn seed_docs(
    env: &Env,
    caller: soroban_sdk::Address,
    docs: Vec<SeedDocEntry>,
) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    require_seeding_open(env)?;
    storage::extend_instance(env);

    for entry in docs.iter() {
        storage::set_doc(env, entry.kind, entry.proposal_id, &entry.content_hash);
        match entry.kind {
            crate::storage::ProposalKind::Loan => {
                storage::set_next_proposal_id_at_least(env, entry.proposal_id + 1);
                if storage::get_loan_proposal(env, entry.proposal_id).is_none()
                    && storage::get_loan(env, entry.proposal_id).is_none()
                {
                    storage::record_migration_doc_id(env, entry.kind, entry.proposal_id);
                }
            }
            crate::storage::ProposalKind::Treasury => {
                storage::set_next_treasury_id_at_least(env, entry.proposal_id + 1);
                if storage::get_treasury_proposal(env, entry.proposal_id).is_none() {
                    storage::record_migration_doc_id(env, entry.kind, entry.proposal_id);
                }
            }
            // `attach_document` never stores one, so a seed can't carry one.
            crate::storage::ProposalKind::LoanExtension => return Err(Error::InvalidProposal),
        }
    }

    Ok(())
}

/// Irreversibly closes the seeding window. All seed_* functions become no-ops
/// after this. Call only once independent verification (procedure step 8 in
/// `docs/MIGRATION.md`) is complete.
pub fn lock_seeding(env: &Env, caller: soroban_sdk::Address) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    util::require_not_paused(env)?;
    if storage::is_seeding_locked(env) {
        return Err(Error::SeedingAlreadyLocked);
    }

    // A document advances its proposal-family id counter. Before closing the
    // seeding window, ensure every such reservation belongs to a real record;
    // otherwise the id would be skipped forever with only an orphaned doc.
    for id in storage::get_migration_doc_ids(env, crate::storage::ProposalKind::Loan) {
        if storage::get_loan_proposal(env, id).is_none() && storage::get_loan(env, id).is_none() {
            return Err(Error::InvalidProposal);
        }
    }
    for id in storage::get_migration_doc_ids(env, crate::storage::ProposalKind::Treasury) {
        if storage::get_treasury_proposal(env, id).is_none() {
            return Err(Error::InvalidProposal);
        }
    }

    storage::extend_instance(env);
    storage::lock_seeding(env)?;
    Ok(())
}

/// Public helper verifying that seeding is still open before executing any
/// migration seed call; returns `Error::SeedingLocked` once `lock_seeding` has
/// been called (#768).
pub fn ensure_seeding_open(env: &Env) -> Result<(), Error> {
    require_seeding_open(env)
}
