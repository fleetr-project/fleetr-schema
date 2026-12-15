# KCL ergonomics: `import fleetr`, multi-file manifests, editor completion

Date: 2026-12-15. KCL pinned at tag `v0.13.3` (`kcl-api`, see `Cargo.toml`). Environment: Linux x86_64 cloud VM.
Closes the three hypotheses left open by `docs/poc-kcl.md` in the integration repo and by this README.

| # | Hypothesis | Result |
|---|---|---|
| 1 | A manifest can `import fleetr` instead of having the schema silently in scope | **Confirmed**, but the schema must exist on disk |
| 2 | A manifest split over several files evaluates as one program, with per-file error locations | **Confirmed** |
| 3 | `kcl-language-server` completes attributes from the generated schema | **Confirmed with limits** (works for typed literals; see below) |

## 1. `import fleetr`

**Method.** `tests/kcl_ergonomics.rs` writes the checked-in `fleetr.k` plus a manifest to a scratch directory, evaluates it with `kcl-api` (`work_dir` set, `k_filename_list` naming real files), and compares the JSON with today's in-scope form (schema text prepended to an in-memory manifest, as fleetr-ctl does).

**Result.**
- `import fleetr` then `fleetr.Deployment { ... }` evaluates to JSON equal to the in-scope form (`import_fleetr_matches_in_scope_form`). Two layouts work in the evaluator:
  - flat: `fleetr.k` next to the manifest;
  - package directory: `fleetr/fleetr.k` plus a `kcl.mod` (`import_fleetr_from_package_dir_with_kcl_mod`). **Use this one**: it is also the layout the language server needs (section 3).
- Type errors in the manifest are located in the manifest file (`import_fleetr_reports_type_errors_in_the_manifest`).
- The embedded loader resolves imports **from disk only**. With no `fleetr.k` on disk, `import fleetr` fails (`import_fleetr_fails_without_the_package_on_disk`); passing the schema through `k_code_list` does not make it importable. So the import form cannot be done purely in memory.
- `fleetr.k` generation is unchanged; no extra generated file is needed. The `kcl.mod` is a fixed three-field file.

**What fleetr-ctl would have to do** (proposed follow-up Issue in fleetr-project/fleetr-ctl, not done here): before evaluating, materialise a directory containing `fleetr/fleetr.k` (from `fleetr_schema`'s embedded text) and a `kcl.mod`, set `work_dir` to it, and evaluate the user's real manifest files by path instead of prepending the schema. Manifests then say `import fleetr` and use `fleetr.Deployment`. Keep accepting un-imported manifests for one release (prepend the schema when the manifest has no `import fleetr`) so existing manifests keep working. Remove the `shortcut:` comment in `src/kcl.rs`. Cost to measure: one scratch directory per evaluation (a cache dir keyed by schema hash avoids rewriting). Note also that evaluation already creates `~/.kcl/kpm` (poc-kcl.md).

## 2. Multi-file manifests

**Method.** `multi_file_manifest_is_one_program` evaluates `common.k` (shared `labels`, `image`, plus the schema) and `objects.k` (the objects) in one `exec_program` call with `k_filename_list = [common.k, objects.k]` and in-memory `k_code_list`. `multi_file_on_disk_with_import` does the same from disk with `import fleetr`.

**Result.**
- Top-level variables of the first file are visible in the second; the two files evaluate as one package and the output is one JSON object.
- A type error in the second file (`replicas = "two"`) is reported against `objects.k` with `expected int`, so the file name in diagnostics is the one passed in `k_filename_list`.
- Quirk (same as poc-kcl.md): a type error comes back as `Err`, a `check:` failure as `Ok` with a non-empty `err_message`; the tests' wrapper treats both as failure.
- Hypothesis, not probed: file order in `k_filename_list` does not matter for top-level names. Verify by swapping the two files in `multi_file_manifest_is_one_program`.

## 3. Editor completion (`kcl-language-server`)

**Method.** The server is not a crate we can link, so `tests/lsp_completion.rs` (ignored by default) spawns the binary named by `KCL_LANGUAGE_SERVER` and speaks JSON-RPC over stdio: `initialize`, `didOpen` of a manifest, then `textDocument/completion` at a cursor position inside a literal. Build the binary from the pinned tag: copy `~/.cargo/git/checkouts/kcl-*/<rev>` (or `git clone --branch v0.13.3 https://github.com/kcl-lang/kcl`) and run `cargo build -p kcl-language-server`. (`cargo install --git ... --tag v0.13.3 kcl-language-server` failed here with "package ... is a member of the wrong workspace"; the in-tree build worked, about 1 minute.) Run:

```bash
KCL_LANGUAGE_SERVER=/path/to/kcl-language-server cargo test --test lsp_completion -- --ignored
```

Workspace layout used: `kcl.mod` and `fleetr/fleetr.k` at the root, manifests beside them.

**Result** (server built from tag `v0.13.3`, driven headlessly, 2026-12-15):

| Cursor position | Offered |
|---|---|
| inside `d = fleetr.Deployment { | }` | `kind`, `metadata`, `spec`, `status` (plus `fleetr`) |
| inside an explicitly typed nested literal `spec = fleetr.DeploymentSpec { replicas = 1 | }` | `replicas`, `selector`, `template` (plus `fleetr`) |
| inside an untyped nested literal `spec = { | }` or `metadata = { | }` | nothing |
| after `fleetr.` (member of the imported package) | nothing |

Limits and quirks:
- Completion needs the **package directory + `kcl.mod` layout**. With the flat layout (`fleetr.k` beside the manifest, no `kcl.mod`) the import form got no completions; the same flat layout without `import` (schema names in scope because both files share a package) offered `kind`, `metadata`, `spec`, `status`.
- Nested literals complete only when written with their schema name (`fleetr.DeploymentSpec {`); the server does not infer the type from the parent attribute. `fleetr.` member completion offered nothing, so users must know the schema names (or hover/go-to-definition, not probed).
- In one session, the second document opened got no completions in our runs, so the test starts one server per probe. Hypothesis: the package with the first, incomplete document fails analysis and the cache is not refreshed; verify by sending `didChange`/`didClose` between documents.

**Manual check** (for a real editor, not run here): install the KCL plugin for the editor, open a directory laid out as above, open a file containing `import fleetr` and `d = fleetr.Deployment {` and press the completion shortcut on the empty line inside the braces; expect `metadata` and `spec`.

## Follow-ups
- fleetr-ctl: materialise the importable package and evaluate real files (section 1). To be filed as an Issue there.
- Not done here (out of scope): `ctl validate/render`, editor plugin packaging, bumping KCL.
