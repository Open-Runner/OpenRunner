use std::fs::{self, File};
use std::path::Path;
use std::time::Duration;

use flate2::Compression;
use flate2::write::GzEncoder;
use openrunner_protocol::http;
use openrunner_testkit::TlsMock;
use tar::{Builder, Header};
use tempfile::tempdir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::archive::sha256_file;

/// [`super::ensure_node`] in a job that nobody cancels.
async fn ensure_node(
    externals: &Path,
    spec: &NodeBundleSpec,
    client: &Client,
    locks: &NodeLocks,
    pause: fn(Duration) -> Duration,
) -> Result<PathBuf, NodeError> {
    let mut never = std::pin::pin!(std::future::pending());
    let mut cancel = Cancel::new(never.as_mut());
    super::ensure_node(externals, spec, client, locks, pause, &mut cancel).await
}

/// A cancel ends the download itself, and also the wait of a second job for it.
#[tokio::test(flavor = "current_thread")]
async fn a_cancel_ends_a_download_that_does_not() {
    let work = tempdir().unwrap();
    let tls = TlsMock::start().await;
    let stalled = ResponseTemplate::new(200).set_delay(Duration::from_secs(600));
    Mock::given(method("GET"))
        .respond_with(stalled)
        .mount(tls.server())
        .await;
    let spec = NodeBundleSpec {
        url: Box::leak(tls.url("/node.tar.gz").into_boxed_str()),
        extra_lib: None,
        ..*bundle_spec(NodeArch::Arm64, ContainerLibc::Glibc)
    };
    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let locks = NodeLocks::default();
    let asked = async {
        while tls.server().received_requests().await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let (told, _) = tokio::sync::watch::channel(false);
    let install = || async {
        let mut heard = told.subscribe();
        let mut signal = std::pin::pin!(async move {
            heard.wait_for(|told| *told).await.unwrap();
        });
        let mut cancel = Cancel::new(signal.as_mut());
        let pause = |_| Duration::ZERO;
        super::ensure_node(&externals, &spec, &client, &locks, pause, &mut cancel).await
    };
    let stop = async {
        asked.await;
        told.send_replace(true);
    };
    let both = async { tokio::join!(install(), install(), stop) };

    let ended = tokio::time::timeout(Duration::from_secs(20), both).await;
    let (first, second, ()) = ended.expect("the cancel did not end the download");
    for result in [first, second] {
        assert!(matches!(result, Err(NodeError::Canceled)), "{result:?}");
    }
    assert!(!externals.join("node24").exists());
    let left = fs::read_dir(externals.join(".tmp")).unwrap().count();
    assert_eq!(left, 0, "a file is left");
}

fn make_node_tarball(dir: &Path, top_dir: Option<&str>, content: &[u8]) -> (Vec<u8>, String) {
    let tar_path = dir.join("node.tar.gz");
    let Ok(file) = File::create(&tar_path) else {
        panic!("create tarball");
    };
    let encoder = GzEncoder::new(file, Compression::default());
    let mut builder = Builder::new(encoder);
    let entry_path = match top_dir {
        Some(prefix) => format!("{prefix}/bin/node"),
        None => "bin/node".to_owned(),
    };
    let mut header = Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_mode(0o755);
    header.set_cksum();
    if let Err(err) = builder.append_data(&mut header, &entry_path, content) {
        panic!("append tar entry: {err}");
    }
    let Ok(encoder) = builder.into_inner() else {
        panic!("flush tar");
    };
    if let Err(err) = encoder.finish() {
        panic!("finish gzip: {err}");
    }
    let Ok(digest) = sha256_file(&tar_path) else {
        panic!("hash tarball");
    };
    let Ok(bytes) = fs::read(&tar_path) else {
        panic!("read tarball");
    };
    (bytes, digest)
}

fn build_tls_client(tls: &TlsMock) -> Client {
    let Ok(client) = tls.trusting(http::client_builder()).build() else {
        panic!("build client");
    };
    client
}

#[test]
fn pinned_bundle_table_has_an_entry_for_each_linux_runtime() {
    let combinations = [
        (NodeArch::X64, ContainerLibc::Glibc, "node24", true),
        (NodeArch::Arm64, ContainerLibc::Glibc, "node24", true),
        (NodeArch::X64, ContainerLibc::Musl, "node24_alpine", false),
        (NodeArch::Arm64, ContainerLibc::Musl, "node24_alpine", true),
    ];
    for (arch, libc, dir_name, strip_top_dir) in combinations {
        let spec = bundle_spec(arch, libc);
        assert_eq!(spec.arch, arch);
        assert_eq!(spec.libc, libc);
        assert_eq!(spec.dir_name, dir_name);
        assert_eq!(spec.strip_top_dir, strip_top_dir);
        if matches!((arch, libc), (NodeArch::Arm64, ContainerLibc::Musl)) {
            assert_eq!(spec.extra_lib, Some(ALPINE_ARM64_LIBGCC));
        } else {
            assert_eq!(spec.extra_lib, None);
        }
        assert!(spec.url.starts_with("https://"), "{}", spec.url);
        assert_eq!(spec.sha256.len(), 64);
        assert!(spec.sha256.chars().all(|c| c.is_ascii_hexdigit()));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn ensure_node_downloads_verifies_extracts_and_reuses_cache() {
    let Ok(work) = tempdir() else {
        panic!("tempdir");
    };
    let (bytes, sha256) =
        make_node_tarball(work.path(), Some("node-linux"), b"#!/bin/sh\necho ok\n");
    let sha_static: &'static str = Box::leak(sha256.into_boxed_str());

    let tls = TlsMock::start().await;
    let url_static: &'static str = Box::leak(tls.url("/node.tar.gz").into_boxed_str());
    Mock::given(method("GET"))
        .and(path("/node.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .mount(tls.server())
        .await;

    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let spec = NodeBundleSpec {
        arch: NodeArch::Arm64,
        libc: ContainerLibc::Glibc,
        dir_name: "node24",
        url: url_static,
        sha256: sha_static,
        strip_top_dir: true,
        extra_lib: None,
        import_lib: None,
    };
    let locks = NodeLocks::default();

    let Ok(bin) = ensure_node(&externals, &spec, &client, &locks, |_| Duration::ZERO).await else {
        panic!("first ensure_node");
    };
    assert_eq!(bin, externals.join("node24/bin/node"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = fs::metadata(&bin) else {
            panic!("bin metadata");
        };
        assert_ne!(meta.permissions().mode() & 0o111, 0);
    }

    let Ok(cached) = ensure_node(&externals, &spec, &client, &locks, |_| Duration::ZERO).await
    else {
        panic!("second ensure_node");
    };
    assert_eq!(cached, bin);
    let Some(reqs) = tls.server().received_requests().await else {
        panic!("received requests");
    };
    assert_eq!(reqs.len(), 1);
}

/// An update of the program can pin another version for the same directory.
/// Two processes share the runtimes of a data directory. Each has locks of its
/// own, and the second one must not take away what the first one uses.
#[tokio::test(flavor = "current_thread")]
async fn two_processes_install_a_runtime_once() {
    let work = tempdir().unwrap();
    let (bytes, sha256) = make_node_tarball(work.path(), Some("node"), b"new");
    let tls = TlsMock::start().await;
    let answer = ResponseTemplate::new(200)
        .set_body_bytes(bytes)
        .set_delay(Duration::from_millis(100));
    Mock::given(method("GET"))
        .respond_with(answer)
        .mount(tls.server())
        .await;
    let spec = NodeBundleSpec {
        url: Box::leak(tls.url("/node.tar.gz").into_boxed_str()),
        sha256: Box::leak(sha256.into_boxed_str()),
        ..*bundle_spec(NodeArch::X64, ContainerLibc::Glibc)
    };
    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let install = || async {
        let locks = NodeLocks::default();
        ensure_node(&externals, &spec, &client, &locks, |_| Duration::ZERO).await
    };
    let (first, second) = tokio::join!(install(), install());
    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(tls.server().received_requests().await.unwrap().len(), 1);
}

/// The marker was empty before it named the archives.
#[tokio::test(flavor = "current_thread")]
async fn ensure_node_replaces_a_runtime_of_another_version() {
    let work = tempdir().unwrap();
    let (bytes, sha256) = make_node_tarball(work.path(), Some("node"), b"new");
    let tls = TlsMock::start().await;
    Mock::given(method("GET"))
        .and(path("/node.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .mount(tls.server())
        .await;
    let spec = NodeBundleSpec {
        url: Box::leak(tls.url("/node.tar.gz").into_boxed_str()),
        sha256: Box::leak(sha256.into_boxed_str()),
        ..*bundle_spec(NodeArch::X64, ContainerLibc::Glibc)
    };
    let client = build_tls_client(&tls);
    let locks = NodeLocks::default();
    for marker in ["", &"0".repeat(64)] {
        let externals = tempdir().unwrap();
        let dir = externals.path().join("node24");
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin/node"), "old").unwrap();
        fs::write(dir.join("left"), "").unwrap();
        fs::write(dir.join(".completed"), marker).unwrap();
        let bin = ensure_node(externals.path(), &spec, &client, &locks, |_| Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(bin).unwrap(), "new", "{marker:?}");
        assert!(!dir.join("left").exists());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn ensure_node_extracts_musl_without_stripping_and_refuses_bad_checksum() {
    let Ok(work) = tempdir() else {
        panic!("tempdir");
    };
    let (bytes, sha256) = make_node_tarball(work.path(), None, b"musl-node");
    let sha_static: &'static str = Box::leak(sha256.into_boxed_str());

    let tls = TlsMock::start().await;
    let ok_url: &'static str = Box::leak(tls.url("/alpine.tar.gz").into_boxed_str());
    Mock::given(method("GET"))
        .and(path("/alpine.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .mount(tls.server())
        .await;

    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let locks = NodeLocks::default();

    let bad_spec = NodeBundleSpec {
        arch: NodeArch::X64,
        libc: ContainerLibc::Musl,
        dir_name: "node24_alpine",
        url: ok_url,
        sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        strip_top_dir: false,
        extra_lib: None,
        import_lib: None,
    };
    let err = ensure_node(&externals, &bad_spec, &client, &locks, |_| Duration::ZERO).await;
    assert!(matches!(err, Err(NodeError::ChecksumMismatch { .. })));
    assert!(!externals.join("node24_alpine").exists());

    let good_spec = NodeBundleSpec {
        sha256: sha_static,
        ..bad_spec
    };
    let Ok(bin) = ensure_node(&externals, &good_spec, &client, &locks, |_| Duration::ZERO).await
    else {
        panic!("good alpine ensure_node");
    };
    assert_eq!(bin, externals.join("node24_alpine/bin/node"));
}

#[test]
fn parse_libc_probe_output_distinguishes_musl_and_glibc() {
    assert_eq!(
        parse_libc_probe_output(&["musl".to_owned()]),
        ContainerLibc::Musl
    );
    assert_eq!(
        parse_libc_probe_output(&["  musl ".to_owned()]),
        ContainerLibc::Musl
    );
    assert_eq!(
        parse_libc_probe_output(&["glibc".to_owned()]),
        ContainerLibc::Glibc
    );
    assert_eq!(parse_libc_probe_output(&[]), ContainerLibc::Glibc);
}

fn gzip_tar_segment(path: &str, data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = Builder::new(&mut encoder);
        let mut header = Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        if let Err(err) = builder.append_data(&mut header, path, data) {
            panic!("append apk segment: {err}");
        }
        if let Err(err) = builder.finish() {
            panic!("finish tar segment: {err}");
        }
    }
    let Ok(bytes) = encoder.finish() else {
        panic!("finish gzip segment");
    };
    bytes
}

fn sha256_bytes(dir: &Path, name: &str, bytes: &[u8]) -> &'static str {
    let p = dir.join(name);
    assert!(fs::write(&p, bytes).is_ok());
    let Ok(digest) = sha256_file(&p) else {
        panic!("hash bytes");
    };
    Box::leak(digest.into_boxed_str())
}

#[tokio::test(flavor = "current_thread")]
async fn ensure_node_extracts_extra_lib_from_multi_stream_apk_and_revalidates() {
    let Ok(work) = tempdir() else {
        panic!("tempdir");
    };
    let (node_bytes, node_sha) = make_node_tarball(work.path(), Some("node-arm64"), b"musl-arm64");
    let node_sha_static: &'static str = Box::leak(node_sha.into_boxed_str());

    let mut apk_bytes = gzip_tar_segment(".PKGINFO", b"pkgname = libgcc\n");
    apk_bytes.extend_from_slice(&gzip_tar_segment("usr/lib/libgcc_s.so.1", b"ELF-LIBGCC"));
    let apk_sha = sha256_bytes(work.path(), "libgcc.apk", &apk_bytes);

    let tls = TlsMock::start().await;
    let node_url: &'static str = Box::leak(tls.url("/node.tar.gz").into_boxed_str());
    let apk_url: &'static str = Box::leak(tls.url("/libgcc.apk").into_boxed_str());
    Mock::given(method("GET"))
        .and(path("/node.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(node_bytes))
        .mount(tls.server())
        .await;
    Mock::given(method("GET"))
        .and(path("/libgcc.apk"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(apk_bytes))
        .mount(tls.server())
        .await;

    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let locks = NodeLocks::default();
    let spec = NodeBundleSpec {
        arch: NodeArch::Arm64,
        libc: ContainerLibc::Musl,
        dir_name: "node24_alpine",
        url: node_url,
        sha256: node_sha_static,
        strip_top_dir: true,
        extra_lib: Some(ExtraSharedLib {
            url: apk_url,
            sha256: apk_sha,
            archive_member: "usr/lib/libgcc_s.so.1",
            target_rel: "lib/libgcc_s.so.1",
        }),
        import_lib: None,
    };

    let Ok(bin) = ensure_node(&externals, &spec, &client, &locks, |_| Duration::ZERO).await else {
        panic!("ensure_node with extra lib");
    };
    assert_eq!(bin, externals.join("node24_alpine/bin/node"));
    let lib_path = externals.join("node24_alpine/lib/libgcc_s.so.1");
    assert_eq!(
        fs::read(&lib_path).ok().as_deref(),
        Some(b"ELF-LIBGCC".as_slice())
    );

    assert!(fs::remove_file(&lib_path).is_ok());
    assert!(
        ensure_node(&externals, &spec, &client, &locks, |_| Duration::ZERO)
            .await
            .is_ok()
    );
    assert_eq!(
        fs::read(&lib_path).ok().as_deref(),
        Some(b"ELF-LIBGCC".as_slice())
    );
}

#[tokio::test(flavor = "current_thread")]
async fn ensure_node_refuses_bad_extra_lib_checksum_or_missing_member() {
    let Ok(work) = tempdir() else {
        panic!("tempdir");
    };
    let (node_bytes, node_sha) = make_node_tarball(work.path(), Some("node-arm64"), b"musl-arm64");
    let node_sha_static: &'static str = Box::leak(node_sha.into_boxed_str());

    let apk_no_lib = gzip_tar_segment(".PKGINFO", b"pkgname = empty\n");
    let missing_sha = sha256_bytes(work.path(), "missing.apk", &apk_no_lib);

    let tls = TlsMock::start().await;
    let node_url: &'static str = Box::leak(tls.url("/node.tar.gz").into_boxed_str());
    let apk_url: &'static str = Box::leak(tls.url("/missing.apk").into_boxed_str());
    Mock::given(method("GET"))
        .and(path("/node.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(node_bytes))
        .mount(tls.server())
        .await;
    Mock::given(method("GET"))
        .and(path("/missing.apk"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(apk_no_lib))
        .mount(tls.server())
        .await;

    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let locks = NodeLocks::default();

    let bad_hash = NodeBundleSpec {
        arch: NodeArch::Arm64,
        libc: ContainerLibc::Musl,
        dir_name: "node24_alpine",
        url: node_url,
        sha256: node_sha_static,
        strip_top_dir: true,
        extra_lib: Some(ExtraSharedLib {
            url: apk_url,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            archive_member: "usr/lib/libgcc_s.so.1",
            target_rel: "lib/libgcc_s.so.1",
        }),
        import_lib: None,
    };
    let err_hash = ensure_node(&externals, &bad_hash, &client, &locks, |_| Duration::ZERO).await;
    assert!(matches!(err_hash, Err(NodeError::ChecksumMismatch { .. })));

    let missing_member = NodeBundleSpec {
        extra_lib: Some(ExtraSharedLib {
            url: apk_url,
            sha256: missing_sha,
            archive_member: "usr/lib/libgcc_s.so.1",
            target_rel: "lib/libgcc_s.so.1",
        }),
        ..bad_hash
    };
    let err_missing = ensure_node(&externals, &missing_member, &client, &locks, |_| {
        Duration::ZERO
    })
    .await;
    assert!(matches!(
        err_missing,
        Err(NodeError::MissingExtraLib { .. })
    ));
    assert!(!externals.join("node24_alpine").exists());
}

/// Serves a program and its import library. Gives their specification.
async fn windows_runtime(dir: &Path, tls: &TlsMock) -> NodeBundleSpec {
    for (at, bytes) in [("/node.exe", "program"), ("/node.lib", "library")] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
            .mount(tls.server())
            .await;
    }
    NodeBundleSpec {
        url: Box::leak(tls.url("/node.exe").into_boxed_str()),
        sha256: sha256_bytes(dir, "program", b"program"),
        import_lib: Some(ImportLib {
            url: Box::leak(tls.url("/node.lib").into_boxed_str()),
            sha256: sha256_bytes(dir, "library", b"library"),
        }),
        ..*windows_bundle_spec(NodeArch::X64)
    }
}

/// The two files of `win-x64` and `win-arm64` go to `node24/bin`.
#[tokio::test(flavor = "current_thread")]
async fn a_windows_runtime_is_a_program_and_its_import_library() {
    let work = tempdir().unwrap();
    let tls = TlsMock::start().await;
    let spec = windows_runtime(work.path(), &tls).await;
    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let locks = NodeLocks::default();
    let install = || ensure_node(&externals, &spec, &client, &locks, |_| Duration::ZERO);

    let bin = install().await.unwrap();
    assert_eq!(bin, externals.join("node24/bin/node.exe"));
    let library = externals.join("node24/bin/node.lib");
    assert_eq!(fs::read_to_string(&bin).unwrap(), "program");
    assert_eq!(fs::read_to_string(&library).unwrap(), "library");
    install().await.unwrap();
    assert_eq!(tls.server().received_requests().await.unwrap().len(), 2);

    fs::remove_file(&library).unwrap();
    install().await.unwrap();
    assert_eq!(fs::read_to_string(&library).unwrap(), "library");
}

#[tokio::test(flavor = "current_thread")]
async fn a_windows_runtime_with_a_wrong_file_is_refused() {
    let work = tempdir().unwrap();
    let tls = TlsMock::start().await;
    let good = windows_runtime(work.path(), &tls).await;
    let wrong = "0000000000000000000000000000000000000000000000000000000000000000";
    let library = good.import_lib.unwrap();
    let wrong_program = NodeBundleSpec {
        sha256: wrong,
        ..good
    };
    let wrong_library = NodeBundleSpec {
        import_lib: Some(ImportLib {
            sha256: wrong,
            ..library
        }),
        ..good
    };
    let client = build_tls_client(&tls);
    let externals = work.path().join("externals");
    let locks = NodeLocks::default();
    for spec in [wrong_program, wrong_library] {
        let result = ensure_node(&externals, &spec, &client, &locks, |_| Duration::ZERO).await;
        assert!(
            matches!(result, Err(NodeError::ChecksumMismatch { .. })),
            "{result:?}"
        );
        assert!(!externals.join("node24").exists());
        assert_eq!(
            fs::read_dir(externals.join(".tmp")).unwrap().count(),
            0,
            "a file is left"
        );
    }
}

/// The values are in the published `SHASUMS256.txt` of the version.
#[test]
fn the_windows_runtimes_are_pinned() {
    for (arch, name, program, library) in [
        (
            NodeArch::X64,
            "win-x64",
            "48d1892809ac34d21aed7b21b3fbf6d6a4273b34a6637215e02f2d8fcefcb38e",
            "a0a84aa03917b578d286010b7521837e9ff1136ffb2e4a406c14316c33fd06f7",
        ),
        (
            NodeArch::Arm64,
            "win-arm64",
            "d195496fd982b3eb399836039a4e94a110c887aa500d33ac3e4c0a4f347de096",
            "2c0c3215d59c09d7c136da4949696dae121a299e9bdfc64cd9130a58610af63d",
        ),
    ] {
        let spec = windows_bundle_spec(arch);
        let import = spec.import_lib.unwrap();
        assert_eq!((spec.arch, spec.dir_name), (arch, "node24"));
        assert_eq!((spec.sha256, import.sha256), (program, library));
        let base = bundle_spec(arch, ContainerLibc::Glibc).url;
        let base = base.rsplit_once('/').unwrap().0;
        assert_eq!(spec.url, format!("{base}/{name}/node.exe"));
        assert_eq!(import.url, format!("{base}/{name}/node.lib"));
    }
}

#[cfg(windows)]
#[test]
fn this_machine_uses_the_windows_runtime() {
    assert_eq!(host_libc(), None);
    for arch in [NodeArch::X64, NodeArch::Arm64] {
        let spec = host_bundle_spec(arch, host_libc()).unwrap();
        assert_eq!(spec, windows_bundle_spec(arch));
    }
}

#[cfg(not(windows))]
#[test]
fn darwin_and_host_bundle_spec_cover_arm64_and_refuse_x64() {
    let darwin = host_bundle_spec(NodeArch::Arm64, None).unwrap();
    assert_eq!(darwin.dir_name, "node24_darwin");
    assert_eq!(darwin.arch, NodeArch::Arm64);
    assert!(darwin.url.contains("darwin-arm64.tar.gz"));

    let glibc = Some(ContainerLibc::Glibc);
    let linux = host_bundle_spec(NodeArch::X64, glibc).unwrap();
    assert!(linux.url.contains("linux-x64.tar.gz"));
    assert_ne!(darwin.dir_name, linux.dir_name);

    assert!(matches!(
        darwin_bundle_spec(NodeArch::X64),
        Err(NodeError::UnsupportedArch("x86_64"))
    ));
    assert!(matches!(
        host_bundle_spec(NodeArch::X64, None),
        Err(NodeError::UnsupportedArch("x86_64"))
    ));
}

/// The loaders of a system, the loader that its shell names, and its libc.
const SYSTEMS: [(&[&str], &str, ContainerLibc); 6] = [
    (&[], "/lib64/ld-linux-x86-64.so.2", ContainerLibc::Glibc),
    (
        &["ld-linux-aarch64.so.1"],
        "/lib/ld-linux-aarch64.so.1",
        ContainerLibc::Glibc,
    ),
    // Ubuntu with the package `musl`.
    (
        &["ld-linux-aarch64.so.1", "ld-musl-aarch64.so.1"],
        "/lib/ld-linux-aarch64.so.1",
        ContainerLibc::Glibc,
    ),
    // The same on x64, where the loader of glibc is in another directory.
    (
        &["ld-musl-x86_64.so.1"],
        "/lib64/ld-linux-x86-64.so.2",
        ContainerLibc::Glibc,
    ),
    (
        &["ld-musl-aarch64.so.1"],
        "/lib/ld-musl-aarch64.so.1",
        ContainerLibc::Musl,
    ),
    // Alpine with the package `gcompat`.
    (
        &["ld-linux-aarch64.so.1", "ld-musl-aarch64.so.1"],
        "/lib/ld-musl-aarch64.so.1",
        ContainerLibc::Musl,
    ),
];

/// Lays a system of `SYSTEMS` out and gives its directory and its shell.
fn system(loaders: &[&str], named: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    for loader in loaders {
        fs::write(dir.path().join(loader), "").unwrap();
    }
    let shell = dir.path().join("sh");
    let program = [b"\x7fELF\x02\xff\0", named.as_bytes(), b"\0\xfe"].concat();
    fs::write(&shell, program).unwrap();
    (dir, shell)
}

#[test]
fn the_shell_of_the_system_tells_its_libc_beside_a_foreign_loader() {
    for (loaders, named, libc) in SYSTEMS {
        let (dir, shell) = system(loaders, named);
        let found = detect_host_libc_in(dir.path(), &shell);
        assert_eq!(found, libc, "{loaders:?} {named}");
    }
    let (dir, shell) = system(&["ld-musl-x86_64.so.1"], "");
    assert_eq!(detect_host_libc_in(dir.path(), &shell), ContainerLibc::Musl);
    fs::remove_file(&shell).unwrap();
    assert_eq!(detect_host_libc_in(dir.path(), &shell), ContainerLibc::Musl);
}

#[cfg(unix)]
#[test]
fn the_probe_of_a_container_finds_the_same_libc() {
    for (loaders, named, libc) in SYSTEMS {
        let (dir, shell) = system(loaders, named);
        let probe = libc_probe(&dir.path().to_string_lossy(), &shell.to_string_lossy());
        let ran = std::process::Command::new("sh")
            .args(["-c", &probe])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(ran.stderr).unwrap(), "");
        let lines = [String::from_utf8(ran.stdout).unwrap()];
        assert_eq!(parse_libc_probe_output(&lines), libc, "{loaders:?} {named}");
    }
}

/// Another engine does not know the container.
#[cfg(unix)]
#[tokio::test]
async fn the_probe_of_a_container_asks_the_engine_of_the_job() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempdir().unwrap();
    let docker = dir.path().join("docker");
    let script = "#!/bin/sh\n[ \"$DOCKER_HOST\" = tcp://engine:2375 ] || exit 1\necho musl\n";
    fs::write(&docker, script).unwrap();
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("DOCKER_HOST".to_owned(), "tcp://engine:2375".to_owned())];
    let (docker, waits) = (docker.to_string_lossy(), Waits::default());
    let probed = detect_container_libc(&docker, "c1", &env, dir.path(), waits, None).await;
    assert_eq!(probed, ContainerLibc::Musl);
}
