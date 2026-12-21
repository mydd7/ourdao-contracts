use soroban_sdk::{token, Address, Env, Vec};

/// Maximum number of admins to keep the admin-list bounded in instance storage (#68).
pub const MAX_ADMINS: u32 = 20;

use crate::error::Error;
use crate::storage::{self, extend_instance};
use crate::types::{LoanPolicy, PendingPolicyUpdate, BASIS_POINTS, MAX_WHITELISTED_TOKENS};
use crate::util;

/// Timelock delay between proposing and executing a policy update (48 hours in seconds).
pub const TIMELOCK_DURATION: u64 = 48 * 60 * 60;

/// Upper bound on the policy's governance and membership windows
/// (`editing_period`, `voting_period`, `min_membership_duration`,
/// `cooldown_period`, `default_grace_period`): 30 days in seconds.
pub const MAX_POLICY_WINDOW: u64 = 30 * 24 * 60 * 60;

/// Upper bound on `max_loan_duration`: 365 days in seconds (#449). A loan term
/// is legitimately longer than a voting window, so it gets its own ceiling
/// rather than `MAX_POLICY_WINDOW`, but one year still keeps a defaulted
/// loan's bad debt from staying open for years before it can be marked.
pub const MAX_LOAN_DURATION: u64 = 365 * 24 * 60 * 60;

/// Shared by `initialize` and `propose_policy_update`, so a policy is valid at
/// genesis exactly when it is valid as an update.
///
/// `quorum_bps == 0` is accepted on both paths: it is the documented sentinel
/// that makes loan votes fall back to the DAO-wide `consensus_threshold`
/// (see `loans::vote_on_loan_proposal_internal`, #450).
fn validate_policy(policy: &LoanPolicy) -> Result<(), Error> {
    if policy.membership_contribution <= 0
        || policy.max_loan_duration == 0
        || policy.max_loan_duration > MAX_LOAN_DURATION
        || policy.min_interest_rate as i128 > BASIS_POINTS
        || policy.max_interest_rate as i128 > BASIS_POINTS
        || policy.min_interest_rate > policy.max_interest_rate
        || policy.max_loan_to_treasury_ratio == 0
        || policy.max_loan_to_treasury_ratio as i128 > BASIS_POINTS
        || policy.default_penalty_bps as i128 > BASIS_POINTS
        || policy.editing_period == 0
        || policy.voting_period == 0
        || policy.editing_period > MAX_POLICY_WINDOW
        || policy.voting_period > MAX_POLICY_WINDOW
        || policy.min_membership_duration > MAX_POLICY_WINDOW
        || policy.cooldown_period > MAX_POLICY_WINDOW
        || policy.default_grace_period > MAX_POLICY_WINDOW
        || policy.treasury_threshold == 0
        || policy.treasury_threshold as i128 > BASIS_POINTS
        || policy.quorum_bps as i128 > BASIS_POINTS
    {
        return Err(Error::InvalidLoanPolicy);
    }
    Ok(())
}

/// Probe `token` with a read-only `balance` call so a wrong address (an
/// account, a non-token contract, or a typo) is rejected at initialization
/// instead of bricking every later transfer. `try_` calls turn a missing
/// contract or missing function into an error rather than a trap.
fn validate_token(env: &Env, token: &Address) -> Result<(), Error> {
    match token::Client::new(env, token).try_balance(&env.current_contract_address()) {
        Ok(Ok(_)) => Ok(()),
        _ => Err(Error::InvalidToken),
    }
}

/// The DAO may not be its own admin or pauser (#806). It never calls its own
/// entrypoints, so it could not use the role, nor co-sign `remove_admin`.
fn require_external_address(env: &Env, address: &Address) -> Result<(), Error> {
    if *address == env.current_contract_address() {
        Err(Error::NotAuthorized)
    } else {
        Ok(())
    }
}

