//! KCL schema generation from the Rust resource types.
//!
//! [`generate`] traces the serde shape of the fleetr-api types with
//! `serde-reflection` (field names after `rename_all`, enum variants, nesting)
//! and renders `fleetr.k`. Whether a field may be omitted cannot be traced, so
//! it is probed: drop the field from the type's `Default` JSON and see whether
//! serde still accepts it. The checked-in `fleetr.k` is compared with
//! [`generate`] by a test, so the schema cannot drift from the types.

use fleetr_api::policy::{PolicyKind, Rule, Scope, Subject, Verb};
use fleetr_api::types::{
    AccessMode, AnalysisSpec, Binding, BindingSpec, Condition, Container, ContainerStatus,
    Deployment, DeploymentRollbackStatus, DeploymentSpec, DeploymentStatus, Endpoint, Ingress,
    IngressRule, IngressSpec, Kind, Node, NodeConditionsReport, NodeSpec, NodeStatus, ObjectMeta,
    Pod, PodPhase, PodSpec, PodStatus, PodTemplate, Probe, Protocol, ReplicaSyncState, Resources,
    RestartPolicy, Role, RoleSpec, RolloutSpec, ScaleToZero, Service, ServiceActivity,
    ServiceActivityReport, ServicePort, ServiceSpec, ServiceStatus, Volume, VolumeClaim,
    VolumeClaimSpec, VolumeReplicaStatus, VolumeSpec, VolumeStatus,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_reflection::{
    ContainerFormat, Format, Named, Registry, Samples, Tracer, TracerConfig, VariantFormat,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// Top-level resources. Each gets a `kind` attribute so an evaluated manifest
/// says which kind every object is (the canonical JSON itself has no `kind`).
const ROOTS: [&str; 9] = [
    "Node",
    "Pod",
    "Deployment",
    "Service",
    "Ingress",
    "Volume",
    "VolumeClaim",
    "Role",
    "Binding",
];

/// Struct types without `Default`: every non-`Option` field is required.
const NO_DEFAULT: [&str; 3] = ["DependsOn", "OwnerRef", "VolumeClaim"];

/// Fields of `T` that serde accepts being absent.
fn omittable<T: Default + Serialize + DeserializeOwned>() -> BTreeSet<String> {
    omittable_from::<T>(serde_json::to_value(T::default()).expect("resource types serialize"))
}

/// Like [`omittable`] for a type without `Default`: `full` is a valid value with every field set.
fn omittable_from<T: DeserializeOwned>(full: serde_json::Value) -> BTreeSet<String> {
    let obj = full.as_object().expect("struct serializes to an object");
    obj.keys()
        .filter(|k| {
            let mut o = obj.clone();
            o.remove(*k);
            serde_json::from_value::<T>(o.into()).is_ok()
        })
        .cloned()
        .collect()
}

/// Omittable fields per struct name, for every struct that has `Default`.
fn omittable_fields() -> BTreeMap<&'static str, BTreeSet<String>> {
    BTreeMap::from([
        ("AnalysisSpec", omittable::<AnalysisSpec>()),
        ("Container", omittable::<Container>()),
        ("ContainerStatus", omittable::<ContainerStatus>()),
        ("Deployment", omittable::<Deployment>()),
        ("DeploymentSpec", omittable::<DeploymentSpec>()),
        ("DeploymentStatus", omittable::<DeploymentStatus>()),
        (
            "DeploymentRollbackStatus",
            omittable::<DeploymentRollbackStatus>(),
        ),
        ("Node", omittable::<Node>()),
        ("NodeSpec", omittable::<NodeSpec>()),
        ("NodeStatus", omittable::<NodeStatus>()),
        ("NodeConditionsReport", omittable::<NodeConditionsReport>()),
        ("ObjectMeta", omittable::<ObjectMeta>()),
        ("Pod", omittable::<Pod>()),
        ("PodSpec", omittable::<PodSpec>()),
        ("PodStatus", omittable::<PodStatus>()),
        ("PodTemplate", omittable::<PodTemplate>()),
        ("Resources", omittable::<Resources>()),
        ("RolloutSpec", omittable::<RolloutSpec>()),
        (
            "ScaleToZero",
            omittable_from::<ScaleToZero>(scale_to_zero_sample()),
        ),
        ("Service", omittable::<Service>()),
        ("ServiceSpec", omittable::<ServiceSpec>()),
        ("ServiceStatus", omittable::<ServiceStatus>()),
        (
            "ServiceActivityReport",
            omittable::<ServiceActivityReport>(),
        ),
        ("ServiceActivity", omittable::<ServiceActivity>()),
        ("ServicePort", omittable::<ServicePort>()),
        ("Endpoint", omittable::<Endpoint>()),
        ("Ingress", omittable::<Ingress>()),
        ("IngressSpec", omittable::<IngressSpec>()),
        ("IngressRule", omittable::<IngressRule>()),
        (
            "VolumeClaimSpec",
            omittable_from::<VolumeClaimSpec>(volume_claim_spec_sample()),
        ),
        (
            "VolumeSpec",
            omittable_from::<VolumeSpec>(volume_spec_sample()),
        ),
        ("Volume", omittable_from::<Volume>(volume_sample())),
        ("VolumeStatus", omittable::<VolumeStatus>()),
        ("VolumeReplicaStatus", omittable::<VolumeReplicaStatus>()),
        ("Role", omittable::<Role>()),
        ("RoleSpec", omittable::<RoleSpec>()),
        ("Rule", omittable_from::<Rule>(rule_sample())),
        ("Binding", omittable_from::<Binding>(binding_sample())),
        (
            "BindingSpec",
            omittable_from::<BindingSpec>(binding_spec_sample()),
        ),
    ])
}

/// A valid `VolumeSpec` with every field set (the types have no `Default`).
/// A valid `ScaleToZero` with every field set (the type has no `Default`:
/// `idleAfterSeconds` is required when the block is present).
fn scale_to_zero_sample() -> serde_json::Value {
    serde_json::to_value(ScaleToZero {
        idle_after_seconds: 300,
        wake_replicas: 1,
    })
    .expect("resource types serialize")
}

/// A valid `Volume` with every field set (the type has no `Default`:
/// `spec` is required, `status` is serde-default).
fn volume_sample() -> serde_json::Value {
    serde_json::to_value(Volume {
        metadata: ObjectMeta::default(),
        spec: VolumeSpec {
            size_bytes: 1,
            replicas: 3,
            access_mode: AccessMode::ReadWriteOnce,
            nodes: None,
        },
        status: VolumeStatus::default(),
    })
    .expect("resource types serialize")
}

fn volume_spec_sample() -> serde_json::Value {
    serde_json::to_value(VolumeSpec {
        size_bytes: 1,
        replicas: 3,
        access_mode: AccessMode::ReadWriteOnce,
        nodes: Some(vec!["a".into(), "b".into(), "c".into()]),
    })
    .expect("resource types serialize")
}

/// A valid `VolumeClaimSpec` with every field set.
fn volume_claim_spec_sample() -> serde_json::Value {
    serde_json::to_value(VolumeClaimSpec {
        size_bytes: 1,
        access_mode: AccessMode::ReadWriteOnce,
        volume_name: Some("v".into()),
    })
    .expect("resource types serialize")
}

/// A valid `Rule` with every field set (the type has no `Default`).
fn rule_sample() -> serde_json::Value {
    serde_json::to_value(Rule {
        verbs: vec![Verb::Get],
        kinds: vec![PolicyKind::Pod],
        scope: Scope::Names(vec!["web".into()]),
        history: true,
    })
    .expect("resource types serialize")
}

/// A valid `BindingSpec` with every field set (the type has no `Default`).
fn binding_spec_sample() -> serde_json::Value {
    serde_json::to_value(BindingSpec {
        subject: Subject::Exact("alice".into()),
        roles: vec!["reader".into()],
    })
    .expect("resource types serialize")
}

/// A valid `Binding` with every field set (the type has no `Default`).
fn binding_sample() -> serde_json::Value {
    serde_json::to_value(Binding {
        metadata: ObjectMeta {
            name: "alice-reader".into(),
            ..Default::default()
        },
        spec: BindingSpec {
            subject: Subject::Exact("alice".into()),
            roles: vec!["reader".into()],
        },
    })
    .expect("resource types serialize")
}

fn registry() -> Registry {
    let mut tracer = Tracer::new(TracerConfig::default());
    // A nested enum is only traced one variant at a time; tracing it directly
    // covers all variants. A new enum shows up as `MissingVariants` below.
    tracer.trace_simple_type::<Kind>().expect("trace Kind");
    tracer
        .trace_simple_type::<Condition>()
        .expect("trace Condition");
    tracer
        .trace_simple_type::<PodPhase>()
        .expect("trace PodPhase");
    tracer
        .trace_simple_type::<RestartPolicy>()
        .expect("trace RestartPolicy");
    tracer.trace_simple_type::<Probe>().expect("trace Probe");
    tracer
        .trace_simple_type::<AccessMode>()
        .expect("trace AccessMode");
    tracer
        .trace_simple_type::<ReplicaSyncState>()
        .expect("trace ReplicaSyncState");
    tracer
        .trace_simple_type::<Protocol>()
        .expect("trace Protocol");
    tracer.trace_simple_type::<Verb>().expect("trace Verb");
    tracer
        .trace_simple_type::<PolicyKind>()
        .expect("trace PolicyKind");
    tracer.trace_simple_type::<Node>().expect("trace Node");
    tracer.trace_simple_type::<Pod>().expect("trace Pod");
    tracer
        .trace_simple_type::<Deployment>()
        .expect("trace Deployment");
    tracer
        .trace_simple_type::<Service>()
        .expect("trace Service");
    tracer
        .trace_simple_type::<Ingress>()
        .expect("trace Ingress");
    tracer.trace_simple_type::<Volume>().expect("trace Volume");
    tracer
        .trace_simple_type::<VolumeClaim>()
        .expect("trace VolumeClaim");
    // Role/Binding cannot be traced by deserialization: `Scope`'s untagged
    // hand-written deserializer calls `deserialize_any`, which the tracer
    // does not support. Trace sample values by serialization instead; the
    // struct literals below fail to compile if fleetr-api adds a field, so
    // the schema cannot silently drift. The sample rule uses scope `all`
    // (a string); the `names` form is the hand-written `Scope` type above.
    let mut samples = Samples::new();
    tracer
        .trace_value(
            &mut samples,
            &Role {
                metadata: ObjectMeta::default(),
                spec: RoleSpec {
                    rules: vec![Rule {
                        verbs: vec![Verb::Get],
                        kinds: vec![PolicyKind::Pod],
                        scope: Scope::All,
                        history: true,
                    }],
                },
            },
        )
        .expect("trace Role");
    tracer
        .trace_value(
            &mut samples,
            &Binding {
                metadata: ObjectMeta::default(),
                spec: BindingSpec {
                    subject: Subject::Exact("alice".into()),
                    roles: vec!["reader".into()],
                },
            },
        )
        .expect("trace Binding");
    tracer.registry().expect("all enum variants traced")
}

/// Render `fleetr.k`. Panics on a serde shape it has no KCL mapping for, so a
/// new kind of field fails the staleness test instead of being dropped.
pub fn generate() -> String {
    let reg = registry();
    let omit = omittable_fields();
    let (mut seen, mut order) = (BTreeSet::new(), Vec::new());
    for root in ROOTS {
        visit(&reg, root, &mut seen, &mut order);
    }
    let mut out = String::from(
        "# Code generated by fleetr-schema from the fleetr-api Rust types. DO NOT EDIT.\n\
         # Regenerate with `cargo run -q > fleetr.k` in fleetr-schema.\n\
         \n\
         import regex\n",
    );
    for name in order {
        out.push('\n');
        if let Some((_, def)) = FIELD_TYPE_DEFS.iter().find(|(before, _)| *before == name) {
            out.push_str(def);
        }
        match &reg[&name] {
            ContainerFormat::Struct(fields) => {
                let optional = match omit.get(name.as_str()) {
                    Some(o) => o.clone(),
                    None if NO_DEFAULT.contains(&name.as_str()) => BTreeSet::new(),
                    None => panic!("{name}: add it to omittable_fields() or NO_DEFAULT"),
                };
                let kind = ROOTS.contains(&name.as_str()).then_some(name.as_str());
                render_struct(&mut out, &name, fields, &optional, kind);
            }
            ContainerFormat::Enum(variants) => render_enum(&mut out, &name, variants),
            other => panic!("{name}: no KCL mapping for {other:?}"),
        }
    }
    out
}

/// Post-order walk: a schema is emitted after every schema it references.
fn visit(reg: &Registry, name: &str, seen: &mut BTreeSet<String>, order: &mut Vec<String>) {
    if !seen.insert(name.to_string()) {
        return;
    }
    let mut refs = Vec::new();
    match &reg[name] {
        ContainerFormat::Struct(fields) => {
            fields.iter().for_each(|f| type_refs(&f.value, &mut refs))
        }
        ContainerFormat::Enum(vs) => {
            for v in vs.values() {
                if let VariantFormat::Struct(fields) = &v.value {
                    fields.iter().for_each(|f| type_refs(&f.value, &mut refs));
                }
            }
        }
        _ => {}
    }
    for r in refs {
        visit(reg, &r, seen, order);
    }
    order.push(name.to_string());
}

fn type_refs(f: &Format, out: &mut Vec<String>) {
    match f {
        Format::TypeName(n) => out.push(n.clone()),
        Format::Option(f) | Format::Seq(f) => type_refs(f, out),
        Format::Map { key, value } => {
            type_refs(key, out);
            type_refs(value, out);
        }
        _ => {}
    }
}

/// KCL type of a serde format, and the range check for unsigned integers.
fn kcl_type(f: &Format) -> (String, Option<&'static str>) {
    match f {
        Format::Str => ("str".into(), None),
        Format::Bool => ("bool".into(), None),
        Format::F32 | Format::F64 => ("float".into(), None),
        Format::I8 | Format::I16 | Format::I32 | Format::I64 => ("int".into(), None),
        Format::U8 => ("int".into(), Some("0 <= {} <= 255")),
        Format::U16 => ("int".into(), Some("0 <= {} <= 65535")),
        Format::U32 | Format::U64 => ("int".into(), Some("{} >= 0")),
        Format::TypeName(n) => (n.clone(), None),
        Format::Seq(f) => (format!("[{}]", kcl_type(f).0), None),
        Format::Map { key, value } if **key == Format::Str => {
            (format!("{{str:{}}}", kcl_type(value).0), None)
        }
        other => panic!("no KCL mapping for {other:?}"),
    }
}

/// KCL keywords that need the `$` escape when used as attribute names.
const KEYWORDS: [&str; 26] = [
    "all", "and", "any", "as", "assert", "check", "elif", "else", "False", "filter", "for", "if",
    "import", "in", "is", "lambda", "map", "mixin", "None", "not", "or", "protocol", "rule",
    "schema", "True", "type",
];

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) {
        format!("${name}")
    } else {
        name.to_string()
    }
}

