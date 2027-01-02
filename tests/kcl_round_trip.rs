//! Evaluates manifests against the checked-in `fleetr.k` with the embedded KCL
//! evaluator, so a generator bug that still emits syntactically valid KCL
//! (a broken exactly-one check, a lost guard, a missing `?`) fails here.

use fleetr_api::types::{Deployment, Kind, Node, Pod};
use kcl_api::gpyrpc::ExecProgramArgs;
use kcl_api::service::service_impl::KclServiceImpl as API;
use serde_json::Value;

const SCHEMA: &str = include_str!("../fleetr.k");

/// Evaluate `manifest` after the schema; `Ok` is the JSON object of top-level values.
fn eval(manifest: &str) -> Result<Value, String> {
    let args = ExecProgramArgs {
        k_filename_list: vec!["manifest.k".to_string()],
        k_code_list: vec![format!("{SCHEMA}\n{manifest}")],
        disable_none: true,
        ..Default::default()
    };
    let r = API::default()
        .exec_program(&args)
        .map_err(|e| format!("{e:#}"))?;
    if !r.err_message.is_empty() {
        return Err(r.err_message);
    }
    serde_json::from_str(&r.json_result).map_err(|e| e.to_string())
}

/// Take the object bound to `name`, check its `kind`, and drop it as the API types have none.
fn object(all: &Value, name: &str, kind: &str) -> Value {
    let mut v = all[name].clone();
    assert_eq!(v["kind"], kind, "{name} must carry kind {kind}: {all}");
    v.as_object_mut().unwrap().remove("kind");
    v
}

const FULL: &str = r#"
node = Node {
    metadata = ObjectMeta {
        name = "node-1"
        labels = {zone = "a"}
        resourceVersion = 7
        dependsOn = [DependsOn {kind = "Deployment", name = "db", condition = "Ready"}]
    }
    spec = NodeSpec {
        capacity = Resources {cpuMillis = 0, memoryBytes = 0}
        unschedulable = True
    }
    status = NodeStatus {ready = True}
}

pod = Pod {
    metadata = ObjectMeta {
        name = "web-1"
        labels = {app = "web"}
        resourceVersion = 0
        owner = OwnerRef {kind = "Deployment", name = "web", incarnation = 3}
    }
    spec = PodSpec {
        containers = [
            Container {
                name = "tcp"
                image = "oci:/var/lib/fleetr/app"
                command = ["/app", "--serve"]
                env = {MODE = "prod"}
                resources = Resources {cpuMillis = 100, memoryBytes = 1048576}
                readiness = Probe {tcp = ProbeTcp {port = 8080}}
                liveness = Probe {tcp = ProbeTcp {port = 65535}}
            }
            Container {
                name = "http"
                image = "oci:/var/lib/fleetr/app"
                readiness = Probe {http = ProbeHttp {path = "/ready", port = 1}}
                liveness = Probe {http = ProbeHttp {path = "/live", port = 8081}}
            }
            Container {
                name = "exec"
                image = "oci:/var/lib/fleetr/app"
                readiness = Probe {exec = ProbeExec {command = ["/bin/check", "-q"]}}
                liveness = Probe {exec = ProbeExec {command = ["/bin/live"]}}
            }
        ]
        nodeName = "node-1"
        nodeSelector = {zone = "a"}
    }
    status = PodStatus {
        phase = "Running"
        ready = True
        containerStatuses = [
            ContainerStatus {name = "tcp", restartCount = 2}
            ContainerStatus {name = "http"}
        ]
    }
}

deploy = Deployment {
    metadata = ObjectMeta {name = "web", labels = {tier = "front"}, resourceVersion = 3, createRevision = 3}
    spec = DeploymentSpec {
        replicas = 2
        selector = {app = "web"}
        template = PodTemplate {
            labels = {app = "web"}
            spec = PodSpec {
                containers = [Container {name = "app", image = "oci:/var/lib/fleetr/app"}]
                nodeSelector = {zone = "a"}
            }
        }
    }
    status = DeploymentStatus {replicas = 2, readyReplicas = 1}
}
"#;

/// Only required attributes.
const MINIMAL: &str = r#"
deploy = Deployment {
    metadata = ObjectMeta {name = "web"}
    spec = DeploymentSpec {
        replicas = 1
        selector = {app = "web"}
        template = PodTemplate {
            labels = {app = "web"}
            spec = PodSpec {
                containers = [Container {name = "app", image = "oci:/var/lib/fleetr/app"}]
            }
        }
    }
}
"#;

const NODE_MIN: &str = r#"
node = Node {
    metadata = ObjectMeta {name = "n"}
    spec = NodeSpec {capacity = Resources {cpuMillis = 1, memoryBytes = 1}}
}
"#;

fn pod_with_status(status: &str) -> String {
    format!(
        r#"
pod = Pod {{
    metadata = ObjectMeta {{name = "p"}}
    spec = PodSpec {{containers = [Container {{name = "c", image = "i"}}]}}
    status = PodStatus {{{status}}}
}}
"#
    )
}

/// Replace `from` with `to` in `src`, asserting the text was there.
fn patch(src: &str, from: &str, to: &str) -> String {
    assert!(src.contains(from), "test bug: {from:?} not in manifest");
    src.replacen(from, to, 1)
}