// `env.events().publish` is deprecated in soroban-sdk in favour of
// `#[contractevent]`, but migration changes the wire format and is a
// coordinated, breaking change.  Suppress only in functions that publish events
// so unrelated future deprecations still surface via `cargo clippy -D warnings`.
#[allow(deprecated)]
pub fn initialize(
    env: &Env,
    admins: Vec<Address>,
    consensus_threshold: u32,
    membership_fee: i128,
    token: Address,
    policy: LoanPolicy,
) -> Result<(), Error> {
    if storage::is_initialized(env) {
        return Err(Error::AlreadyInitialized);
    }
    if consensus_threshold == 0 || consensus_threshold as i128 > BASIS_POINTS {
        return Err(Error::InvalidThreshold);
    }
    if membership_fee <= 0 {
        return Err(Error::InvalidAmount);
    }
    if admins.is_empty() {
        return Err(Error::NotAuthorized);
    }
    if admins.len() > MAX_ADMINS {
        return Err(Error::TooManyAdmins);
    }
    // Admins must be unique: `remove_admin` relies on it, and duplicates once
    // let it leave the contract with zero admins (#42). `first_index_of` is a
    // single host call per admin, so this check stays linear. It runs before
    // the auth loop, which would otherwise trap on the second `require_auth`
    // for the same address instead of returning this error.
    for (i, a) in admins.iter().enumerate() {
        if admins.first_index_of(&a) != Some(i as u32) {
            return Err(Error::AlreadyAdmin);
        }
        require_external_address(env, &a)?;
    }
    // Require every initial admin to authorize the initialization, preventing
    // front-running: a stranger cannot supply their own admins vector (#66).
    for a in admins.iter() {
        a.require_auth();
    }
    validate_policy(&policy)?;
    validate_token(env, &token)?;

    storage::set_admins(env, &admins);
    storage::set_threshold(env, consensus_threshold);
    storage::set_membership_fee(env, membership_fee);
    storage::set_token(env, &token);
    storage::set_policy(env, &policy);
    storage::set_paused(env, false);
    storage::set_members(env, &Vec::new(env));
    storage::set_total_members(env, 0);
    storage::set_active_members(env, 0);
    extend_instance(env);

    env.events().publish(
        (crate::events::INIT,),
        (admins, consensus_threshold, membership_fee, token),
    );
    Ok(())
}

#[allow(deprecated)]
pub fn add_admin(env: &Env, caller: Address, admin: Address) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    // #788 — the contract cannot sign as an admin, so it can never act once added.
    if admin == env.current_contract_address() {
        return Err(Error::InvalidRecipient);
    }
    let mut admins = storage::get_admins(env)?;
    if admins.contains(&admin) {
        return Err(Error::AlreadyAdmin);
    }
    if admins.len() >= MAX_ADMINS {
        return Err(Error::TooManyAdmins);
    }
    admins.push_back(admin.clone());
    storage::set_admins(env, &admins);
    extend_instance(env);
    env.events().publish((crate::events::ADMIN_ADD,), admin);
    Ok(())
}

#[allow(deprecated)]
pub fn remove_admin(env: &Env, caller: Address, admin: Address) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    // Require the admin being removed to co-sign their own removal, so a single
    // compromised key cannot silently purge all other admins (#67). A
    // self-removal is already authorized above, and a second `require_auth`
    // for the same address would trap.
    if admin != caller {
        admin.require_auth();
    }
    let mut admins = storage::get_admins(env)?;
    if admins.len() <= 1 {
        return Err(Error::CannotRemoveLastAdmin);
    }
    // `initialize` and `add_admin` reject duplicates, so at most one entry matches.
    let i = admins.first_index_of(&admin).ok_or(Error::NotAdmin)?;
    admins.remove(i);
    storage::set_admins(env, &admins);
    extend_instance(env);
    env.events().publish((crate::events::ADMIN_REM,), admin);
    Ok(())
}

#[allow(deprecated)]
pub fn set_pauser(env: &Env, caller: Address, pauser: Address) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    // #788 — the contract cannot sign as the pauser, so the role would be unusable.
    if pauser == env.current_contract_address() {
        return Err(Error::InvalidRecipient);
    }
    if storage::get_pauser(env).as_ref() == Some(&pauser) {
        return Err(Error::AlreadyPauser);
    }
    let old_pauser = storage::get_pauser(env);
    storage::set_pauser(env, &pauser);
    extend_instance(env);
    env.events()
        .publish((crate::events::PSET,), (old_pauser, pauser));
    Ok(())
}

#[allow(deprecated)]
pub fn revoke_pauser(env: &Env, caller: Address) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    let old_pauser = storage::get_pauser(env).ok_or(Error::NotPauser)?;
    storage::remove_pauser(env);
    extend_instance(env);
    env.events()
        .publish((crate::events::PREV,), (old_pauser, caller));
    Ok(())
}

#[allow(deprecated)]
pub fn set_consensus_threshold(env: &Env, caller: Address, threshold: u32) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    if threshold == 0 || threshold as i128 > BASIS_POINTS {
        return Err(Error::InvalidThreshold);
    }
    let old_threshold = storage::get_threshold(env)?;
    storage::set_threshold(env, threshold);
    extend_instance(env);
    env.events().publish(
        (crate::events::THRESHOLD, caller),
        (old_threshold, threshold),
    );
    Ok(())
}