/// Per-field range checks that replace the generic mapping, mirroring
/// fleetr-api `src/types.rs` validation verbatim: port 0 is rejected, and
/// the numeric caps are `MAX_CPU_MILLIS` (1_000_000) and `MAX_BYTES`
/// (1 << 50) on `Resources` (a container's `resources` and a Node's
/// `spec.capacity` share the schema) and on `Volume`/`VolumeClaim`
/// `spec.sizeBytes` (0 is also rejected there, as `Empty`),
/// `MIN_IDLE_AFTER_SECONDS`..=`MAX_IDLE_AFTER_SECONDS` (5..=86_400) on
/// `ScaleToZero.idleAfterSeconds`, and on every probe variant
/// `MAX_PROBE_PERIOD_MS` / `MAX_PROBE_TIMEOUT_MS` (86_400_000) and
/// `MAX_PROBE_THRESHOLD` (1_000), each at least 1 when present
/// (`validate_probe_field`). The status-only caps (`MAX_ENDPOINTS`,
/// `MAX_ACTIVITY_SERVICES`, `MAX_VOLUME_STATUS_REPLICAS`,
/// `MAX_ROLLBACK_BREACH_TIMES`) are not mirrored: manifests do not write
/// status.
const FIELD_CHECKS: [(&str, &str, &str); 22] = [
    ("ProbeTcp", "port", "1 <= {} <= 65535"),
    ("ProbeHttp", "port", "1 <= {} <= 65535"),
    ("ServicePort", "port", "1 <= {} <= 65535"),
    ("ServicePort", "targetPort", "1 <= {} <= 65535"),
    ("IngressRule", "backendPort", "1 <= {} <= 65535"),
    ("Resources", "cpuMillis", "0 <= {} <= 1000000"),
    ("Resources", "memoryBytes", "0 <= {} <= 1125899906842624"),
    ("VolumeSpec", "sizeBytes", "1 <= {} <= 1125899906842624"),
    (
        "VolumeClaimSpec",
        "sizeBytes",
        "1 <= {} <= 1125899906842624",
    ),
    ("ScaleToZero", "idleAfterSeconds", "5 <= {} <= 86400"),
    ("ProbeTcp", "periodMs", "1 <= {} <= 86400000"),
    ("ProbeTcp", "timeoutMs", "1 <= {} <= 86400000"),
    ("ProbeTcp", "successThreshold", "1 <= {} <= 1000"),
    ("ProbeTcp", "failureThreshold", "1 <= {} <= 1000"),
    ("ProbeHttp", "periodMs", "1 <= {} <= 86400000"),
    ("ProbeHttp", "timeoutMs", "1 <= {} <= 86400000"),
    ("ProbeHttp", "successThreshold", "1 <= {} <= 1000"),
    ("ProbeHttp", "failureThreshold", "1 <= {} <= 1000"),
    ("ProbeExec", "periodMs", "1 <= {} <= 86400000"),
    ("ProbeExec", "timeoutMs", "1 <= {} <= 86400000"),
    ("ProbeExec", "successThreshold", "1 <= {} <= 1000"),
    ("ProbeExec", "failureThreshold", "1 <= {} <= 1000"),
];

