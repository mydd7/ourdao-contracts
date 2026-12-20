#!/usr/bin/env bash

set -euo pipefail

REQUIRED_KEYS=(
  "contract_id"
  "network"
  "exported_at"
  "version"
  "admins"
  "consensus_threshold"
  "loan_policy"
  "token"
  "paused"
  "total_members"
  "active_members"
  "treasury_balances"
  "members"
  "loan_proposals"
  "loans"
  "treasury_proposals"
  "documents"
)

if ./scripts/export-state.sh >/dev/null 2>&1; then
  echo "FAIL: export-state.sh should fail when contract-id is missing" >&2
  exit 1
fi

echo "PASS: export-state.sh properly checks for contract-id"

CALLS="$(mktemp)"
trap 'rm -f "$CALLS"' EXIT
export CALLS

stellar() {
  while [[ $# -gt 0 && "$1" != -- ]]; do shift; done
  shift
  echo "$1" >>"$CALLS"
  case "$*" in
    get_version) echo '"0.1.0"' ;;
    get_admins) echo '[]' ;;
    get_consensus_threshold) echo 5100 ;;
    get_loan_policy) echo '{}' ;;
    get_token) echo '"C456"' ;;
    is_paused) echo true ;;
    get_pauser | "get_pending_token_addition --asset C456") echo null ;;
    get_total_members | get_active_members) echo 0 ;;
    get_whitelisted_tokens) echo '["C456"]' ;;
    "get_treasury_balance_in_asset --asset C456") echo 42 ;;
    get_loan_proposal_count) echo 2 ;;
    get_treasury_proposal_count) echo 1 ;;
    "get_loan_proposal --proposal_id 0" | "get_loan --loan_id 0" | "get_document --kind Loan --proposal_id 0") echo null ;;
    "get_loan_proposal --proposal_id 1") echo '{"id":1}' ;;
    "get_loan --loan_id 1") echo '{"id":1,"asset":"C456"}' ;;
    "get_treasury_proposal --proposal_id 0") echo '{"id":0}' ;;
    "get_document --kind Loan --proposal_id 1") echo '"loan-hash"' ;;
    "get_document --kind Treasury --proposal_id 0") echo '"treasury-hash"' ;;
    *) echo "Unexpected read: $*" >&2; return 1 ;;
  esac
}
export -f stellar

snapshot="$(./scripts/export-state.sh --network testnet C123)"
for counter in get_loan_proposal_count get_treasury_proposal_count; do
  if [[ "$(grep -cx "$counter" "$CALLS")" != 1 ]]; then
    echo "FAIL: expected one call to $counter" >&2
    exit 1
  fi
done

for key in "${REQUIRED_KEYS[@]}"; do
  if ! jq -e --arg key "$key" 'has($key)' <<<"$snapshot" >/dev/null; then
    echo "FAIL: missing required schema key: $key" >&2
    exit 1
  fi
done

if ! jq -e '
  .loan_proposals == [{id: 1}] and
  .loans == [{id: 1, asset: "C456"}] and
  .treasury_proposals == [{id: 0}] and
  .documents == [
    {kind: "Loan", proposal_id: 1, content_hash: "loan-hash"},
    {kind: "Treasury", proposal_id: 0, content_hash: "treasury-hash"}
  ]
' <<<"$snapshot" >/dev/null; then
  echo "FAIL: exported proposal, loan or document records changed" >&2
  exit 1
fi

echo "PASS: schema and records verified with one read per counter"
