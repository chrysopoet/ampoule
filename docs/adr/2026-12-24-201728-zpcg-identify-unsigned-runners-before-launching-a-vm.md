+++
id = "chrysopoet/ampoule/zpcg"
area = "quality"

[[claim]]
id = "c1"
text = "Signed, unsigned and missing runner fixtures give distinct results and the unsigned case explains the required entitlement."
check = "test crates/ampoule-belljar/tests/runner.rs::runner_signature_diagnosis"
+++
# Identify unsigned runners before launching a VM

## Context

The work on “Say when the belljar runner is there but not signed” needs a clear condition for completion.

## Current State

On Apple silicon the runner checks its own com.apple.security.hypervisor entitlement through Security.framework after parsing the request and before starting the platform. This checks the running image without launching a signature inspection tool or relying on a path that may change. Exit 6 tells the host to report sandbox_unavailable with the signing requirement. A missing executable keeps its original launch error. Other platform failures keep their own diagnostics.

## Consequences

Signed, unsigned and missing runner fixtures give distinct results and the unsigned case explains the required entitlement.
