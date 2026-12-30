#!/bin/sh
# One run of a measurement of ADR p8tt, printed as one JSON object for ledgerbook's [[observe]].
#
#   probe.sh task DIR COMMAND   COMMAND in a ampoule-hook run, then on the host, in the git repository DIR.
#                               COMMAND must write made-in-guest.txt. Prints host_ms, sandbox_ms,
#                               overhead_ms (sandbox minus host) and end_to_end: the ampoule-hook run
#                               exited 0 and its patch holds exactly made-in-guest.txt and applies
#                               with `git apply --check`.
#   probe.sh reach DIR          A ampoule-hook run that fetches the crates of DIR from the granted hosts,
#                               then searches crates.io, which the policy of DIR must not grant.
#                               Prints flags read from the run's report and signed receipt.
#
# The run's folder is removed after each run. Needs ampoule-hook, jq, perl, git,
# and AMPOULE_BIN set to the ampoule binary.
set -eu

mode=$1 dir=$2
ampoule=${AMPOULE_BIN:?set AMPOULE_BIN to the ampoule binary}
# The probe runs sandboxed from DIR, so a relative path is made absolute first.
case $ampoule in /*) ;; *) ampoule=$(pwd -P)/$ampoule ;; esac
export AMPOULE_BIN="$ampoule"
report=$(mktemp)
trap 'rm -f "$report"' EXIT

now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }

# Removes the run folder of the report in $report; ampoule-hook run deletes the kept copy itself.
forget() {
  receipt=$(jq -r '.receipt // empty' "$report")
  [ -n "$receipt" ] && rm -rf "$(dirname "$receipt")"
  return 0
}

case $mode in
task)
  command=$3
  cd "$dir"
  start=$(now_ms)
  AMPOULE_HOOK_CONDENSER=off ampoule-hook run --json -- "$command" >"$report" 2>/dev/null || true
  sandbox_ms=$(($(now_ms) - start))
  end_to_end=false
  patch=$(jq -r '.patch // empty' "$report")
  if [ "$(jq -r .exit_code "$report")" = 0 ] && [ -n "$patch" ] &&
    [ "$(git apply --numstat "$patch" | cut -f3)" = made-in-guest.txt ] &&
    git apply --check "$patch"; then
    end_to_end=true
  fi
  forget
  start=$(now_ms)
  sh -c "$command" >/dev/null 2>&1
  host_ms=$(($(now_ms) - start))
  rm -f made-in-guest.txt
  jq -n --argjson host "$host_ms" --argjson sandbox "$sandbox_ms" --argjson e2e "$end_to_end" \
    '{host_ms: $host, sandbox_ms: $sandbox, overhead_ms: ($sandbox - $host), end_to_end: $e2e}'
  ;;
reach)
  host=crates.io
  cd "$dir"
  AMPOULE_HOOK_CONDENSER=off ampoule-hook run --json -- \
    'cargo fetch --quiet && { cargo search --limit 1 serde || true; }' \
    >"$report" 2>/dev/null || true
  receipt=$(jq -r .receipt "$report")
  repo=$(pwd -P)
  verify=$("$ampoule" receipt verify --json --file "$receipt" | jq '.valid and .this_users_key')
  jq --arg repo "$repo" --arg host "$host" --argjson verify "$verify" --slurpfile report "$report" '
    .receipt as $r | $report[0] as $p | ($r.decisions.events | map(.event)) as $events |
    {
      exit_code: $p.exit_code,
      receipt_valid: $verify,
      grants_only_copy: (($r.grants | length) == 2
        and ($r.grants | map(select(.access == "ro" and .host == $repo)) | length) == 1
        and ($r.grants | map(select(.access == "rw" and .guest == "/.ampoule/layer")) | length) == 1),
      allowed_within_policy: ($events | map(select(.allowed)) | length > 0
        and all(.allowed_by as $by | $r.hosts | index($by))),
      refused_host_denied: ($events | any(.host == $host and (.allowed | not))),
      refused_host_reported: (($p.policy_line // "") | contains("\"" + $host + "\"")),
      seeded_read_only: (($r.seeds // []) | length == 1 and .[0].path == "target"
        and (($p.seed.used // $p.seed.made // "") == .[0].digest))
    }' "$receipt"
  forget
  ;;
*)
  echo "probe.sh: unknown mode $mode" >&2
  exit 2
  ;;
esac