#[test]
fn kcl_round_trip() {
    // Valid: every optional attribute, every Probe variant.
    let all = eval(FULL).unwrap_or_else(|e| panic!("FULL manifest must evaluate: {e}"));
    let node: Node = serde_json::from_value(object(&all, "node", "Node")).unwrap();
    let pod: Pod = serde_json::from_value(object(&all, "pod", "Pod")).unwrap();
    let deploy: Deployment = serde_json::from_value(object(&all, "deploy", "Deployment")).unwrap();
    node.validate().unwrap();
    pod.validate().unwrap();
    deploy.validate().unwrap();
    // The values survive evaluation, not just parsing.
    assert_eq!(node.metadata.resource_version, 7);
    assert_eq!(node.metadata.depends_on.len(), 1);
    assert!(node.spec.unschedulable);
    assert_eq!(pod.spec.containers.len(), 3);
    let owner = pod
        .metadata
        .owner
        .as_ref()
        .expect("owner survives evaluation");
    assert_eq!(
        (owner.kind, owner.name.as_str(), owner.incarnation),
        (Kind::Deployment, "web", 3)
    );
    assert!(pod
        .spec
        .containers
        .iter()
        .all(|c| c.readiness.is_some() && c.liveness.is_some()));
    // containerStatuses survive evaluation; an omitted restartCount defaults to 0.
    let cs: Vec<(&str, u32)> = pod
        .status
        .container_statuses
        .iter()
        .map(|c| (c.name.as_str(), c.restart_count))
        .collect();
    assert_eq!(cs, [("tcp", 2), ("http", 0)]);
    assert_eq!(deploy.status.ready_replicas, 1);
    // createRevision evaluates and round-trips into the Rust type.
    assert_eq!(deploy.metadata.create_revision, 3);

    // Valid with omissions: required attributes only.
    let min = eval(MINIMAL).unwrap_or_else(|e| panic!("MINIMAL manifest must evaluate: {e}"));
    let d: Deployment = serde_json::from_value(object(&min, "deploy", "Deployment")).unwrap();
    d.validate().unwrap();
    assert_eq!(d.spec.replicas, 1);
    assert!(
        d.metadata.owner.is_none(),
        "a manifest without owner must validate"
    );
    assert!(d.metadata.labels.is_empty() && d.spec.template.spec.node_name.is_none());

    // Valid with a partly set status: each optional field sees an omitted sibling.
    let with_status = |status: &str| {
        patch(
            MINIMAL,
            "    spec = DeploymentSpec {",
            &format!("    status = DeploymentStatus {{{status}}}\n    spec = DeploymentSpec {{"),
        )
    };
    for (status, replicas, ready) in [("replicas = 0", 0, 0), ("readyReplicas = 2", 0, 2)] {
        let v = eval(&with_status(status))
            .unwrap_or_else(|e| panic!("partial status {status:?} must evaluate: {e}"));
        let d: Deployment = serde_json::from_value(object(&v, "deploy", "Deployment")).unwrap();
        d.validate().unwrap();
        assert_eq!(
            (d.status.replicas, d.status.ready_replicas),
            (replicas, ready)
        );
    }
    // Node and Pod status with one field omitted (a missing `?` would make it required).
    let v = eval(&patch(
        NODE_MIN,
        "    spec = NodeSpec",
        "    status = NodeStatus {}\n    spec = NodeSpec",
    ))
    .expect("NodeStatus {} must evaluate");
    let n: Node = serde_json::from_value(object(&v, "node", "Node")).unwrap();
    n.validate().unwrap();
    assert!(!n.status.ready);
    for status in [
        "phase = \"Pending\"",
        "ready = True",
        "containerStatuses = [ContainerStatus {name = \"c\", restartCount = 3}]",
        "containerStatuses = []",
    ] {
        let v = eval(&pod_with_status(status))
            .unwrap_or_else(|e| panic!("PodStatus {{{status}}} must evaluate: {e}"));
        let p: Pod = serde_json::from_value(object(&v, "pod", "Pod")).unwrap();
        p.validate().unwrap();
        assert_eq!(p.status.ready, status == "ready = True");
        if status.contains("restartCount = 3") {
            assert_eq!(p.status.container_statuses.len(), 1);
            assert_eq!(p.status.container_statuses[0].name, "c");
            assert_eq!(p.status.container_statuses[0].restart_count, 3);
        } else {
            assert!(p.status.container_statuses.is_empty());
        }
    }

    // Invalid: each must fail evaluation.
    let node_min = NODE_MIN;
    eval(node_min).expect("baseline Node must evaluate");
    let probe_pod = |probe: &str| {
        format!(
            r#"
pod = Pod {{
    metadata = ObjectMeta {{name = "p"}}
    spec = PodSpec {{containers = [Container {{name = "c", image = "i", readiness = Probe {{{probe}}}}}]}}
}}
"#
        )
    };
    eval(&probe_pod("tcp = ProbeTcp {port = 80}")).expect("baseline Probe must evaluate");
    eval(&probe_pod("tcp = ProbeTcp {port = 1}")).expect("tcp port 1 is valid");
    eval(&probe_pod("http = ProbeHttp {path = \"/\", port = 1}")).expect("http port 1 is valid");
    eval(&probe_pod("exec = ProbeExec {command = [\"x\"]}")).expect("non-empty exec is valid");
    eval(r#"pod = Pod {metadata = ObjectMeta {name = "p"}, spec = PodSpec {containers = [Container {name = "c", image = "i"}]}}"#)
        .expect("one container is valid");

    let invalid: Vec<(&str, String)> = vec![
        (
            "str for int",
            patch(MINIMAL, "replicas = 1", "replicas = \"1\""),
        ),
        (
            "negative cpuMillis",
            patch(node_min, "cpuMillis = 1", "cpuMillis = -1"),
        ),
        (
            "negative memoryBytes",
            patch(node_min, "memoryBytes = 1", "memoryBytes = -1"),
        ),
        (
            "negative resourceVersion",
            patch(
                MINIMAL,
                "ObjectMeta {name = \"web\"}",
                "ObjectMeta {name = \"web\", resourceVersion = -1}",
            ),
        ),
        (
            "negative createRevision",
            patch(
                MINIMAL,
                "ObjectMeta {name = \"web\"}",
                "ObjectMeta {name = \"web\", createRevision = -1}",
            ),
        ),
        (
            "owner without name",
            patch(
                MINIMAL,
                "ObjectMeta {name = \"web\"}",
                "ObjectMeta {name = \"web\", owner = OwnerRef {kind = \"Deployment\", incarnation = 1}}",
            ),
        ),
        (
            "negative owner incarnation",
            patch(
                MINIMAL,
                "ObjectMeta {name = \"web\"}",
                "ObjectMeta {name = \"web\", owner = OwnerRef {kind = \"Deployment\", name = \"d\", incarnation = -1}}",
            ),
        ),
        ("port 70000", probe_pod("tcp = ProbeTcp {port = 70000}")),
        ("negative port", probe_pod("tcp = ProbeTcp {port = -1}")),
        ("tcp port 0", probe_pod("tcp = ProbeTcp {port = 0}")),
        (
            "http port 0",
            probe_pod("http = ProbeHttp {path = \"/\", port = 0}"),
        ),
        (
            "http path without leading slash",
            probe_pod("http = ProbeHttp {path = \"ready\", port = 80}"),
        ),
        (
            "http port 70000",
            probe_pod("http = ProbeHttp {path = \"/\", port = 70000}"),
        ),
        (
            "probe with two variants",
            probe_pod("tcp = ProbeTcp {port = 80}, exec = ProbeExec {command = [\"x\"]}"),
        ),
        ("probe with no variant", probe_pod("")),
        (
            "exec with empty command",
            probe_pod("exec = ProbeExec {command = []}"),
        ),
        (
            "pod with no containers",
            r#"pod = Pod {metadata = ObjectMeta {name = "p"}, spec = PodSpec {containers = []}}"#
                .to_string(),
        ),
        (
            "deployment template with no containers",
            patch(
                MINIMAL,
                "containers = [Container {name = \"app\", image = \"oci:/var/lib/fleetr/app\"}]",
                "containers = []",
            ),
        ),
        (
            "missing spec",
            patch(
                node_min,
                "    spec = NodeSpec {capacity = Resources {cpuMillis = 1, memoryBytes = 1}}\n",
                "",
            ),
        ),
        (
            "kind Service on a Node",
            patch(
                node_min,
                "node = Node {",
                "node = Node {\n    kind = \"Service\"",
            ),
        ),
        (
            "unknown attribute",
            patch(node_min, "node = Node {", "node = Node {\n    bogus = 1"),
        ),
        (
            "DependsOn kind Bogus",
            patch(
                FULL,
                "DependsOn {kind = \"Deployment\"",
                "DependsOn {kind = \"Bogus\"",
            ),
        ),
        (
            "DependsOn condition Bogus",
            patch(FULL, "condition = \"Ready\"", "condition = \"Bogus\""),
        ),
        ("negative replicas", with_status("replicas = -1")),
        (
            "unknown pod phase",
            patch(FULL, "phase = \"Running\"", "phase = \"Bogus\""),
        ),
        (
            "negative readyReplicas",
            patch(FULL, "readyReplicas = 1", "readyReplicas = -1"),
        ),
        (
            "negative restartCount",
            pod_with_status(
                "containerStatuses = [ContainerStatus {name = \"c\", restartCount = -1}]",
            ),
        ),
        (
            "container status without name",
            pod_with_status("containerStatuses = [ContainerStatus {restartCount = 1}]"),
        ),
    ];
    for (what, manifest) in &invalid {
        assert!(eval(manifest).is_err(), "{what}: must fail KCL evaluation");
    }
}

const RBAC: &str = r#"
role = Role {
    metadata = ObjectMeta {name = "reader"}
    spec = RoleSpec {
        rules = [
            Rule {verbs = ["get", "list"], kinds = ["Pod"], scope = "all", history = True}
            Rule {verbs = ["get"], kinds = ["Pod", "Deployment"], scope = ScopeNames {names = ["web", "db"]}, history = False}
            Rule {verbs = ["status", "logs"], kinds = ["Pod"], scope = "self", history = False}
            Rule {verbs = ["plan", "audit"], kinds = [], scope = "all", history = False}
        ]
    }
}

binding = Binding {
    metadata = ObjectMeta {name = "alice-reader"}
    spec = BindingSpec {subject = "alice", roles = ["reader"]}
}
"#;

#[test]
fn rbac_kcl_round_trip() {
    use fleetr_api::policy::{PolicyKind, Rule, Scope, Subject, Verb};
    use fleetr_api::types::{Binding, BindingSpec, ObjectMeta, Role, RoleSpec};

    let all = eval(RBAC).unwrap_or_else(|e| panic!("RBAC manifest must evaluate: {e}"));
    let role_json = object(&all, "role", "Role");
    let binding_json = object(&all, "binding", "Binding");
    // The scope wire forms survive evaluation exactly: word scopes stay
    // strings, the names scope stays a `{"names": [..]}` object.
    let rules = role_json["spec"]["rules"].as_array().unwrap();
    assert_eq!(rules[0]["scope"], "all");
    assert_eq!(
        rules[1]["scope"],
        serde_json::json!({"names": ["web", "db"]})
    );
    assert_eq!(rules[2]["scope"], "self");
    assert_eq!(binding_json["spec"]["subject"], "alice");

    let role: Role = serde_json::from_value(role_json).unwrap();
    let binding: Binding = serde_json::from_value(binding_json).unwrap();
    role.validate().unwrap();
    binding.validate().unwrap();
    let meta = |name: &str| ObjectMeta {
        name: name.into(),
        ..Default::default()
    };
    assert_eq!(
        role,
        Role {
            metadata: meta("reader"),
            spec: RoleSpec {
                rules: vec![
                    Rule {
                        verbs: vec![Verb::Get, Verb::List],
                        kinds: vec![PolicyKind::Pod],
                        scope: Scope::All,
                        history: true,
                    },
                    Rule {
                        verbs: vec![Verb::Get],
                        kinds: vec![PolicyKind::Pod, PolicyKind::Deployment],
                        scope: Scope::Names(vec!["web".into(), "db".into()]),
                        history: false,
                    },
                    Rule {
                        verbs: vec![Verb::Status, Verb::Logs],
                        kinds: vec![PolicyKind::Pod],
                        scope: Scope::SelfScope,
                        history: false,
                    },
                    Rule {
                        verbs: vec![Verb::Plan, Verb::Audit],
                        kinds: vec![],
                        scope: Scope::All,
                        history: false,
                    },
                ],
            },
        }
    );
    assert_eq!(
        binding,
        Binding {
            metadata: meta("alice-reader"),
            spec: BindingSpec {
                subject: Subject::Exact("alice".into()),
                roles: vec!["reader".into()],
            },
        }
    );

    // Omissions: rules, kinds and history are serde-default and may be left out.
    let min = eval(
        r#"
role = Role {metadata = ObjectMeta {name = "empty"}, spec = RoleSpec {}}
planner = Role {
    metadata = ObjectMeta {name = "planner"}
    spec = RoleSpec {rules = [Rule {verbs = ["plan"], scope = "all"}]}
}
"#,
    )
    .unwrap_or_else(|e| panic!("minimal Role manifests must evaluate: {e}"));
    let empty: Role = serde_json::from_value(object(&min, "role", "Role")).unwrap();
    empty.validate().unwrap();
    assert!(empty.spec.rules.is_empty());
    let planner: Role = serde_json::from_value(object(&min, "planner", "Role")).unwrap();
    planner.validate().unwrap();
    assert_eq!(planner.spec.rules[0].kinds, Vec::<PolicyKind>::new());
    assert!(!planner.spec.rules[0].history);

    // A pattern subject parses as JSON but is rejected on a stored write;
    // the KCL schema must not let a manifest declare one at all.
    let seeded: Binding = serde_json::from_value(serde_json::json!({
        "metadata": {"name": "nodes"},
        "spec": {"subject": "node-*", "roles": ["node"]},
    }))
    .unwrap();
    assert!(
        seeded.validate().is_err(),
        "pattern subject must not validate"
    );

    let invalid: Vec<(&str, String)> = vec![
        (
            "pattern subject",
            patch(RBAC, r#"subject = "alice""#, r#"subject = "node-*""#),
        ),
        (
            "star subject",
            patch(RBAC, r#"subject = "alice""#, r#"subject = "al*ce""#),
        ),
        (
            "empty subject",
            patch(RBAC, r#"subject = "alice""#, r#"subject = """#),
        ),
        (
            "empty roles",
            patch(RBAC, r#"roles = ["reader"]"#, "roles = []"),
        ),
        ("omitted roles", patch(RBAC, r#", roles = ["reader"]"#, "")),
        (
            "empty verbs",
            patch(RBAC, r#"verbs = ["get", "list"]"#, "verbs = []"),
        ),
        (
            "bogus verb",
            patch(RBAC, r#"verbs = ["get", "list"]"#, r#"verbs = ["bogus"]"#),
        ),
        (
            "bogus kind",
            patch(
                RBAC,
                r#"kinds = ["Pod"], scope = "all""#,
                r#"kinds = ["Bogus"], scope = "all""#,
            ),
        ),
        (
            "bogus scope word",
            patch(RBAC, r#"scope = "self""#, r#"scope = "bogus""#),
        ),
        (
            "empty scope names",
            patch(RBAC, r#"names = ["web", "db"]"#, "names = []"),
        ),
        (
            "kind Role on a Binding",
            patch(
                RBAC,
                "binding = Binding {",
                "binding = Binding {\n    kind = \"Role\"",
            ),
        ),
    ];
    for (what, manifest) in &invalid {
        assert!(eval(manifest).is_err(), "{what}: must fail KCL evaluation");
    }
}

#[test]
fn dns_label_names_mirrored() {
    use fleetr_api::types::is_dns_label;

    let node_named = |name: &str| {
        format!(
            "node = Node {{metadata = ObjectMeta {{name = {name:?}}}, \
             spec = NodeSpec {{capacity = Resources {{cpuMillis = 1, memoryBytes = 1}}}}}}"
        )
    };
    let accepted = ["a", "a-b", "0", "a--b", "web-1", &"a".repeat(63)];
    let rejected = ["", "-a", "a-", "A", "a_b", "a.b", "a b", &"a".repeat(64)];
    // The schema must agree with fleetr-api's rule on every name here: in
    // particular it must never reject a name the server accepts.
    for name in accepted {
        assert!(is_dns_label(name), "test bug: {name:?} must be a DNS label");
        eval(&node_named(name))
            .unwrap_or_else(|e| panic!("metadata.name {name:?} must evaluate: {e}"));
    }
    for name in rejected {
        assert!(!is_dns_label(name), "test bug: {name:?} is a DNS label");
        let err = eval(&node_named(name))
            .expect_err(&format!("metadata.name {name:?} must fail evaluation"));
        assert!(
            err.contains("Check failed"),
            "metadata.name {name:?} must fail the schema check, got: {err}"
        );
    }

    // Reference names carry the same check: dependsOn and owner.
    let with_refs = |depends: &str, owner: &str| {
        format!(
            "node = Node {{metadata = ObjectMeta {{name = \"n\", \
             dependsOn = [DependsOn {{kind = \"Deployment\", name = {depends:?}, condition = \"Ready\"}}], \
             owner = OwnerRef {{kind = \"Deployment\", name = {owner:?}, incarnation = 1}}}}, \
             spec = NodeSpec {{capacity = Resources {{cpuMillis = 1, memoryBytes = 1}}}}}}"
        )
    };
    eval(&with_refs("db", "web")).expect("valid reference names must evaluate");
    for (what, manifest) in [
        ("dependsOn name", with_refs("Db", "web")),
        ("owner name", with_refs("db", "-web")),
    ] {
        let err = eval(&manifest).expect_err(&format!("invalid {what} must fail evaluation"));
        assert!(
            err.contains("Check failed"),
            "invalid {what} must fail the schema check, got: {err}"
        );
    }
}

#[test]
fn dns_label_keys_mirrored() {
    use fleetr_api::types::is_dns_label;

    // metadata.labels keys: the schema must agree with fleetr-api's
    // `validate_labels` rule on every key here, in particular it must never
    // reject a key the server accepts.
    let node_with_labels = |labels: &str| {
        format!(
            "node = Node {{metadata = ObjectMeta {{name = \"n\", labels = {labels}}}, \
             spec = NodeSpec {{capacity = Resources {{cpuMillis = 1, memoryBytes = 1}}}}}}"
        )
    };
    let accepted = ["a", "a-b", &"a".repeat(63)];
    let rejected = ["", "-a", "a-", "A", "a_b", "a.b", &"a".repeat(64)];
    for key in accepted {
        assert!(is_dns_label(key), "test bug: {key:?} must be a DNS label");
        eval(&node_with_labels(&format!("{{{key:?} = \"v\"}}")))
            .unwrap_or_else(|e| panic!("label key {key:?} must evaluate: {e}"));
    }
    for key in rejected {
        assert!(!is_dns_label(key), "test bug: {key:?} is a DNS label");
        let err = eval(&node_with_labels(&format!("{{{key:?} = \"v\"}}")))
            .expect_err(&format!("label key {key:?} must fail evaluation"));
        assert!(
            err.contains("Check failed"),
            "label key {key:?} must fail the schema check, got: {err}"
        );
    }
    // Absent labels and an empty map are accepted, as the server accepts them.
    eval(&patch(
        NODE_MIN,
        "ObjectMeta {name = \"n\"}",
        "ObjectMeta {name = \"n\", labels = {}}",
    ))
    .expect("empty labels map must evaluate");
    eval(NODE_MIN).expect("absent labels must evaluate");

    // The other maps `validate_labels` covers carry the same check:
    // Deployment/Service selector, template labels, and nodeSelector.
    let deployment = |selector: &str, template_labels: &str| {
        format!(
            "deploy = Deployment {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = DeploymentSpec {{replicas = 1, selector = {selector}, \
             template = PodTemplate {{labels = {template_labels}, \
             spec = PodSpec {{containers = [Container {{name = \"app\", image = \"i\"}}]}}}}}}}}"
        )
    };
    eval(&deployment("{app = \"web\"}", "{app = \"web\"}"))
        .expect("valid selector and template labels must evaluate");
    let service = |selector: &str| {
        format!(
            "svc = Service {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = ServiceSpec {{selector = {selector}, ports = [ServicePort {{name = \"http\", port = 80}}]}}}}"
        )
    };
    eval(&service("{app = \"web\"}")).expect("valid Service selector must evaluate");
    let pod_node_selector = |node_selector: &str| {
        format!(
            "pod = Pod {{metadata = ObjectMeta {{name = \"p\"}}, \
             spec = PodSpec {{containers = [Container {{name = \"c\", image = \"i\"}}], \
             nodeSelector = {node_selector}}}}}"
        )
    };
    eval(&pod_node_selector("{zone = \"a\"}")).expect("valid nodeSelector must evaluate");
    eval(&pod_node_selector("{}")).expect("empty nodeSelector must evaluate");

    for (what, manifest) in [
        (
            "Deployment selector key",
            deployment("{\"A\" = \"web\"}", "{app = \"web\"}"),
        ),
        (
            "template labels key",
            deployment("{app = \"web\"}", "{\"a_b\" = \"web\"}"),
        ),
        ("Service selector key", service("{\"-a\" = \"web\"}")),
        ("nodeSelector key", pod_node_selector("{\"a.b\" = \"x\"}")),
    ] {
        let err = eval(&manifest).expect_err(&format!("invalid {what} must fail evaluation"));
        assert!(
            err.contains("Check failed"),
            "invalid {what} must fail the schema check, got: {err}"
        );
    }
}

#[test]
fn label_map_caps_mirrored() {
    // fleetr-api `validate_labels` caps every label/selector map at 64
    // entries (`MAX_MAP_ENTRIES`) and each value at 4096 bytes
    // (`MAX_STRING_LEN`); the schema must accept exactly at the caps and
    // reject one past them. Values are counted in UTF-8 bytes, not code
    // points, so the non-ASCII cases below fail on a plain `len(v)` check.
    let map_of = |n: usize| {
        let entries: Vec<String> = (0..n).map(|i| format!("k{i} = \"v\"")).collect();
        format!("{{{}}}", entries.join(", "))
    };
    let node_with_labels = |labels: &str| {
        format!(
            "node = Node {{metadata = ObjectMeta {{name = \"n\", labels = {labels}}}, \
             spec = NodeSpec {{capacity = Resources {{cpuMillis = 1, memoryBytes = 1}}}}}}"
        )
    };
    let service = |selector: &str| {
        format!(
            "svc = Service {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = ServiceSpec {{selector = {selector}, ports = [ServicePort {{name = \"http\", port = 80}}]}}}}"
        )
    };
    for (what, manifest) in [
        ("64 metadata labels", node_with_labels(&map_of(64))),
        ("64 Service selector entries", service(&map_of(64))),
        (
            "4096-byte metadata label value",
            node_with_labels(&format!("{{app = {:?}}}", "a".repeat(4096))),
        ),
        (
            "4096-byte Service selector value",
            service(&format!("{{app = {:?}}}", "a".repeat(4096))),
        ),
        // 2048 two-byte and 1024 four-byte code points are 4096 bytes.
        (
            "4096-byte non-ASCII label value",
            node_with_labels(&format!("{{app = {:?}}}", "é".repeat(2048))),
        ),
        (
            "4096-byte astral label value",
            node_with_labels(&format!("{{app = {:?}}}", "😀".repeat(1024))),
        ),
    ] {
        eval(&manifest).unwrap_or_else(|e| panic!("{what} must evaluate: {e}"));
    }
    let deployment = |selector: &str, template_labels: &str| {
        format!(
            "deploy = Deployment {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = DeploymentSpec {{replicas = 1, selector = {selector}, \
             template = PodTemplate {{labels = {template_labels}, \
             spec = PodSpec {{containers = [Container {{name = \"app\", image = \"i\"}}]}}}}}}}}"
        )
    };
    let pod_node_selector = |node_selector: &str| {
        format!(
            "pod = Pod {{metadata = ObjectMeta {{name = \"p\"}}, \
             spec = PodSpec {{containers = [Container {{name = \"c\", image = \"i\"}}], \
             nodeSelector = {node_selector}}}}}"
        )
    };
    for (what, manifest) in [
        ("65 metadata labels", node_with_labels(&map_of(65))),
        ("65 Service selector entries", service(&map_of(65))),
        (
            "4097-byte metadata label value",
            node_with_labels(&format!("{{app = {:?}}}", "a".repeat(4097))),
        ),
        (
            "4097-byte Service selector value",
            service(&format!("{{app = {:?}}}", "a".repeat(4097))),
        ),
        // 2049 two-byte code points are 4098 bytes but only 2049 code
        // points: a code-point count would wrongly accept this.
        (
            "4098-byte non-ASCII label value",
            node_with_labels(&format!("{{app = {:?}}}", "é".repeat(2049))),
        ),
        (
            "4100-byte astral label value",
            node_with_labels(&format!("{{app = {:?}}}", "😀".repeat(1025))),
        ),
        // The remaining maps `validate_labels` covers carry the same caps.
        (
            "65 Deployment selector entries",
            deployment(&map_of(65), "{app = \"web\"}"),
        ),
        (
            "4097-byte template label value",
            deployment(
                "{app = \"web\"}",
                &format!("{{app = {:?}}}", "a".repeat(4097)),
            ),
        ),
        ("65 nodeSelector entries", pod_node_selector(&map_of(65))),
    ] {
        let err = eval(&manifest).expect_err(&format!("{what} must fail evaluation"));
        assert!(
            err.contains("Check failed"),
            "{what} must fail the schema check, got: {err}"
        );
    }
}

#[test]
fn list_and_replica_caps_mirrored() {
    // fleetr-api caps list lengths and replicas in `src/types.rs`
    // validation (MAX_CONTAINERS, MAX_DEPENDS_ON, MAX_VOLUME_CLAIMS,
    // MAX_COMMAND_ARGS, MAX_SERVICE_PORTS, MAX_INGRESS_RULES,
    // MAX_REPLICAS); the schema must accept exactly at each cap and
    // reject one past it, so a wrong bound in either direction fails.
    let list_of = |n: usize, item: &dyn Fn(usize) -> String| {
        let items: Vec<String> = (0..n).map(item).collect();
        format!("[{}]", items.join(", "))
    };
    let containers = |n: usize| {
        list_of(n, &|i| {
            format!("Container {{name = \"c{i}\", image = \"i\"}}")
        })
    };
    let pod = |spec: String| {
        format!("pod = Pod {{metadata = ObjectMeta {{name = \"p\"}}, spec = PodSpec {{{spec}}}}}")
    };
    let pod_containers = |n: usize| pod(format!("containers = {}", containers(n)));
    let node_depends_on = |n: usize| {
        let deps = list_of(n, &|i| {
            format!("DependsOn {{kind = \"Pod\", name = \"d{i}\", condition = \"Ready\"}}")
        });
        format!(
            "node = Node {{metadata = ObjectMeta {{name = \"n\", dependsOn = {deps}}}, \
             spec = NodeSpec {{capacity = Resources {{cpuMillis = 1, memoryBytes = 1}}}}}}"
        )
    };
    let pod_volume_claims = |n: usize| {
        let claims = list_of(n, &|i| format!("\"v{i}\""));
        pod(format!(
            "containers = {}, volumeClaims = {claims}",
            containers(1)
        ))
    };
    let args = |n: usize| list_of(n, &|i| format!("\"a{i}\""));
    let pod_command = |n: usize| {
        pod(format!(
            "containers = [Container {{name = \"c\", image = \"i\", command = {}}}]",
            args(n)
        ))
    };
    let pod_probe_command = |n: usize| {
        pod(format!(
            "containers = [Container {{name = \"c\", image = \"i\", \
             readiness = Probe {{exec = ProbeExec {{command = {}}}}}}}]",
            args(n)
        ))
    };
    let service_ports = |n: usize| {
        let ports = list_of(n, &|i| {
            format!("ServicePort {{name = \"p{i}\", port = {}}}", i + 1)
        });
        format!(
            "svc = Service {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = ServiceSpec {{selector = {{app = \"web\"}}, ports = {ports}}}}}"
        )
    };
    let ingress_rules = |n: usize| {
        let rules = list_of(n, &|i| {
            format!("IngressRule {{path = \"/r{i}\", backendService = \"web\"}}")
        });
        format!(
            "ing = Ingress {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = IngressSpec {{rules = {rules}}}}}"
        )
    };
    let deployment_replicas = |replicas: i64| {
        format!(
            "deploy = Deployment {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = DeploymentSpec {{replicas = {replicas}, selector = {{app = \"web\"}}, \
             template = PodTemplate {{labels = {{app = \"web\"}}, \
             spec = PodSpec {{containers = {}}}}}}}}}",
            containers(1)
        )
    };
    for (what, manifest) in [
        ("64 containers", pod_containers(64)),
        ("64 dependsOn entries", node_depends_on(64)),
        ("64 volumeClaims", pod_volume_claims(64)),
        ("256 container command args", pod_command(256)),
        ("256 exec probe command args", pod_probe_command(256)),
        ("64 Service ports", service_ports(64)),
        ("64 Ingress rules", ingress_rules(64)),
        ("10000 replicas", deployment_replicas(10000)),
        ("0 replicas", deployment_replicas(0)),
    ] {
        eval(&manifest).unwrap_or_else(|e| panic!("{what} must evaluate: {e}"));
    }
    for (what, manifest) in [
        ("65 containers", pod_containers(65)),
        ("65 dependsOn entries", node_depends_on(65)),
        ("65 volumeClaims", pod_volume_claims(65)),
        ("257 container command args", pod_command(257)),
        ("257 exec probe command args", pod_probe_command(257)),
        ("65 Service ports", service_ports(65)),
        ("65 Ingress rules", ingress_rules(65)),
        ("10001 replicas", deployment_replicas(10001)),
        ("-1 replicas", deployment_replicas(-1)),
    ] {
        let err = eval(&manifest).expect_err(&format!("{what} must fail evaluation"));
        assert!(
            err.contains("Check failed"),
            "{what} must fail the schema check, got: {err}"
        );
    }
}

#[test]
fn numeric_caps_mirrored() {
    // fleetr-api caps numeric magnitudes in `src/types.rs` validation
    // (MAX_CPU_MILLIS, MAX_BYTES, MIN/MAX_IDLE_AFTER_SECONDS,
    // MAX_PROBE_PERIOD_MS, MAX_PROBE_TIMEOUT_MS, MAX_PROBE_THRESHOLD);
    // the schema must accept exactly at each bound and reject one past
    // it (and below each minimum), so a wrong bound in either direction
    // fails. A present 0 on an optional probe field is below the
    // minimum and must fail too, not slip past the Undefined guard.
    const MAX_BYTES: u64 = 1 << 50;
    let node_capacity = |cpu: u64, mem: u64| {
        format!(
            "node = Node {{metadata = ObjectMeta {{name = \"n\"}}, \
             spec = NodeSpec {{capacity = Resources {{cpuMillis = {cpu}, memoryBytes = {mem}}}}}}}"
        )
    };
    let pod_resources = |cpu: u64, mem: u64| {
        format!(
            "pod = Pod {{metadata = ObjectMeta {{name = \"p\"}}, \
             spec = PodSpec {{containers = [Container {{name = \"c\", image = \"i\", \
             resources = Resources {{cpuMillis = {cpu}, memoryBytes = {mem}}}}}]}}}}"
        )
    };
    let volume = |size: u64| {
        format!(
            "vol = Volume {{metadata = ObjectMeta {{name = \"v\"}}, \
             spec = VolumeSpec {{sizeBytes = {size}, accessMode = \"ReadWriteOnce\"}}}}"
        )
    };
    let claim = |size: u64| {
        format!(
            "claim = VolumeClaim {{metadata = ObjectMeta {{name = \"c\"}}, \
             spec = VolumeClaimSpec {{sizeBytes = {size}, accessMode = \"ReadWriteOnce\"}}}}"
        )
    };
    let deployment_idle = |idle: i64| {
        format!(
            "deploy = Deployment {{metadata = ObjectMeta {{name = \"web\"}}, \
             spec = DeploymentSpec {{replicas = 1, selector = {{app = \"web\"}}, \
             scaleToZero = ScaleToZero {{idleAfterSeconds = {idle}}}, \
             template = PodTemplate {{labels = {{app = \"web\"}}, \
             spec = PodSpec {{containers = [Container {{name = \"c\", image = \"i\"}}]}}}}}}}}"
        )
    };
    // One manifest per probe variant, with the named timing field set.
    let probe = |variant: &str, field: &str, value: u64| {
        let body = match variant {
            "tcp" => format!("ProbeTcp {{port = 80, {field} = {value}}}"),
            "http" => format!("ProbeHttp {{path = \"/\", port = 80, {field} = {value}}}"),
            _ => format!("ProbeExec {{command = [\"true\"], {field} = {value}}}"),
        };
        format!(
            "pod = Pod {{metadata = ObjectMeta {{name = \"p\"}}, \
             spec = PodSpec {{containers = [Container {{name = \"c\", image = \"i\", \
             readiness = Probe {{{variant} = {body}}}}}]}}}}"
        )
    };
    let mut ok: Vec<(String, String)> = vec![
        ("1000000 cpuMillis".into(), node_capacity(1_000_000, 1)),
        ("MAX_BYTES memoryBytes".into(), node_capacity(1, MAX_BYTES)),
        ("0 cpuMillis/memoryBytes".into(), node_capacity(0, 0)),
        (
            "container resources at cap".into(),
            pod_resources(1_000_000, MAX_BYTES),
        ),
        ("MAX_BYTES volume sizeBytes".into(), volume(MAX_BYTES)),
        ("1 volume sizeBytes".into(), volume(1)),
        ("MAX_BYTES claim sizeBytes".into(), claim(MAX_BYTES)),
        ("86400 idleAfterSeconds".into(), deployment_idle(86_400)),
        ("5 idleAfterSeconds".into(), deployment_idle(5)),
    ];
    let mut bad: Vec<(String, String)> = vec![
        ("1000001 cpuMillis".into(), node_capacity(1_000_001, 1)),
        (
            "MAX_BYTES+1 memoryBytes".into(),
            node_capacity(1, MAX_BYTES + 1),
        ),
        (
            "container cpuMillis over cap".into(),
            pod_resources(1_000_001, 1),
        ),
        (
            "container memoryBytes over cap".into(),
            pod_resources(1, MAX_BYTES + 1),
        ),
        ("MAX_BYTES+1 volume sizeBytes".into(), volume(MAX_BYTES + 1)),
        ("0 volume sizeBytes".into(), volume(0)),
        ("MAX_BYTES+1 claim sizeBytes".into(), claim(MAX_BYTES + 1)),
        ("0 claim sizeBytes".into(), claim(0)),
        ("86401 idleAfterSeconds".into(), deployment_idle(86_401)),
        ("4 idleAfterSeconds".into(), deployment_idle(4)),
        ("0 idleAfterSeconds".into(), deployment_idle(0)),
        ("-1 idleAfterSeconds".into(), deployment_idle(-1)),
    ];
    for variant in ["tcp", "http", "exec"] {
        for (field, cap) in [
            ("periodMs", 86_400_000u64),
            ("timeoutMs", 86_400_000),
            ("successThreshold", 1_000),
            ("failureThreshold", 1_000),
        ] {
            ok.push((
                format!("{variant} {field} at cap"),
                probe(variant, field, cap),
            ));
            ok.push((format!("{variant} {field} = 1"), probe(variant, field, 1)));
            bad.push((
                format!("{variant} {field} over cap"),
                probe(variant, field, cap + 1),
            ));
            bad.push((format!("{variant} {field} = 0"), probe(variant, field, 0)));
        }
    }
    for (what, manifest) in &ok {
        eval(manifest).unwrap_or_else(|e| panic!("{what} must evaluate: {e}"));
    }
    for (what, manifest) in &bad {
        let err = eval(manifest).expect_err(&format!("{what} must fail evaluation"));
        assert!(
            err.contains("Check failed"),
            "{what} must fail the schema check, got: {err}"
        );
    }
}
