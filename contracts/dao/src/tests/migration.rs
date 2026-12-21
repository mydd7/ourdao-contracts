use soroban_sdk::testutils::Address as _;
use soroban_sdk::{Address, Env, Vec};

use super::common::*;
use crate::types::{
    Loan, LoanStatus, Member, MemberStatus, SeedDocEntry, SeedNameEntry, SeedStakeEntry,
    SeedYieldEntry,
};
use crate::{storage::ProposalKind, Error};

#[test]
fn seed_entrypoints_check_admin_before_seeding_lock() {
    let s = setup(1);
    let outsider = soroban_sdk::Address::generate(&s.env);

    // Lock the seeding window as the admin.
    s.client.lock_seeding(&s.admin);

    let members: Vec<Member> = Vec::new(&s.env);
    let stakes: Vec<SeedStakeEntry> = Vec::new(&s.env);
    let yields: Vec<SeedYieldEntry> = Vec::new(&s.env);
    let loans: Vec<Loan> = Vec::new(&s.env);
    let names: Vec<SeedNameEntry> = Vec::new(&s.env);
    let docs: Vec<SeedDocEntry> = Vec::new(&s.env);

    // Authorization must be checked first, even when seeding is locked.
    assert_eq!(
        s.client.try_seed_members(&outsider, &members),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(
        s.client.try_seed_stakes(&outsider, &stakes),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(
        s.client.try_seed_pending_yield(&outsider, &yields),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(
        s.client.try_seed_loans(&outsider, &loans),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(
        s.client.try_seed_names(&outsider, &names),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(
        s.client.try_seed_docs(&outsider, &docs),
        Err(Ok(Error::NotAdmin))
    );

    // Once authorized, the lock error is independently reachable.
    assert_eq!(
        s.client.try_seed_members(&s.admin, &members),
        Err(Ok(Error::SeedingLocked))
    );
    assert_eq!(
        s.client.try_seed_stakes(&s.admin, &stakes),
        Err(Ok(Error::SeedingLocked))
    );
    assert_eq!(
        s.client.try_seed_pending_yield(&s.admin, &yields),
        Err(Ok(Error::SeedingLocked))
    );
    assert_eq!(
        s.client.try_seed_loans(&s.admin, &loans),
        Err(Ok(Error::SeedingLocked))
    );
    assert_eq!(
        s.client.try_seed_names(&s.admin, &names),
        Err(Ok(Error::SeedingLocked))
    );
    assert_eq!(
        s.client.try_seed_docs(&s.admin, &docs),
        Err(Ok(Error::SeedingLocked))
    );

    // Keep ProposalKind referenced here to make it easy to add a populated
    // docs case to this test later.
    let _ = ProposalKind::Loan;
}

// ── seed_loans cross-checks the borrower's has_active_loan flag (#455) ─────

fn seeded_member(env: &Env, address: &Address, has_active_loan: bool) -> Member {
    Member {
        address: address.clone(),
        status: MemberStatus::ActiveMember,
        join_time: env.ledger().timestamp(),
        contribution: FEE,
        share_balance: FEE,
        has_active_loan,
        last_loan_time: 0,
        total_loans: has_active_loan as u32,
        repaid_loans: 0,
        active_loans: has_active_loan as u32,
    }
}

fn seeded_loan(env: &Env, id: u32, borrower: &Address, status: LoanStatus) -> Loan {
    let now = env.ledger().timestamp();
    Loan {
        id,
        borrower: borrower.clone(),
        principal: 1_000,
        interest_rate: 500,
        total_repayment: 1_050,
        start_time: now,
        due_time: now + LOAN_DURATION,
        status,
        amount_repaid: 0,
        default_grace_period: 0,
        default_penalty_bps: 0,
    }
}

#[test]
fn seed_loans_rejects_active_loan_for_member_without_flag() {
    let s = setup(0);
    let borrower = Address::generate(&s.env);
    s.client.seed_members(
        &s.admin,
        &Vec::from_array(&s.env, [seeded_member(&s.env, &borrower, false)]),
    );

    let batch = Vec::from_array(
        &s.env,
        [seeded_loan(&s.env, 3, &borrower, LoanStatus::Active)],
    );
    assert_eq!(
        s.client.try_seed_loans(&s.admin, &batch),
        Err(Ok(Error::SeedLoanMemberMismatch))
    );
    // Caught before lock_seeding: nothing was persisted.
    assert_eq!(s.client.get_loan(&3), None);
}

#[test]
fn seed_loans_rejects_active_loan_seeded_before_its_member() {
    let s = setup(0);
    let borrower = Address::generate(&s.env);
    let batch = Vec::from_array(
        &s.env,
        [seeded_loan(&s.env, 3, &borrower, LoanStatus::Active)],
    );
    assert_eq!(
        s.client.try_seed_loans(&s.admin, &batch),
        Err(Ok(Error::SeedLoanMemberMismatch))
    );

    // Seeding the member first makes the same batch acceptable.
    s.client.seed_members(
        &s.admin,
        &Vec::from_array(&s.env, [seeded_member(&s.env, &borrower, true)]),
    );
    s.client.seed_loans(&s.admin, &batch);
    assert_eq!(s.client.get_loan(&3).unwrap().status, LoanStatus::Active);
}

#[test]
fn seed_loans_rejects_whole_batch_on_one_mismatch() {
    let s = setup(0);
    let good = Address::generate(&s.env);
    let bad = Address::generate(&s.env);
    s.client.seed_members(
        &s.admin,
        &Vec::from_array(
            &s.env,
            [
                seeded_member(&s.env, &good, true),
                seeded_member(&s.env, &bad, false),
            ],
        ),
    );
    let batch = Vec::from_array(
        &s.env,
        [
            seeded_loan(&s.env, 1, &good, LoanStatus::Active),
            seeded_loan(&s.env, 2, &bad, LoanStatus::Active),
        ],
    );
    assert_eq!(
        s.client.try_seed_loans(&s.admin, &batch),
        Err(Ok(Error::SeedLoanMemberMismatch))
    );
    assert_eq!(s.client.get_loan(&1), None);
}

#[test]
fn seed_loans_accepts_closed_loans_without_flag() {
    let s = setup(0);
    let borrower = Address::generate(&s.env);
    s.client.seed_members(
        &s.admin,
        &Vec::from_array(&s.env, [seeded_member(&s.env, &borrower, false)]),
    );
    let mut repaid = seeded_loan(&s.env, 4, &borrower, LoanStatus::Repaid);
    repaid.amount_repaid = repaid.total_repayment;
    let batch = Vec::from_array(
        &s.env,
        [
            repaid,
            seeded_loan(&s.env, 5, &borrower, LoanStatus::Defaulted),
        ],
    );
    s.client.seed_loans(&s.admin, &batch);
    s.client.lock_seeding(&s.admin);
    assert_eq!(s.client.get_loan(&4).unwrap().status, LoanStatus::Repaid);
}

#[test]
fn seed_stakes_yield_and_docs_restore_state_until_locked() {
    let s = setup(1);
    let member = s.members.get(0).unwrap();
    assert!(!s.client.is_seeding_locked());

    let stakes = Vec::from_array(
        &s.env,
        [SeedStakeEntry {
            address: member.clone(),
            amount: 300,
            last_stake: s.env.ledger().timestamp(),
        }],
    );
    s.client.seed_stakes(&s.admin, &stakes);
    assert_eq!(s.client.get_stake(&member), 300);
    assert_eq!(s.client.get_dao_summary().total_staked, 300);

    let yields = Vec::from_array(
        &s.env,
        [SeedYieldEntry {
            address: member.clone(),
            amount: 40,
        }],
    );
    s.client.seed_pending_yield(&s.admin, &yields);
    assert_eq!(s.client.get_pending_yield(&member), 40);

    // Document ids must refer to a real proposal/loan record by lock time.
    // Seed a completed loan and create three treasury proposals for the ids
    // used by the document batch below.
    let mut loan = seeded_loan(&s.env, 4, &member, LoanStatus::Repaid);
    loan.amount_repaid = loan.total_repayment;
    s.client
        .seed_loans(&s.admin, &Vec::from_array(&s.env, [loan]));
    let destination = Address::generate(&s.env);
    for _ in 0..3 {
        s.client.propose_treasury_withdrawal(
            &member,
            &1,
            &destination,
            &soroban_sdk::String::from_str(&s.env, "migration test"),
            &false,
        );
    }

    let hash = soroban_sdk::Bytes::from_array(&s.env, b"QmSeededDocument");
    let docs = Vec::from_array(
        &s.env,
        [
            SeedDocEntry {
                kind: ProposalKind::Loan,
                proposal_id: 4,
                content_hash: hash.clone(),
            },
            SeedDocEntry {
                kind: ProposalKind::Treasury,
                proposal_id: 2,
                content_hash: hash.clone(),
            },
        ],
    );
    s.client.seed_docs(&s.admin, &docs);
    assert_eq!(
        s.client.get_document(&ProposalKind::Loan, &4),
        Some(hash.clone())
    );
    assert_eq!(
        s.client.get_document(&ProposalKind::Treasury, &2),
        Some(hash)
    );
    // Seeded ids are reserved, so new proposals can't collide with them.
    assert_eq!(s.client.get_loan_proposal_count(), 5);
    assert_eq!(s.client.get_treasury_proposal_count(), 3);

    s.client.lock_seeding(&s.admin);
    assert!(s.client.is_seeding_locked());
}

#[test]
fn lock_seeding_rejects_orphaned_loan_document_id() {
    let s = setup(1);
    let docs = Vec::from_array(
        &s.env,
        [SeedDocEntry {
            kind: ProposalKind::Loan,
            proposal_id: 4,
            content_hash: soroban_sdk::Bytes::from_array(&s.env, b"orphan"),
        }],
    );
    s.client.seed_docs(&s.admin, &docs);

    // The doc advanced the counter past id 4, although no proposal or loan
    // record exists for that id.
    assert_eq!(s.client.get_loan_proposal_count(), 5);
    assert_eq!(s.client.get_loan_proposal(&4), None);
    assert_eq!(s.client.get_loan(&4), None);

    assert_eq!(
        s.client.try_lock_seeding(&s.admin),
        Err(Ok(Error::InvalidProposal))
    );
    assert!(!s.client.is_seeding_locked());
}

#[test]
fn lock_seeding_rejects_orphaned_treasury_document_id() {
    let s = setup(1);
    let docs = Vec::from_array(
        &s.env,
        [SeedDocEntry {
            kind: ProposalKind::Treasury,
            proposal_id: 4,
            content_hash: soroban_sdk::Bytes::from_array(&s.env, b"orphan"),
        }],
    );
    s.client.seed_docs(&s.admin, &docs);

    assert_eq!(s.client.get_treasury_proposal_count(), 5);
    assert_eq!(s.client.get_treasury_proposal(&4), None);
    assert_eq!(
        s.client.try_lock_seeding(&s.admin),
        Err(Ok(Error::InvalidProposal))
    );
}

#[test]
fn lock_seeding_allows_documents_seeded_before_their_records() {
    let s = setup(0);
    let borrower = Address::generate(&s.env);
    let docs = Vec::from_array(
        &s.env,
        [SeedDocEntry {
            kind: ProposalKind::Loan,
            proposal_id: 500,
            content_hash: soroban_sdk::Bytes::from_array(&s.env, b"loan-doc"),
        }],
    );
    s.client.seed_docs(&s.admin, &docs);
    s.client.seed_loans(
        &s.admin,
        &Vec::from_array(
            &s.env,
            [seeded_loan(&s.env, 500, &borrower, LoanStatus::Repaid)],
        ),
    );

    s.client.lock_seeding(&s.admin);
    assert!(s.client.is_seeding_locked());
}

// ==================== issue #722: seeding yield after interest accrued ====================

/// Requests, approves and repays a loan so real interest moves the base-token
/// yield accumulator away from 0. Returns the per-member interest.
fn accrue_real_interest(s: &Setup) -> i128 {
    let borrower = s.members.get(0).unwrap();
    let pid = s.client.request_loan(&borrower, &1_000, &None);
    advance(&s.env, EDITING + 1);
    s.client
        .vote_on_loan_proposal(&s.members.get(1).unwrap(), &pid, &true);
    s.client
        .vote_on_loan_proposal(&s.members.get(2).unwrap(), &pid, &true);
    let loan = s.client.get_loan(&pid).unwrap();
    s.client.repay_loan(&borrower, &loan.id);
    let per_member = (loan.total_repayment - loan.principal) / 3;
    assert!(per_member > 0);
    per_member
}

#[test]
fn seed_pending_yield_is_exact_after_interest_moved_the_accumulator() {
    let s = setup(3);
    let per_member = accrue_real_interest(&s);
    let v1 = s.members.get(1).unwrap();
    let v2 = s.members.get(2).unwrap();
    assert_eq!(s.client.get_pending_yield(&v1), per_member);

    let yields = Vec::from_array(
        &s.env,
        [
            SeedYieldEntry {
                address: v1.clone(),
                amount: 40,
            },
            SeedYieldEntry {
                address: v2.clone(),
                amount: 0,
            },
        ],
    );
    s.client.seed_pending_yield(&s.admin, &yields);

    // The seeded amount, not seeded amount + accumulator.
    assert_eq!(s.client.get_pending_yield(&v1), 40);
    assert_eq!(s.client.get_pending_yield(&v2), 0);

    let before = s.token.balance(&v1);
    assert_eq!(s.client.claim_rewards(&v1), 40);
    assert_eq!(s.token.balance(&v1), before + 40);
    assert_eq!(s.client.get_pending_yield(&v1), 0);
}

#[test]
fn seeded_yield_keeps_accruing_interest_paid_after_seeding() {
    let s = setup(3);
    let v1 = s.members.get(1).unwrap();
    let yields = Vec::from_array(
        &s.env,
        [SeedYieldEntry {
            address: v1.clone(),
            amount: 25,
        }],
    );
    s.client.seed_pending_yield(&s.admin, &yields);
    let per_member = accrue_real_interest(&s);
    assert_eq!(s.client.get_pending_yield(&v1), 25 + per_member);
}
// ==================== issue #720: negative seeded stakes ====================

fn total_staked(s: &Setup) -> i128 {
    s.env.as_contract(&s.client.address, || {
        crate::storage::get_total_staked(&s.env)
    })
}

#[test]
fn seed_stakes_rejects_negative_amount_and_writes_nothing() {
    let s = setup(1);
    let member = Address::generate(&s.env);
    let other = Address::generate(&s.env);
    let total_before = total_staked(&s);

    let mut stakes = Vec::new(&s.env);
    stakes.push_back(SeedStakeEntry {
        address: other.clone(),
        amount: 700,
        last_stake: s.env.ledger().timestamp(),
    });
    stakes.push_back(SeedStakeEntry {
        address: member.clone(),
        amount: -500,
        last_stake: s.env.ledger().timestamp(),
    });
    assert_eq!(
        s.client.try_seed_stakes(&s.admin, &stakes),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(s.client.get_stake(&member), 0);
    assert_eq!(s.client.get_stake(&other), 0);
    assert_eq!(total_staked(&s), total_before);
}

#[test]
fn seed_stakes_keeps_total_equal_to_sum_of_stakes_on_reseed() {
    let s = setup(1);
    let a = Address::generate(&s.env);
    let b = Address::generate(&s.env);
    let total_before = total_staked(&s);

    let mut first = Vec::new(&s.env);
    first.push_back(SeedStakeEntry {
        address: a.clone(),
        amount: 400,
        last_stake: s.env.ledger().timestamp(),
    });
    first.push_back(SeedStakeEntry {
        address: b.clone(),
        amount: 0,
        last_stake: s.env.ledger().timestamp(),
    });
    s.client.seed_stakes(&s.admin, &first);

    let mut fix = Vec::new(&s.env);
    fix.push_back(SeedStakeEntry {
        address: a.clone(),
        amount: 150,
        last_stake: s.env.ledger().timestamp(),
    });
    s.client.seed_stakes(&s.admin, &fix);

    assert_eq!(s.client.get_stake(&a), 150);
    assert_eq!(s.client.get_stake(&b), 0);
    assert_eq!(total_staked(&s), total_before + 150);
}

#[test]
fn seed_stakes_includes_last_stake_timestamp_for_cooldown_enforcement() {
    let s = setup(1);
    let member = s.members.get(0).unwrap();
    let mut policy = s.client.get_loan_policy();
    policy.cooldown_period = 10;
    s.env.as_contract(&s.client.address, || {
        crate::storage::set_policy(&s.env, &policy);
    });
    advance(&s.env, 100);
    let now = s.env.ledger().timestamp();
    // Seed a stake with a last_stake timestamp in the past (older than cooldown).
    let past_time = now.saturating_sub(policy.cooldown_period + 1);

    let stakes = Vec::from_array(
        &s.env,
        [SeedStakeEntry {
            address: member.clone(),
            amount: 500,
            last_stake: past_time,
        }],
    );
    s.client.seed_stakes(&s.admin, &stakes);
    assert_eq!(s.client.get_stake(&member), 500);

    // Unstake should succeed immediately after seeding because the
    // last_stake timestamp is old enough to satisfy the cooldown.
    s.client.unstake(&member, &500);
    assert_eq!(s.client.get_stake(&member), 0);

    // Test: seed another stake with a recent timestamp.
    let recent_stakes = Vec::from_array(
        &s.env,
        [SeedStakeEntry {
            address: member.clone(),
            amount: 300,
            last_stake: now,
        }],
    );
    s.client.seed_stakes(&s.admin, &recent_stakes);
    assert_eq!(s.client.get_stake(&member), 300);

    // Unstake should fail because the cooldown hasn't elapsed yet.
    assert_eq!(
        s.client.try_unstake(&member, &300),
        Err(Ok(Error::CooldownActive))
    );

    // Advance time past cooldown and try again.
    advance(&s.env, policy.cooldown_period + 1);
    s.client.unstake(&member, &300);
    assert_eq!(s.client.get_stake(&member), 0);
}

// ==================== issue #733: baseline per-entrypoint seed_* coverage ====================

#[test]
fn seed_members_round_trips_via_get_member() {
    let s = setup(0);
    let addr = Address::generate(&s.env);
    let member = seeded_member(&s.env, &addr, false);

    s.client
        .seed_members(&s.admin, &Vec::from_array(&s.env, [member.clone()]));

    assert_eq!(s.client.get_member(&addr), Some(member));
    assert_eq!(s.client.get_total_members(), 1);
    assert_eq!(s.client.get_active_members(), 1);
}

#[test]
fn seed_stakes_round_trips_via_get_stake() {
    let s = setup(0);
    let addr = Address::generate(&s.env);
    let entry = SeedStakeEntry {
        address: addr.clone(),
        amount: 250,
        last_stake: s.env.ledger().timestamp(),
    };

    s.client
        .seed_stakes(&s.admin, &Vec::from_array(&s.env, [entry]));

    assert_eq!(s.client.get_stake(&addr), 250);
}

#[test]
fn seed_pending_yield_round_trips_via_get_pending_yield() {
    let s = setup(0);
    let addr = Address::generate(&s.env);
    let entry = SeedYieldEntry {
        address: addr.clone(),
        amount: 75,
    };

    s.client
        .seed_pending_yield(&s.admin, &Vec::from_array(&s.env, [entry]));

    assert_eq!(s.client.get_pending_yield(&addr), 75);
}

#[test]
fn seed_loans_round_trips_via_get_loan() {
    let s = setup(0);
    let borrower = Address::generate(&s.env);
    s.client.seed_members(
        &s.admin,
        &Vec::from_array(&s.env, [seeded_member(&s.env, &borrower, true)]),
    );
    let loan = seeded_loan(&s.env, 7, &borrower, LoanStatus::Active);

    s.client
        .seed_loans(&s.admin, &Vec::from_array(&s.env, [loan.clone()]));

    assert_eq!(s.client.get_loan(&7), Some(loan));
}

#[test]
fn seed_names_round_trips_via_resolve_name() {
    let s = setup(0);
    let owner = Address::generate(&s.env);
    let name = soroban_sdk::String::from_str(&s.env, "alice");
    let entry = SeedNameEntry {
        name: name.clone(),
        owner: owner.clone(),
    };

    s.client
        .seed_names(&s.admin, &Vec::from_array(&s.env, [entry]));

    assert_eq!(s.client.resolve_name(&name), Some(owner.clone()));
    assert_eq!(s.client.name_of(&owner), Some(name));
}

#[test]
fn seed_docs_round_trips_via_get_document() {
    let s = setup(0);
    let hash = soroban_sdk::Bytes::from_array(&s.env, b"QmBaselineDocHash");
    let entry = SeedDocEntry {
        kind: ProposalKind::Loan,
        proposal_id: 9,
        content_hash: hash.clone(),
    };

    s.client
        .seed_docs(&s.admin, &Vec::from_array(&s.env, [entry]));

    assert_eq!(s.client.get_document(&ProposalKind::Loan, &9), Some(hash));
}

#[test]
fn seed_entrypoints_reject_non_admin_while_open() {
    let s = setup(0);
    let outsider = Address::generate(&s.env);
    let target = Address::generate(&s.env);
    let name = soroban_sdk::String::from_str(&s.env, "bob");
    let hash = soroban_sdk::Bytes::from_array(&s.env, b"QmUnauthorizedDoc");

    assert!(!s.client.is_seeding_locked());

    let members = Vec::from_array(&s.env, [seeded_member(&s.env, &target, false)]);
    let stakes = Vec::from_array(
        &s.env,
        [SeedStakeEntry {
            address: target.clone(),
            amount: 100,
            last_stake: s.env.ledger().timestamp(),
        }],
    );
    let yields = Vec::from_array(
        &s.env,
        [SeedYieldEntry {
            address: target.clone(),
            amount: 50,
        }],
    );
    let loans = Vec::from_array(
        &s.env,
        [seeded_loan(&s.env, 10, &target, LoanStatus::Repaid)],
    );
    let names = Vec::from_array(
        &s.env,
        [SeedNameEntry {
            name: name.clone(),
            owner: target.clone(),
        }],
    );
    let docs = Vec::from_array(
        &s.env,
        [SeedDocEntry {
            kind: ProposalKind::Loan,
            proposal_id: 10,
            content_hash: hash,
        }],
    );

    assert_eq!(
        s.client.try_seed_members(&outsider, &members),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(s.client.get_member(&target), None);

    assert_eq!(
        s.client.try_seed_stakes(&outsider, &stakes),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(s.client.get_stake(&target), 0);

    assert_eq!(
        s.client.try_seed_pending_yield(&outsider, &yields),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(s.client.get_pending_yield(&target), 0);

    assert_eq!(
        s.client.try_seed_loans(&outsider, &loans),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(s.client.get_loan(&10), None);

    assert_eq!(
        s.client.try_seed_names(&outsider, &names),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(s.client.resolve_name(&name), None);

    assert_eq!(
        s.client.try_seed_docs(&outsider, &docs),
        Err(Ok(Error::NotAdmin))
    );
    assert_eq!(s.client.get_document(&ProposalKind::Loan, &10), None);
}

// Issue #712: re-seeding an owner with a corrected name must release the old
// Name(old) entry so resolve_name on the old name returns None afterwards.
#[test]
fn seed_names_re_seed_releases_old_name() {
    let s = setup(0);
    let owner = soroban_sdk::Address::generate(&s.env);
    let name_alice = soroban_sdk::String::from_str(&s.env, "alice");
    let name_alice2 = soroban_sdk::String::from_str(&s.env, "alice2");

    // Seed the owner under "alice".
    s.client.seed_names(
        &s.admin,
        &Vec::from_array(
            &s.env,
            [SeedNameEntry {
                name: name_alice.clone(),
                owner: owner.clone(),
            }],
        ),
    );
    assert_eq!(s.client.resolve_name(&name_alice), Some(owner.clone()));

    // Re-seed the same owner under a corrected name "alice2".
    s.client.seed_names(
        &s.admin,
        &Vec::from_array(
            &s.env,
            [SeedNameEntry {
                name: name_alice2.clone(),
                owner: owner.clone(),
            }],
        ),
    );

    // The old name must no longer resolve.
    assert_eq!(s.client.resolve_name(&name_alice), None);
    // The new name must resolve to the owner.
    assert_eq!(s.client.resolve_name(&name_alice2), Some(owner.clone()));
    // name_of must reflect the corrected name.
    assert_eq!(s.client.name_of(&owner), Some(name_alice2));
}
