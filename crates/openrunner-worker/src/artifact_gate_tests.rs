use tempfile::TempDir;

use super::*;

/// The gate as a compiler leaves it.
const PLAIN: &str = "function isGhes(){const h=new URL(process.env['GITHUB_SERVER_URL']||'https://github.com').hostname.toUpperCase();return h!=='GITHUB.COM'&&!h.endsWith('.GHE.COM')&&!h.endsWith('.LOCALHOST')}";
/// The gate as a bundler that shortens names writes it.
const SHORT: &str = r#"function $K(){let e=new URL(process.env.GITHUB_SERVER_URL||"https://github.com").hostname.toUpperCase(),r=e==="GITHUB.COM",n=e.endsWith(".GHE.COM"),i=e.endsWith(".LOCALHOST");return!r&&!n&&!i}"#;
const REFUSES: &str = "upload(){if(isGhes()){throw new GHESNotSupportedError()}}";

fn opened(script: &str) -> Option<String> {
    let opened = Gate::new().unwrap().opened(script.as_bytes());
    opened.map(|script| String::from_utf8(script).unwrap())
}

#[test]
fn only_the_last_host_of_the_gate_goes_in_every_quoting() {
    for gate in [
        PLAIN.to_owned(),
        SHORT.to_owned(),
        PLAIN.replace('\'', "\""),
        PLAIN.replace('\'', "`"),
        PLAIN.replace("&&!h.endsWith('.L", "\n    && !h.endsWith( '.L"),
    ] {
        let script = format!("{gate}\n{REFUSES}");
        let expected = script.replace(".LOCALHOST", "");
        assert_eq!(opened(&script), Some(expected.clone()));
        assert_eq!(opened(&expected), None, "it is opened only once");
    }
}

#[test]
fn every_gate_of_a_script_opens() {
    let script = format!("{PLAIN}{REFUSES}{SHORT}");
    assert_eq!(opened(&script), Some(script.replace(".LOCALHOST", "")));
}

/// An HTTP client trusts each address whose host passes a test with small
/// letters, so that one must stay.
#[test]
fn the_tests_of_other_libraries_stay() {
    let trusts = r#"if(n.hostname.endsWith(".localhost")){return true}"#;
    let other = "function local(h){return h.toUpperCase().endsWith('.LOCALHOST')}";
    let gate = PLAIN.replace(".LOCALHOST", "");
    let script = |gate: &str| format!("{other}\n{trusts}{gate}{REFUSES}\n{other}");
    assert_eq!(opened(&script(PLAIN)), Some(script(&gate)));
}

#[test]
fn a_script_that_does_not_refuse_artifacts_stays() {
    let apart = PLAIN.replace(
        "&&!h.endsWith('.L",
        &format!("{}!h.endsWith('.L", " ".repeat(200)),
    );
    for script in [
        PLAIN.to_owned(),
        REFUSES.to_owned(),
        format!("{PLAIN}{}", REFUSES.replace("GHESNot", "Not")),
        format!("{apart}{REFUSES}"),
        String::new(),
    ] {
        assert_eq!(opened(&script), None, "{script}");
    }
}

#[test]
fn a_script_that_is_no_text_keeps_its_other_bytes() {
    let mut script = b"\xff\xfe".to_vec();
    script.extend(format!("{PLAIN}{REFUSES}").bytes());
    script.push(0xff);
    let opened = Gate::new().unwrap().opened(&script).unwrap();
    assert_eq!(opened.len(), script.len() - HOST.len());
    assert!(opened.starts_with(b"\xff\xfe") && opened.ends_with(b"\xff"));
}

/// The manifests of one repository name scripts in any of its directories.
#[test]
fn the_scripts_in_every_directory_open_and_other_files_stay() {
    let root = TempDir::new().unwrap();
    let dir = root.path().join("action");
    fs::create_dir_all(dir.join("dist/merge")).unwrap();
    let script = format!("{PLAIN}{REFUSES}");
    let scripts = ["main.js", "dist/index.cjs", "dist/merge/index.mjs"];
    let others = ["README.md", "dist/index.js.map", "js"];
    for name in scripts.iter().chain(&others) {
        fs::write(dir.join(name), &script).unwrap();
    }
    open(&dir).unwrap();
    let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap();
    for name in scripts {
        assert_eq!(read(name), script.replace(".LOCALHOST", ""), "{name}");
    }
    for name in others {
        assert_eq!(read(name), script, "{name}");
    }
    let count = |dir: &Path| fs::read_dir(dir).unwrap().count();
    assert_eq!(count(&dir) + count(&dir.join("dist")), 7);
}

/// The archive of an action can hold links to anywhere.
#[test]
#[cfg(unix)]
fn a_file_outside_the_directory_stays_and_the_mode_is_kept() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    let root = TempDir::new().unwrap();
    let (dir, outside) = (root.path().join("action"), root.path().join("outside"));
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&outside).unwrap();
    let script = format!("{PLAIN}{REFUSES}");
    let (linked, shared) = (outside.join("linked.js"), outside.join("shared.js"));
    fs::write(&linked, &script).unwrap();
    fs::write(&shared, &script).unwrap();
    symlink(&linked, dir.join("linked.js")).unwrap();
    symlink(&outside, dir.join("outside")).unwrap();
    fs::hard_link(&shared, dir.join("shared.js")).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o750)).unwrap();
    open(&dir).unwrap();
    assert_eq!(fs::read_to_string(&linked).unwrap(), script);
    assert_eq!(fs::read_to_string(&shared).unwrap(), script);
    let own = dir.join("shared.js");
    assert_ne!(fs::read_to_string(&own).unwrap(), script);
    assert_eq!(
        fs::metadata(&own).unwrap().permissions().mode() & 0o777,
        0o750
    );
}

#[test]
fn the_changed_scripts_have_a_limit() {
    let root = TempDir::new().unwrap();
    let path = root.path().join("main.js");
    let script = format!("{PLAIN}{REFUSES}");
    fs::write(&path, &script).unwrap();
    let gate = Gate::new().unwrap();
    let size = script.len() - HOST.len();
    let mut left = size - 1;
    open_script(&gate, &path, &mut left).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), script);
    let mut left = size;
    open_script(&gate, &path, &mut left).unwrap();
    assert_eq!(left, 0);
    assert_ne!(fs::read_to_string(&path).unwrap(), script);
    // A script over the limit of one file is not read.
    let large = root.path().join("large.js");
    fs::write(&large, &script).unwrap();
    let file = File::options().write(true).open(&large).unwrap();
    file.set_len(MAX_SCRIPT_BYTES + 1).unwrap();
    open_script(&gate, &large, &mut usize::MAX.clone()).unwrap();
    assert_eq!(fs::metadata(&large).unwrap().len(), MAX_SCRIPT_BYTES + 1);
}