/// Extra checks that fleetr-api validation enforces and no field type expresses.
/// fleetr-api rejects an empty exec command (`validate_probe`), an empty container list
/// (`validate_pod_spec`), an empty Service selector or port list, and an empty Ingress
/// rule list with `Reason::Empty`; an Ingress rule path must start with `/`.
/// Object and reference names must be DNS labels (`is_dns_label` in fleetr-api:
/// 1-63 chars of `[a-z0-9-]`, starting and ending with an alphanumeric); the
/// regex below is that rule verbatim, so it never rejects a name the server
/// accepts. Label and selector keys use the same rule server-side
/// (`validate_labels` in fleetr-api, called on `metadata.labels`,
/// `spec.nodeSelector`, Deployment/Service `spec.selector`, and
/// `spec.template.labels`), mirrored below by iterating the map keys; the
/// optional maps are guarded so an absent field or empty map passes, exactly
/// as the server accepts them. (`all` is a KCL keyword, so the check counts
/// the keys that fail instead.) The same maps also mirror `validate_labels`'
/// caps: at most 64 entries (`MAX_MAP_ENTRIES`) and each value at most 4096
/// bytes (`MAX_STRING_LEN`). KCL `len` counts Unicode code points, not UTF-8
/// bytes, so the value check adds one per code point at or above U+0080,
/// U+0800 and U+10000 (counted by deleting the lower range with
/// `regex.replace`); that sum is the exact UTF-8 byte length, so a non-ASCII
/// value is accepted exactly when the server accepts it. The list-length and
/// replica caps below mirror fleetr-api `src/types.rs` validation verbatim:
/// `MAX_CONTAINERS` (64, `PodSpec.containers`, which a Deployment template
/// also uses), `MAX_DEPENDS_ON` (64, `metadata.dependsOn`),
/// `MAX_VOLUME_CLAIMS` (64, `PodSpec.volumeClaims`), `MAX_COMMAND_ARGS`
/// (256, `Container.command` and the exec probe `command`; there is no
/// separate args field), `MAX_SERVICE_PORTS` (64, `ServiceSpec.ports`),
/// `MAX_INGRESS_RULES` (64, `IngressSpec.rules`), and `MAX_REPLICAS`
/// (10000, `DeploymentSpec.replicas`, negative also rejected). Optional
/// lists are guarded so an absent field passes, exactly as the server
/// accepts absence. Status-side capped lists (containerStatuses,
/// endpoints, Volume status replicas, rollback breach times, Node activity
/// services) and the `Container.env` map cap are not mirrored here.
const DNS_LABEL_CHECK: &str = "regex.match(name, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")";
/// Value byte-length cap for one label/selector map field (see above).
macro_rules! label_value_cap {
    ($map:literal, $guard:literal) => {
        concat!(
            "len([k for k in ",
            $map,
            " if len(",
            $map,
            "[k]) + len(regex.replace(",
            $map,
            "[k], \"[\\u0000-\\u007f]\", \"\")) + len(regex.replace(",
            $map,
            "[k], \"[\\u0000-\\u07ff]\", \"\")) + len(regex.replace(",
            $map,
            "[k], \"[\\u0000-\\uffff]\", \"\")) > 4096]) == 0",
            $guard
        )
    };
}

