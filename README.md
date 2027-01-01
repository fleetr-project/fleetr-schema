# fleetr-schema

KCL schema generation from the Rust resource types.

Part of [fleetr](https://github.com/fleetr-project/fleetr). Goals, rules and the task queue live in the integration repo:
[GOAL.md](https://github.com/fleetr-project/fleetr/blob/main/GOAL.md), [RULES.md](https://github.com/fleetr-project/fleetr/blob/main/RULES.md), [Issues](https://github.com/fleetr-project/fleetr/issues).

Run the quality gate with `bash scripts/check.sh`.

## The schema
`fleetr.k` is the KCL schema for the fleetr resources (decision: KCL, see `docs/poc-kcl.md` in the integration repo). The `Kind` type names ten kinds — Node, Pod, Deployment, Service, Ingress, Lease, Volume, VolumeClaim, Role and Binding — and nine of them have a top-level schema (Node, Pod, Deployment, Service, Ingress, Volume, VolumeClaim, Role and Binding). Lease appears only in the `Kind` union (for `DependsOn` and `OwnerRef` references); there is no `Lease` schema to write a manifest against. The schema is generated from the fleetr-api Rust types and checked in; a test fails when it is stale. Regenerate with:

```bash
cargo run -q > fleetr.k
```

How it is derived:
- Field names, nesting and enum variants come from tracing the serde shape of the types (`serde-reflection`), so `rename_all` is honored.
- A field is optional (`name?:`) when it is an `Option` or when serde accepts the type's JSON without it (`#[serde(default)]`); the generator probes this by dropping each field from the type's `Default` JSON (or from a sample value for types without `Default`) and retrying deserialization.
- Unit enums become literal union types (`type Kind = "Node" | "Pod" | "Deployment" | "Service" | "Ingress" | "Lease" | "Volume" | "VolumeClaim" | "Role" | "Binding"`). `Probe` (externally tagged) becomes one optional attribute per variant plus a check that exactly one is set. `Scope` and `Subject`, which have hand-written serde impls, get hand-written KCL definitions.
- Unsigned integers get range checks, and a few semantic rules fleetr-api enforces are mirrored as checks (ports are 1–65535, exec commands and container/selector/port/verb/role lists are non-empty, Ingress paths start with `/`, a Binding subject is non-empty and not `*`, and object and reference names — `metadata.name`, `metadata.owner.name`, `metadata.dependsOn[i].name` — and label and selector keys — `metadata.labels`, `spec.nodeSelector`, Deployment/Service `spec.selector`, `spec.template.labels` — are DNS labels: 1–63 chars of `[a-z0-9-]`, starting and ending with an alphanumeric; and those same label and selector maps hold at most 64 entries with each value at most 4096 bytes, counted in UTF-8 bytes exactly as fleetr-api counts them — KCL `len` counts code points, so the check adds the extra bytes of non-ASCII code points). The remaining semantic rules (selector/template cross-field matching, dependsOn cycles) stay in fleetr-api validation, which the server always re-runs.
- The nine top-level schemas (Node, Pod, Deployment, Service, Ingress, Volume, VolumeClaim, Role and Binding) carry a fixed `kind` attribute, so evaluated output says which kind each object is. It is not part of the API object; strip it before parsing.

Evaluate with `disable_none: true` so unset optional attributes are omitted from the JSON. Verified once on 2026-12-12 with the pinned KCL from `poc/kcl`, when the schema covered fewer kinds: a full Deployment and Node evaluate and the JSON parses and validates as fleetr-api types; wrong types, out-of-range integers, missing required attributes, two probe variants, unknown kinds and unknown attributes are each reported with a location. That dated check did not cover the kinds added since; `tests/kcl_round_trip.rs` is the current in-tree evaluation coverage.

Editor completion, `import fleetr` and multi-file manifests were verified on 2026-12-15 against the pinned KCL (v0.13.3); see [docs/kcl-ergonomics.md](docs/kcl-ergonomics.md) for method, results and limits. In short: `import fleetr` and multi-file manifests work (the schema must be on disk as `fleetr/fleetr.k` plus a `kcl.mod`), and `kcl-language-server` completes attributes of typed literals but not of untyped nested literals or after `fleetr.`. Not yet checked in a real editor (manual steps are in the doc); `tests/lsp_completion.rs` drives the server headlessly (`cargo test --test lsp_completion -- --ignored`, needs `KCL_LANGUAGE_SERVER`).
