use soroban_sdk::contracterror;

/// Every failure mode the DAO can return. Numeric codes are stable and part of
/// the contract's public ABI, so append new variants rather than renumbering.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    // ---- lifecycle / config ----
    AlreadyInitialized = 1,
    NotInitialized = 2,
    InvalidThreshold = 3,
    InvalidAmount = 4,
    InvalidLoanPolicy = 5,
    Paused = 6,
    NotPaused = 7,

    // ---- authorization ----
    NotAuthorized = 10,
    NotAdmin = 11,
    NotMember = 12,
    AlreadyAdmin = 13,
    AlreadyMember = 14,
    CannotRemoveLastAdmin = 15,

    // ---- membership ----
    MemberNotActive = 20,
    HasActiveLoan = 21,

    // ---- loans ----
    ProposalNotFound = 30,
    NotBorrower = 31,
    NotInEditingPhase = 32,
    NotInVotingPhase = 33,
    VotingEnded = 34,
    AlreadyVoted = 35,
    NotEligibleForLoan = 36,
    CooldownActive = 37,
    LoanNotFound = 38,
    LoanNotActive = 39,
    ExceedsTreasuryRatio = 40,
    InsufficientTreasury = 41,
    LoanNotOverdue = 42,

    // ---- treasury ----
    TreasuryProposalNotFound = 50,

    // ---- staking, registry, and documents ----
    NameTaken = 60,
    /// `release_name` was called by an owner with no registered name (#458).
    NameNotFound = 61,
    NoStake = 62,
    InsufficientStake = 63,
    NoCommitment = 64,
    CommitmentMismatch = 65,
    AlreadyRevealed = 66,
    NothingToClaim = 67,

    // ---- appended (keep at end) ----
    ProposalNotExpired = 70,
    InvalidName = 71,
    NotYetRevealed = 72,
    /// Caller is not the proposal's proposer/borrower and may not modify its
    /// attached document (#21).
    NotProposalOwner = 73,
    DocumentTooLarge = 74,
    /// The token passed to `initialize` is not a contract implementing the
    /// token interface (#115).
    InvalidToken = 75,
    /// Timelock delay has not expired yet (#192).
    TimelockNotExpired = 76,
    /// No policy update is currently pending (#192).
    NoPendingPolicy = 77,
    /// Proposal metadata CID is invalid (#194).
    InvalidMetadataCid = 78,
    /// Invalid delegation target (e.g. self-delegation) (#188).
    InvalidDelegation = 79,
    InvalidProposal = 80,
    AlreadyPauser = 81,
    NotPauser = 82,
    /// The asset is not on the treasury whitelist (#236).
    TokenNotWhitelisted = 83,
    /// The asset is already on the treasury whitelist (#236).
    TokenAlreadyWhitelisted = 84,
    /// No addition is pending for this asset (#236).
    NoPendingTokenAddition = 85,
    /// The asset does not match the one the loan was issued in (#236).
    AssetMismatch = 86,
    /// The base token set at initialization can't be removed (#236).
    CannotRemoveBaseToken = 87,
    /// Seeding is locked; `lock_seeding` has already been called (#332).
    SeedingLocked = 88,
    /// Seeding is already locked; calling `lock_seeding` again is a no-op error (#333).
    SeedingAlreadyLocked = 89,
    /// Member already has the maximum number of simultaneously open proposals.
    TooManyOpenProposals = 90,
    /// A borrower cannot vote on their own loan proposal (#327).
    BorrowerCannotVote = 91,
    /// A whitelisted token with treasury funds cannot be removed (#272).
    TokenHasBalance = 92,
    /// A token with active loans cannot be removed (#273).
    TokenHasActiveLoans = 93,
    /// A returning member still has a loan outstanding or a defaulted loan on
    /// record, so they may not rejoin and reset their standing (#168).
    DefaultedLoanOutstanding = 94,
    // 95-100 restore variants that concurrent merges each numbered 92-97 and
    // that a later merge dropped while their call sites stayed in place. They
    // are appended rather than reclaiming those slots, so no shipped code moves.
    /// The treasury asset whitelist has reached its bounded maximum (#282).
    WhitelistFull = 95,
    /// An inbound token transfer delivered less than the requested amount (#283).
    TransferAmountMismatch = 96,
    /// The voter joined (or rejoined) the DAO after the proposal was created,
    /// so they are outside the electorate its quorum was fixed against (#73).
    JoinedAfterProposal = 97,
    /// Admin list has reached MAX_ADMINS; remove one before adding another (#68).
    TooManyAdmins = 98,
    /// Batch vote call exceeded the maximum number of votes allowed per call.
    TooManyVotesInBatch = 99,
    /// Checked `i128` arithmetic overflowed; the operation was rejected.
    ArithmeticOverflow = 100,
    /// An `Active` loan in a `seed_loans` batch has a borrower not seeded with
    /// `has_active_loan == true` (#455).
    SeedLoanMemberMismatch = 101,
    /// The loan has already used its one extension request (ADR-0004).
    ExtensionAlreadyRequested = 102,
    /// Too late to request an extension: the vote could not end before the
    /// loan becomes markable as defaulted (ADR-0004).
    ExtensionWindowClosed = 103,
    /// `extra_time` is zero or longer than `max_loan_duration` (ADR-0004).
    InvalidExtension = 104,
    /// There is no extension request for this loan (ADR-0004).
    ExtensionNotFound = 105,
    /// Repayment amount exceeds the loan's outstanding principal (#773).
    RepaymentExceedsPrincipal = 106,
    /// Unstaking is blocked by a pending vote or proposal lock, not an active loan (#612).
    StakeLockedByVote = 107,
    /// A caller-supplied admin, pauser or admin-transfer target is the contract itself (#788).
    InvalidRecipient = 108,
    /// `undelegate` was called by a member who has no active delegation (#708).
    NoDelegation = 109,
}

/// Validates that a loan repayment does not exceed `outstanding_principal`,
/// returning `Error::RepaymentExceedsPrincipal` on overpayment (#773).
pub fn ensure_repayment_within_principal(
    repayment: i128,
    outstanding_principal: i128,
) -> Result<(), Error> {
    if repayment > outstanding_principal {
        return Err(Error::RepaymentExceedsPrincipal);
    }
    Ok(())
}

#[cfg(test)]
mod repayment_error_tests {
    use super::{ensure_repayment_within_principal, Error};

    #[test]
    fn rejects_one_stroop_above_outstanding_principal() {
        assert_eq!(ensure_repayment_within_principal(1_000, 1_000), Ok(()));
        assert_eq!(
            ensure_repayment_within_principal(1_001, 1_000),
            Err(Error::RepaymentExceedsPrincipal),
        );
    }
}