const EXTRA_CHECKS: [(&str, &str); 37] = [
    ("ObjectMeta", DNS_LABEL_CHECK),
    ("OwnerRef", DNS_LABEL_CHECK),
    ("DependsOn", DNS_LABEL_CHECK),
    ("ProbeHttp", "path.startswith(\"/\")"),
    ("ProbeExec", "len(command) > 0"),
    ("PodSpec", "len(containers) > 0"),
    ("ServiceSpec", "len(selector) > 0"),
    ("ServiceSpec", "len(ports) > 0"),
    ("IngressSpec", "len(rules) > 0"),
    ("IngressRule", "path.startswith(\"/\") if path"),
    // fleetr-api rejects a rule with no verbs, a binding with no roles, and
    // an empty or pattern (`*`) subject on a stored write: pattern subjects
    // exist only in the seeded system binding (docs/rbac.md section 1), so a
    // manifest must not be able to declare one.
    ("Rule", "len(verbs) > 0"),
    ("BindingSpec", "len(roles) > 0"),
    ("BindingSpec", "len(subject) > 0"),
    ("BindingSpec", "\"*\" not in subject"),
    // Label/selector keys are DNS labels (see above): one check per map
    // field `validate_labels` covers, guarded where the field is optional.
    (
        "ObjectMeta",
        "len([k for k in labels if not regex.match(k, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")]) == 0 if labels",
    ),
    (
        "PodSpec",
        "len([k for k in nodeSelector if not regex.match(k, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")]) == 0 if nodeSelector",
    ),
    (
        "DeploymentSpec",
        "len([k for k in selector if not regex.match(k, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")]) == 0",
    ),
    (
        "PodTemplate",
        "len([k for k in labels if not regex.match(k, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")]) == 0 if labels",
    ),
    (
        "ServiceSpec",
        "len([k for k in selector if not regex.match(k, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")]) == 0",
    ),
    // Entry-count and value byte-length caps on the same five maps,
    // guarded where the field is optional (see above).
    ("ObjectMeta", "len(labels) <= 64 if labels"),
    (
        "ObjectMeta",
        label_value_cap!("labels", " if labels"),
    ),
    ("PodSpec", "len(nodeSelector) <= 64 if nodeSelector"),
    (
        "PodSpec",
        label_value_cap!("nodeSelector", " if nodeSelector"),
    ),
    ("DeploymentSpec", "len(selector) <= 64"),
    ("DeploymentSpec", label_value_cap!("selector", "")),
    ("PodTemplate", "len(labels) <= 64 if labels"),
    (
        "PodTemplate",
        label_value_cap!("labels", " if labels"),
    ),
    ("ServiceSpec", "len(selector) <= 64"),
    ("ServiceSpec", label_value_cap!("selector", "")),
    // List-length and replica caps (see above), guarded where optional.
    ("ObjectMeta", "len(dependsOn) <= 64 if dependsOn"),
    ("PodSpec", "len(containers) <= 64"),
    ("PodSpec", "len(volumeClaims) <= 64 if volumeClaims"),
    ("Container", "len(command) <= 256 if command"),
    ("ProbeExec", "len(command) <= 256"),
    ("ServiceSpec", "len(ports) <= 64"),
    ("IngressSpec", "len(rules) <= 64"),
    ("DeploymentSpec", "0 <= replicas <= 10000"),
];

