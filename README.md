# fleetr-schema

KCL schema generation from the Rust resource types.

Part of [fleetr](https://github.com/fleetr-project/fleetr). Goals, rules and the task queue live in the integration repo:
[GOAL.md](https://github.com/fleetr-project/fleetr/blob/main/GOAL.md), [RULES.md](https://github.com/fleetr-project/fleetr/blob/main/RULES.md), [Issues](https://github.com/fleetr-project/fleetr/issues).

Run the quality gate with `bash scripts/check.sh`.

## The schema
`fleetr.k` is the KCL schema for Node, Pod and Deployment (decision: KCL, see `docs/poc-kcl.md` in the integration repo). It is generated from the fleetr-api Rust types and checked in; a test fails when it is stale. Regenerate with:

```bash
cargo run -q > fleetr.k
```

How it is derived:
- Field names, nesting and enum variants come from tracing the serde shape of the types (`serde-reflection`), so `rename_all` is honored.
- A field is optional (`name?:`) when it is an `Option` or when serde accepts the type's `Default` JSON without it (`#[serde(default)]`).
- Unit enums become literal union types (`type Kind = "Node" | "Pod" | "Deployment"`). `Probe` (externally tagged) becomes one optional attribute per variant plus a check that exactly one is set.
- Unsigned integers get range checks. Semantic rules (DNS names, selectors, dependsOn cycles) stay in fleetr-api validation, which the server always re-runs.
- `Node`, `Pod` and `Deployment` carry a fixed `kind` attribute, so evaluated output says which kind each object is. It is not part of the API object; strip it before parsing.

Evaluate with `disable_none: true` so unset optional attributes are omitted from the JSON. Verified once on 2026-12-12 with the pinned KCL from `poc/kcl`: a full Deployment and Node evaluate and the JSON parses and validates as fleetr-api types; wrong types, out-of-range integers, missing required attributes, two probe variants, unknown kinds and unknown attributes are each reported with a location.

Editor completion, `import fleetr` and multi-file manifests were verified against the pinned KCL (v0.13.3); see [docs/kcl-ergonomics.md](docs/kcl-ergonomics.md) for method, results and limits. In short: `import fleetr` and multi-file manifests work (the schema must be on disk as `fleetr/fleetr.k` plus a `kcl.mod`), and `kcl-language-server` completes attributes of typed literals but not of untyped nested literals or after `fleetr.`. Not yet checked in a real editor (manual steps are in the doc); `tests/lsp_completion.rs` drives the server headlessly (`cargo test --test lsp_completion -- --ignored`, needs `KCL_LANGUAGE_SERVER`).