#[allow(deprecated)]
pub fn propose_policy_update(env: &Env, caller: Address, policy: LoanPolicy) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    validate_policy(&policy)?;
    let now = env.ledger().timestamp();
    let execution_time = now + TIMELOCK_DURATION;
    let update = PendingPolicyUpdate {
        policy,
        proposed_at: now,
        execution_time,
    };
    storage::set_pending_policy_update(env, &update);
    extend_instance(env);
    env.events()
        .publish((crate::events::POL_PROP,), (caller, execution_time));
    Ok(())
}

/// The single entrypoint that applies a pending policy update (#447).
///
/// There is deliberately no separate `try_execute_policy_update`: it only
/// duplicated this function, and a contract function with that name would
/// collide with the `try_execute_policy_update` method the SDK already
/// generates on `OurDaoClient` for this one. Applying a policy is an admin
/// action, so there is no keeper use case for a non-reverting variant either;
/// callers that want a `Result` instead of a trap use the client's `try_` form.
#[allow(deprecated)]
pub fn execute_policy_update(env: &Env, caller: Address) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    let update = storage::get_pending_policy_update(env).ok_or(Error::NoPendingPolicy)?;
    let now = env.ledger().timestamp();
    if now < update.execution_time {
        return Err(Error::TimelockNotExpired);
    }
    let old_policy = storage::get_policy(env)?;
    storage::set_policy(env, &update.policy);
    storage::remove_pending_policy_update(env);
    extend_instance(env);
    env.events().publish(
        (crate::events::POLICY,),
        (old_policy.clone(), update.policy.clone()),
    );
    env.events().publish(
        (crate::events::POL_APPLY,),
        (caller, old_policy, update.policy),
    );
    Ok(())
}

#[allow(deprecated)]
pub fn cancel_policy_update(env: &Env, caller: Address) -> Result<(), Error> {
    util::auth_admin(env, &caller)?;
    if storage::get_pending_policy_update(env).is_none() {
        return Err(Error::NoPendingPolicy);
    }
    storage::remove_pending_policy_update(env);
    extend_instance(env);
    env.events().publish((crate::events::POL_CANC,), caller);
    Ok(())
}

pub fn get_pending_policy_update(env: &Env) -> Option<PendingPolicyUpdate> {
    storage::get_pending_policy_update(env)
}

pub fn set_policy(env: &Env, caller: Address, policy: LoanPolicy) -> Result<(), Error> {
    propose_policy_update(env, caller, policy)
}

#[allow(deprecated)]
pub fn pause(env: &Env, caller: Address) -> Result<(), Error> {
    util::auth_pauser(env, &caller)?;
    if storage::is_paused(env) {
        return Err(Error::Paused);
    }
    storage::set_paused(env, true);
    extend_instance(env);
    env.events().publish((crate::events::PAUSED,), caller);
    Ok(())
}

/// Resumes normal operations from an emergency stop.
///
/// Only admins can unpause. An assigned pauser explicitly CANNOT unpause
/// unless they are also an admin (#319).
#[allow(deprecated)]
/// Only an administrator may resume the DAO. The emergency pauser is pause-only.
/// Keep this check before any state mutation so rejected calls cannot clear a pause.
pub fn unpause(env: &Env, caller: Address) -> Result<(), Error> {
    // Pausers can trigger pause in an emergency, but only admins can unpause (#319).
    util::auth_admin(env, &caller)?;
    if !storage::is_paused(env) {
        return Err(Error::NotPaused);
    }
    storage::set_paused(env, false);
    extend_instance(env);
    env.events().publish((crate::events::UNPAUSED,), caller);
    Ok(())
}

// ---- token whitelist (#236) ----

/// Proposes adding `token` to the treasury's supported-asset whitelist. Like a
/// policy update it only takes effect after `TIMELOCK_DURATION`, giving the
/// other admins and members time to react before loans and withdrawals can be
/// denominated in it. The token is probed up front so a typo can't be queued.
#[allow(deprecated)]
pub fn propose_token_addition(env: &Env, caller: Address, token: Address) -> Result<(), Error> {
    util::require_initialized(env)?;
    util::require_not_paused(env)?;
    util::auth_admin(env, &caller)?;
    if storage::is_token_whitelisted(env, &token) {
        return Err(Error::TokenAlreadyWhitelisted);
    }
    if storage::get_whitelisted_tokens(env).len() >= MAX_WHITELISTED_TOKENS {
        return Err(Error::WhitelistFull);
    }
    validate_token(env, &token)?;
    let execution_time = env.ledger().timestamp() + TIMELOCK_DURATION;
    let proposal_id = storage::next_token_proposal_id(env);
    storage::set_pending_token_addition(env, &token, execution_time);
    storage::set_token_proposal_id(env, &token, proposal_id);
    extend_instance(env);
    env.events().publish(
        (crate::events::TOK_PROP,),
        (proposal_id, caller, token, execution_time),
    );
    Ok(())
}