/// Field types that replace the traced format. `Scope` and `Subject` have
/// hand-written serde impls (a scope is `"all"`, `"self"`, or
/// `{"names": [..]}`; a subject is a plain identity string), so tracing sees
/// only a string and would lose the names form. Their KCL definitions are
/// emitted by [`generate`] just before the first schema that uses them.
const FIELD_TYPES: [(&str, &str, &str); 2] = [
    ("Rule", "scope", "Scope"),
    ("BindingSpec", "subject", "Subject"),
];

/// Hand-written KCL for the `Scope`/`Subject` field types, keyed by the
/// schema before which each definition must appear.
const FIELD_TYPE_DEFS: [(&str, &str); 2] = [
    (
        "Rule",
        "schema ScopeNames:\n    names: [str]\n\n    check:\n        len(names) > 0\n\ntype Scope = \"all\" | \"self\" | ScopeNames\n\n",
    ),
    ("BindingSpec", "type Subject = str\n\n"),
];

fn render_struct(
    out: &mut String,
    name: &str,
    fields: &[Named<Format>],
    optional: &BTreeSet<String>,
    kind: Option<&str>,
) {
    writeln!(out, "schema {name}:").unwrap();
    if let Some(k) = kind {
        writeln!(out, "    kind: \"{k}\" = \"{k}\"").unwrap();
    }
    let mut checks = Vec::new();
    for f in fields {
        let (inner, opt) = match &f.value {
            Format::Option(inner) => (&**inner, true),
            other => (other, optional.contains(&f.name)),
        };
        let (mut ty, mut range) = kcl_type(inner);
        if let Some((_, _, t)) = FIELD_TYPES
            .iter()
            .find(|(s, field, _)| *s == name && *field == f.name)
        {
            ty = t.to_string();
            range = None;
        }
        if let Some((_, _, r)) = FIELD_CHECKS
            .iter()
            .find(|(s, field, _)| *s == name && *field == f.name)
        {
            range = Some(r);
        }
        let id = ident(&f.name);
        writeln!(out, "    {id}{}: {ty}", if opt { "?" } else { "" }).unwrap();
        if let Some(r) = range {
            let c = r.replace("{}", &id);
            // An unset optional attribute is Undefined, not None. Guard on
            // Undefined, not truthiness: a present 0 must still be checked
            // (the server rejects e.g. `periodMs = 0` and port 0).
            checks.push(if opt {
                format!("{c} if {id} is not Undefined")
            } else {
                c
            });
        }
    }
    checks.extend(
        EXTRA_CHECKS
            .iter()
            .filter(|(s, _)| *s == name)
            .map(|(_, c)| c.to_string()),
    );
    if !checks.is_empty() {
        writeln!(out, "\n    check:").unwrap();
        for c in checks {
            writeln!(out, "        {c}").unwrap();
        }
    }
}

