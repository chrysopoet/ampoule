# ADR chrysopoet/ampoule/zpcg: Identify unsigned runners before launching a VM

## Context

The work on “Say when the belljar runner is there but not signed” needs a clear condition for completion.

## Decision

Check entitlement failures separately from missing executables.

## Consequences

Signed, unsigned and missing runner fixtures give distinct results and the unsigned case explains the required entitlement.