/// Whitelists a previously proposed `token` once its timelock has expired.
#[allow(deprecated)]
pub fn execute_token_addition(env: &Env, caller: Address, token: Address) -> Result<(), Error> {
    util::require_initialized(env)?;
    util::require_not_paused(env)?;
    util::auth_admin(env, &caller)?;
    let execution_time =
        storage::get_pending_token_addition(env, &token).ok_or(Error::NoPendingTokenAddition)?;
    if env.ledger().timestamp() < execution_time {
        return Err(Error::TimelockNotExpired);
    }
    if storage::get_whitelisted_tokens(env).len() >= MAX_WHITELISTED_TOKENS {
        return Err(Error::WhitelistFull);
    }
    let proposal_id = storage::get_token_proposal_id(env, &token).unwrap_or(0);
    storage::remove_pending_token_addition(env, &token);
    storage::set_token_whitelisted(env, &token, true);
    extend_instance(env);
    env.events()
        .publish((crate::events::TOK_ADD,), (proposal_id, caller, token));
    Ok(())
}

/// Removes an empty `token` from the whitelist, blocking new loans and
/// withdrawals in it. Loans already issued in `token` can still be repaid.
/// The base token is permanent.
#[allow(deprecated)]
pub fn remove_token(env: &Env, caller: Address, token: Address) -> Result<(), Error> {
    util::require_initialized(env)?;
    util::require_not_paused(env)?;
    util::auth_admin(env, &caller)?;
    if token == storage::get_token(env)? {
        return Err(Error::CannotRemoveBaseToken);
    }
    if !storage::is_token_whitelisted(env, &token) {
        return Err(Error::TokenNotWhitelisted);
    }
    if storage::get_active_loans_in_asset(env, &token) > 0 {
        return Err(Error::TokenHasActiveLoans);
    }
    if util::treasury_balance_for(env, &token) > 0 {
        return Err(Error::TokenHasBalance);
    }
    let proposal_id = storage::get_token_proposal_id(env, &token).unwrap_or(0);
    storage::set_token_whitelisted(env, &token, false);
    extend_instance(env);
    env.events()
        .publish((crate::events::TOK_REM,), (proposal_id, caller, token));
    Ok(())
}

/// Guard for new loan creation: rejects while the DAO is paused (#776).
pub fn require_new_loans_allowed(env: &Env) -> Result<(), Error> {
    util::require_not_paused(env)
}

/// Loan repayments remain permitted even while new loans are paused so
/// borrowers are never trapped by a protocol pause (#776).
pub fn is_repayment_allowed_while_paused() -> bool {
    true
}

/// Two-step admin transfer: proposes `new_admin` without removing `caller`
/// until `accept_admin_transfer` is signed by `new_admin` (#767).
pub fn propose_admin_transfer(env: &Env, caller: Address, new_admin: Address) -> Result<(), Error> {
    util::require_initialized(env)?;
    util::auth_admin(env, &caller)?;
    // #788 — the contract cannot accept the transfer, which would lock admin control.
    if new_admin == env.current_contract_address() {
        return Err(Error::InvalidRecipient);
    }
    if util::is_admin(env, &new_admin) {
        return Err(Error::AlreadyAdmin);
    }
    env.storage().instance().set(
        &soroban_sdk::symbol_short!("pend_adm"),
        &(caller, new_admin),
    );
    extend_instance(env);
    Ok(())
}

/// Completes a pending two-step admin transfer once `new_admin` accepts (#767).
pub fn accept_admin_transfer(env: &Env, new_admin: Address) -> Result<(), Error> {
    util::require_initialized(env)?;
    new_admin.require_auth();
    let key = soroban_sdk::symbol_short!("pend_adm");
    let (old_admin, pending): (Address, Address) = env
        .storage()
        .instance()
        .get(&key)
        .ok_or(Error::NotAuthorized)?;
    if pending != new_admin {
        return Err(Error::NotAuthorized);
    }
    let mut admins = storage::get_admins(env)?;
    if let Some(idx) = admins.first_index_of(&old_admin) {
        admins.set(idx, new_admin);
    } else {
        admins.push_back(new_admin);
    }
    storage::set_admins(env, &admins);
    env.storage().instance().remove(&key);
    extend_instance(env);
    Ok(())
}