fn render_enum(out: &mut String, name: &str, variants: &BTreeMap<u32, Named<VariantFormat>>) {
    if variants.values().all(|v| v.value == VariantFormat::Unit) {
        let lits: Vec<String> = variants
            .values()
            .map(|v| format!("\"{}\"", v.name))
            .collect();
        writeln!(out, "type {name} = {}", lits.join(" | ")).unwrap();
        return;
    }
    // Externally tagged: `{"tcp": {...}}`, so one optional attribute per
    // variant and a check that exactly one is set.
    let mut attrs = Vec::new();
    for v in variants.values() {
        let VariantFormat::Struct(fields) = &v.value else {
            panic!(
                "{name}::{}: only all-unit or all-struct enums are mapped",
                v.name
            );
        };
        let mut chars = v.name.chars();
        let first = chars.next().expect("variant names are non-empty");
        let schema = format!("{name}{}{}", first.to_ascii_uppercase(), chars.as_str());
        render_struct(out, &schema, fields, &BTreeSet::new(), None);
        out.push('\n');
        attrs.push((ident(&v.name), schema));
    }
    writeln!(out, "schema {name}:").unwrap();
    for (id, schema) in &attrs {
        writeln!(out, "    {id}?: {schema}").unwrap();
    }
    let ids: Vec<&str> = attrs.iter().map(|(id, _)| id.as_str()).collect();
    writeln!(
        out,
        "\n    check:\n        len([v for v in [{}] if v]) == 1, \"set exactly one of {}\"",
        ids.join(", "),
        ids.join(", ")
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_in_schema_is_up_to_date() {
        assert!(
            include_str!("../fleetr.k") == generate(),
            "fleetr.k is stale: run `cargo run -q > fleetr.k` in fleetr-schema"
        );
    }

    #[test]
    fn readme_names_every_kind() {
        // The README once claimed three-kind coverage long after fleetr.k
        // grew to ten kinds; pin it to the `Kind` literals so adding a kind
        // without updating the README fails here.
        let schema = include_str!("../fleetr.k");
        let readme = include_str!("../README.md");
        let kind_line = schema
            .lines()
            .find(|l| l.starts_with("type Kind = "))
            .expect("fleetr.k has a Kind type");
        let kinds: Vec<&str> = kind_line.split('"').skip(1).step_by(2).collect();
        assert!(kinds.len() > 3, "Kind literals parsed: {kinds:?}");
        for kind in kinds {
            assert!(
                readme.contains(kind),
                "README.md does not name kind {kind} from fleetr.k"
            );
        }
    }

    #[test]
    fn omittable_follows_serde_defaults() {
        let o = omittable::<ObjectMeta>();
        let want = [
            "labels",
            "resourceVersion",
            "createRevision",
            "uid",
            "dependsOn",
            "owner",
        ];
        assert_eq!(o, want.iter().map(|s| s.to_string()).collect());
        // scaleToZero and rollout are serde-default (absent = disabled);
        // inside scaleToZero only wakeReplicas may be omitted
        // (fleetr-api#81), inside rollout only analysis (fleetr-api#108),
        // and every analysis field is required when the rule is present.
        assert_eq!(
            omittable::<DeploymentSpec>(),
            BTreeSet::from(["rollout".to_string(), "scaleToZero".to_string()])
        );
        assert_eq!(
            omittable::<RolloutSpec>(),
            BTreeSet::from(["analysis".to_string()])
        );
        assert_eq!(omittable::<AnalysisSpec>(), BTreeSet::new());
        // status.rollback (fleetr-api#149) is optional, and every field of
        // the rollback record itself defaults, so all of them are omittable.
        assert!(omittable::<DeploymentStatus>().contains("rollback"));
        assert_eq!(
            omittable::<DeploymentRollbackStatus>(),
            [
                "createRevision",
                "template",
                "revision",
                "previousRevision",
                "previousTemplate",
                "rolledBack",
                "stateRevision",
                "breachTimesMs",
                "decided",
                "actionEmitted",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        );
        assert_eq!(
            omittable_from::<ScaleToZero>(scale_to_zero_sample()),
            BTreeSet::from(["wakeReplicas".to_string()])
        );
        // containerStatuses is serde-default, so it stays optional in the schema;
        // ContainerStatus.name is required, restartCount may be omitted.
        assert_eq!(
            omittable::<PodStatus>(),
            BTreeSet::from([
                "phase".to_string(),
                "ready".to_string(),
                "containerStatuses".to_string(),
                "podIp".to_string()
            ])
        );
        assert_eq!(
            omittable::<ContainerStatus>(),
            BTreeSet::from(["restartCount".to_string()])
        );
        assert_eq!(
            omittable::<PodSpec>(),
            BTreeSet::from([
                "nodeName".to_string(),
                "nodeSelector".to_string(),
                "volumeClaims".to_string(),
                "hostNetwork".to_string(),
                "restartPolicy".to_string()
            ])
        );
        // Volume kinds: sizeBytes and accessMode are required, the rest may be omitted.
        assert_eq!(
            omittable_from::<VolumeSpec>(volume_spec_sample()),
            BTreeSet::from(["nodes".to_string(), "replicas".to_string()])
        );
        assert_eq!(
            omittable_from::<VolumeClaimSpec>(volume_claim_spec_sample()),
            BTreeSet::from(["volumeName".to_string()])
        );
    }

    #[test]
    fn volume_schema_shapes() {
        let k = generate();
        for want in [
            "type AccessMode = \"ReadWriteOnce\" | \"ReadWriteMany\"\n",
            "schema VolumeSpec:\n    sizeBytes: int\n    replicas?: int\n    accessMode: AccessMode\n    nodes?: [str]\n",
            "schema VolumeClaimSpec:\n    sizeBytes: int\n    accessMode: AccessMode\n    volumeName?: str\n",
            "type ReplicaSyncState = \"CatchingUp\" | \"InSync\" | \"Diverged\"\n",
            "schema VolumeReplicaStatus:\n    node: str\n    state?: ReplicaSyncState\n    generation?: int\n    corruptExtents?: int\n",
            "schema VolumeStatus:\n    ready?: bool\n    replicas?: [VolumeReplicaStatus]\n",
            "schema Volume:\n    kind: \"Volume\" = \"Volume\"\n    metadata: ObjectMeta\n    spec: VolumeSpec\n    status?: VolumeStatus\n",
            "schema VolumeClaim:\n    kind: \"VolumeClaim\" = \"VolumeClaim\"\n",
            "    volumeClaims?: [str]\n",
        ] {
            assert!(k.contains(want), "missing {want:?} in:\n{k}");
        }
    }

    #[test]
    fn service_schema_shapes() {
        let k = generate();
        for want in [
            "type Protocol = \"Tcp\" | \"Udp\"\n",
            "schema Service:\n    kind: \"Service\" = \"Service\"\n    metadata: ObjectMeta\n    spec: ServiceSpec\n    status?: ServiceStatus\n",
            "schema ServiceSpec:\n    selector: {str:str}\n    ports: [ServicePort]\n\n    check:\n        len(selector) > 0\n        len(ports) > 0\n        len([k for k in selector if not regex.match(k, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")]) == 0\n",
            "schema ServiceStatus:\n    clusterIp?: str\n    endpoints?: [Endpoint]\n",
            "schema Endpoint:\n    pod: str\n    ip: str\n    node?: str\n",
        ] {
            assert!(k.contains(want), "missing {want:?} in:\n{k}");
        }
        // ServicePort fields are serde-default, so the schema marks them
        // optional; the range check still rejects an out-of-range port.
        assert!(k.contains("schema ServicePort:\n"), "{k}");
        assert!(
            k.contains("1 <= port <= 65535 if port is not Undefined\n"),
            "{k}"
        );
        assert!(
            k.contains("1 <= targetPort <= 65535 if targetPort is not Undefined\n"),
            "{k}"
        );
    }

    #[test]
    fn ingress_schema_shapes() {
        let k = generate();
        for want in [
            "schema Ingress:\n    kind: \"Ingress\" = \"Ingress\"\n    metadata: ObjectMeta\n    spec: IngressSpec\n",
            "schema IngressSpec:\n    rules: [IngressRule]\n\n    check:\n        len(rules) > 0\n",
            "schema IngressRule:\n    host?: str\n    path?: str\n    backendService: str\n    backendPort?: int\n",
        ] {
            assert!(k.contains(want), "missing {want:?} in:\n{k}");
        }
        // backendPort is serde-default, so the schema marks it optional;
        // the range check still rejects port 0 when it is set.
        assert!(
            k.contains("1 <= backendPort <= 65535 if backendPort is not Undefined\n"),
            "{k}"
        );
        assert!(k.contains("path.startswith(\"/\") if path\n"), "{k}");
    }

    #[test]
    fn schema_shapes() {
        let k = generate();
        for want in [
            "type Kind = \"Node\" | \"Pod\" | \"Deployment\" | \"Service\" | \"Ingress\" | \"Lease\" | \"Volume\" | \"VolumeClaim\" | \"Role\" | \"Binding\"\n",
            "schema ScaleToZero:\n    idleAfterSeconds: int\n    wakeReplicas?: int\n\n    check:\n        5 <= idleAfterSeconds <= 86400\n",
            "    scaleToZero?: ScaleToZero\n",
            "schema DependsOn:\n    kind: Kind\n    name: str\n    condition: Condition\n\n    check:\n        regex.match(name, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")\n",
            "import regex\n",
            "schema Deployment:\n    kind: \"Deployment\" = \"Deployment\"\n    metadata: ObjectMeta\n    spec: DeploymentSpec\n    status?: DeploymentStatus\n",
            "schema DeploymentRollbackStatus:\n    createRevision?: int\n    template?: PodTemplate\n    revision?: int\n    previousRevision?: int\n    previousTemplate?: PodTemplate\n    rolledBack?: bool\n    stateRevision?: int\n    breachTimesMs?: [int]\n    decided?: bool\n    actionEmitted?: bool\n",
            "    rollback?: DeploymentRollbackStatus\n",
            "    replicas: int\n    selector: {str:str}\n",
            "    command?: [str]\n    env?: {str:str}\n",
            "    readiness?: Probe\n",
            "schema ProbeTcp:\n    port: int\n    periodMs?: int\n    timeoutMs?: int\n    successThreshold?: int\n    failureThreshold?: int\n\n    check:\n        1 <= port <= 65535\n        1 <= periodMs <= 86400000 if periodMs is not Undefined\n        1 <= timeoutMs <= 86400000 if timeoutMs is not Undefined\n        1 <= successThreshold <= 1000 if successThreshold is not Undefined\n        1 <= failureThreshold <= 1000 if failureThreshold is not Undefined\n",
            "schema ProbeHttp:\n    path: str\n    port: int\n    periodMs?: int\n    timeoutMs?: int\n    successThreshold?: int\n    failureThreshold?: int\n\n    check:\n        1 <= port <= 65535\n        1 <= periodMs <= 86400000 if periodMs is not Undefined\n        1 <= timeoutMs <= 86400000 if timeoutMs is not Undefined\n        1 <= successThreshold <= 1000 if successThreshold is not Undefined\n        1 <= failureThreshold <= 1000 if failureThreshold is not Undefined\n        path.startswith(\"/\")\n",
            "schema ProbeExec:\n    command: [str]\n    periodMs?: int\n    timeoutMs?: int\n    successThreshold?: int\n    failureThreshold?: int\n\n    check:\n        1 <= periodMs <= 86400000 if periodMs is not Undefined\n        1 <= timeoutMs <= 86400000 if timeoutMs is not Undefined\n        1 <= successThreshold <= 1000 if successThreshold is not Undefined\n        1 <= failureThreshold <= 1000 if failureThreshold is not Undefined\n        len(command) > 0\n",
            "schema PodSpec:\n    containers: [Container]\n    nodeName?: str\n    nodeSelector?: {str:str}\n    volumeClaims?: [str]\n    hostNetwork?: bool\n    restartPolicy?: RestartPolicy\n\n    check:\n        len(containers) > 0\n        len([k for k in nodeSelector if not regex.match(k, \"^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$\")]) == 0 if nodeSelector\n",
            "type RestartPolicy = \"Always\" | \"OnFailure\" | \"Never\"\n",
            "    tcp?: ProbeTcp\n    http?: ProbeHttp\n    exec?: ProbeExec\n",
            "schema ContainerStatus:\n    name: str\n    restartCount?: int\n\n    check:\n        restartCount >= 0 if restartCount is not Undefined\n",
            "schema NodeStatus:\n    ready?: bool\n    logAddress?: str\n    podCidr?: str\n    address?: str\n    serviceActivity?: ServiceActivityReport\n",
            "schema ServiceActivityReport:\n    reportedAtMs?: int\n    services?: {str:ServiceActivity}\n",
            "schema ServiceActivity:\n    lastConnectionMs?: int\n    observedSinceMs?: int\n",
            "schema PodStatus:\n    phase?: PodPhase\n    ready?: bool\n    containerStatuses?: [ContainerStatus]\n    podIp?: str\n",
            "        0 <= cpuMillis <= 1000000\n        0 <= memoryBytes <= 1125899906842624\n",
            "schema ObjectMeta:\n    name: str\n    labels?: {str:str}\n    resourceVersion?: int\n    createRevision?: int\n    uid?: str\n    dependsOn?: [DependsOn]\n    owner?: OwnerRef\n",
            "        resourceVersion >= 0 if resourceVersion is not Undefined\n        createRevision >= 0 if createRevision is not Undefined\n",
        ] {
            assert!(k.contains(want), "missing {want:?} in:\n{k}");
        }
        // Every schema is defined before it is referenced.
        let pos = |s: &str| k.find(s).unwrap_or_else(|| panic!("{s}"));
        assert!(pos("schema Probe:") < pos("readiness?: Probe"));
        assert!(pos("schema ObjectMeta:") < pos("metadata: ObjectMeta"));
        assert!(pos("type Kind") < pos("kind: Kind"));
        assert!(pos("schema ContainerStatus:") < pos("containerStatuses?: [ContainerStatus]"));
        assert_eq!(k.matches("schema Resources:").count(), 1, "defined once");
    }

    #[test]
    fn rbac_schema_shapes() {
        let k = generate();
        for want in [
            "type Verb = \"get\" | \"list\" | \"watch\" | \"create\" | \"update\" | \"delete\" | \"status\" | \"bind\" | \"logs\" | \"plan\" | \"audit\" | \"metrics\" | \"pod-csr\" | \"service-csr\"\n",
            "type PolicyKind = \"Node\" | \"Pod\" | \"Deployment\" | \"Service\" | \"Ingress\" | \"Lease\" | \"Volume\" | \"VolumeClaim\" | \"Role\" | \"Binding\"\n",
            "schema ScopeNames:\n    names: [str]\n\n    check:\n        len(names) > 0\n",
            "type Scope = \"all\" | \"self\" | ScopeNames\n",
            "schema Rule:\n    verbs: [Verb]\n    kinds?: [PolicyKind]\n    scope: Scope\n    history?: bool\n\n    check:\n        len(verbs) > 0\n",
            "schema RoleSpec:\n    rules?: [Rule]\n",
            "schema Role:\n    kind: \"Role\" = \"Role\"\n    metadata: ObjectMeta\n    spec: RoleSpec\n",
            "type Subject = str\n",
            "schema BindingSpec:\n    subject: Subject\n    roles?: [str]\n\n    check:\n        len(roles) > 0\n        len(subject) > 0\n        \"*\" not in subject\n",
            "schema Binding:\n    kind: \"Binding\" = \"Binding\"\n    metadata: ObjectMeta\n    spec: BindingSpec\n",
        ] {
            assert!(k.contains(want), "missing {want:?} in:\n{k}");
        }
        // Every schema is defined before it is referenced.
        let pos = |s: &str| k.find(s).unwrap_or_else(|| panic!("{s}"));
        assert!(pos("type Scope =") < pos("scope: Scope"));
        assert!(pos("schema Rule:") < pos("rules?: [Rule]"));
        assert!(pos("type Subject =") < pos("subject: Subject"));
        assert_eq!(k.matches("schema Rule:").count(), 1, "defined once");
        // Omittable follows the serde defaults: kinds/history/rules/roles may
        // be absent, verbs/scope/subject/metadata/spec may not.
        assert_eq!(
            omittable_from::<Rule>(rule_sample()),
            BTreeSet::from(["kinds".to_string(), "history".to_string()])
        );
        assert_eq!(
            omittable::<RoleSpec>(),
            BTreeSet::from(["rules".to_string()])
        );
        assert_eq!(omittable::<Role>(), BTreeSet::new());
        assert_eq!(
            omittable_from::<BindingSpec>(binding_spec_sample()),
            BTreeSet::from(["roles".to_string()])
        );
        assert_eq!(omittable_from::<Binding>(binding_sample()), BTreeSet::new());
    }

    #[test]
    fn keywords_are_escaped() {
        assert_eq!(ident("type"), "$type");
        assert_eq!(ident("name"), "name");
    }
}
