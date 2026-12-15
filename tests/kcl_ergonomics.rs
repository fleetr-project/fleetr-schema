//! Settles the KCL ergonomics hypotheses recorded in docs/kcl-ergonomics.md:
//! `import fleetr` from an on-disk package, and multi-file manifests.

use kcl_api::gpyrpc::ExecProgramArgs;
use kcl_api::service::service_impl::KclServiceImpl as API;
use std::path::{Path, PathBuf};

const SCHEMA: &str = include_str!("../fleetr.k");

/// A scratch directory removed on drop.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let p = std::env::temp_dir().join(format!("fleetr-schema-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(work_dir: &Path, files: &[PathBuf]) -> Result<String, String> {
    let args = ExecProgramArgs {
        work_dir: work_dir.display().to_string(),
        k_filename_list: files.iter().map(|f| f.display().to_string()).collect(),
        disable_none: true,
        ..Default::default()
    };
    let r = API::default()
        .exec_program(&args)
        .map_err(|e| format!("{e:#}"))?;
    if !r.err_message.is_empty() {
        return Err(r.err_message);
    }
    Ok(r.json_result)
}

/// Evaluate one in-memory manifest with the schema prepended: the form fleetr-ctl uses today.
fn in_scope(manifest: &str) -> serde_json::Value {
    let args = ExecProgramArgs {
        k_filename_list: vec!["manifest.k".to_string()],
        k_code_list: vec![format!("{SCHEMA}\n{manifest}")],
        disable_none: true,
        ..Default::default()
    };
    let r = API::default().exec_program(&args).unwrap();
    assert!(r.err_message.is_empty(), "{}", r.err_message);
    serde_json::from_str(&r.json_result).unwrap()
}

const WEB_BODY: &str = r#"Deployment {
    metadata = ObjectMeta {name = "web", labels = {tier = "front"}}
    spec = DeploymentSpec {
        replicas = 2
        selector = {app = "web"}
        template = PodTemplate {
            labels = {app = "web"}
            spec = PodSpec {
                containers = [Container {name = "app", image = "oci:/var/lib/fleetr/app"}]
            }
        }
    }
}"#;

/// Qualify every schema name with `fleetr.` the way an importing manifest must.
fn qualified(body: &str) -> String {
    let mut out = body.to_string();
    for s in [
        "Deployment",
        "ObjectMeta",
        "DeploymentSpec",
        "PodTemplate",
        "PodSpec",
        "Container",
    ] {
        out = out.replace(&format!("{s} {{"), &format!("fleetr.{s} {{"));
    }
    out
}

#[test]
fn import_fleetr_matches_in_scope_form() {
    let d = Dir::new("import");
    d.write("fleetr.k", SCHEMA);
    let m = d.write(
        "main.k",
        &format!("import fleetr\n\nweb = {}\n", qualified(WEB_BODY)),
    );
    let imported: serde_json::Value = serde_json::from_str(&run(&d.0, &[m]).unwrap()).unwrap();
    let local = in_scope(&format!("web = {WEB_BODY}\n"));
    assert_eq!(
        imported, local,
        "import form must evaluate like the in-scope form"
    );
    assert_eq!(imported["web"]["kind"], "Deployment");
}

/// The layout the language server needs for completion (see docs/kcl-ergonomics.md):
/// the schema as package directory `fleetr/` plus a `kcl.mod`. The evaluator must accept it too.
#[test]
fn import_fleetr_from_package_dir_with_kcl_mod() {
    let d = Dir::new("import-pkg");
    d.write("fleetr/fleetr.k", SCHEMA);
    d.write(
        "kcl.mod",
        "[package]\nname = \"manifests\"\nedition = \"v0.13.3\"\nversion = \"0.0.1\"\n",
    );
    let m = d.write(
        "main.k",
        &format!("import fleetr\n\nweb = {}\n", qualified(WEB_BODY)),
    );
    let imported: serde_json::Value = serde_json::from_str(&run(&d.0, &[m]).unwrap()).unwrap();
    assert_eq!(imported, in_scope(&format!("web = {WEB_BODY}\n")));
}

#[test]
fn import_fleetr_reports_type_errors_in_the_manifest() {
    let d = Dir::new("import-err");
    d.write("fleetr.k", SCHEMA);
    let bad = qualified(WEB_BODY).replace("replicas = 2", "replicas = \"two\"");
    let m = d.write("main.k", &format!("import fleetr\n\nweb = {bad}\n"));
    let err = run(&d.0, &[m]).expect_err("a string replicas must be rejected");
    assert!(
        err.contains("main.k"),
        "error must name the manifest: {err}"
    );
    assert!(err.contains("expected int"), "{err}");
}

#[test]
fn import_fleetr_fails_without_the_package_on_disk() {
    // The embedded loader resolves imports from disk only: this is why fleetr-ctl
    // still prepends the schema text (see docs/kcl-ergonomics.md).
    let d = Dir::new("import-missing");
    let m = d.write(
        "main.k",
        "import fleetr\n\nx = fleetr.Resources {cpuMillis = 1, memoryBytes = 1}\n",
    );
    let err = run(&d.0, &[m]).expect_err("no fleetr.k on disk: import must fail");
    assert!(err.to_lowercase().contains("fleetr"), "{err}");
}

const COMMON: &str = r#"labels = {app = "web"}
image = "oci:/var/lib/fleetr/app"
"#;

fn objects(replicas: &str) -> String {
    format!(
        r#"
web = Deployment {{
    metadata = ObjectMeta {{name = "web", labels = labels}}
    spec = DeploymentSpec {{
        replicas = {replicas}
        selector = labels
        template = PodTemplate {{
            labels = labels
            spec = PodSpec {{containers = [Container {{name = "app", image = image}}]}}
        }}
    }}
}}
"#
    )
}

#[test]
fn multi_file_manifest_is_one_program() {
    let schema_and_common = format!("{SCHEMA}\n{COMMON}");
    let eval = |codes: Vec<String>| {
        let args = ExecProgramArgs {
            k_filename_list: vec!["common.k".to_string(), "objects.k".to_string()],
            k_code_list: codes,
            disable_none: true,
            ..Default::default()
        };
        API::default().exec_program(&args)
    };
    // Valid: objects.k uses `labels` and `image` from common.k and the schema from common.k's prefix.
    let r = eval(vec![schema_and_common.clone(), objects("2")]).unwrap();
    assert!(r.err_message.is_empty(), "{}", r.err_message);
    let v: serde_json::Value = serde_json::from_str(&r.json_result).unwrap();
    assert_eq!(v["web"]["spec"]["replicas"], 2);
    assert_eq!(v["web"]["spec"]["selector"]["app"], "web");
    assert_eq!(v["image"], "oci:/var/lib/fleetr/app");

    // Invalid: the type error is in the second file and must be reported against it.
    let err = match eval(vec![schema_and_common, objects("\"two\"")]) {
        Err(e) => format!("{e:#}"),
        Ok(r) => r.err_message,
    };
    assert!(
        err.contains("objects.k"),
        "error must name the second file: {err}"
    );
    assert!(err.contains("expected int"), "{err}");
}

#[test]
fn multi_file_on_disk_with_import() {
    let d = Dir::new("multi");
    d.write("fleetr.k", SCHEMA);
    let common = d.write("common.k", COMMON);
    let objs = d.write(
        "objects.k",
        &format!("import fleetr\n{}", qualified(&objects("2"))),
    );
    let v: serde_json::Value = serde_json::from_str(&run(&d.0, &[common, objs]).unwrap()).unwrap();
    assert_eq!(v["web"]["spec"]["replicas"], 2);
}
