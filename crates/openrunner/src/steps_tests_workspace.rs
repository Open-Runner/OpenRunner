//! What becomes of the workspace and the temp folder of a job on the host.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::self_repository_tests::WORKSPACE;
use super::{completion, job_log, sh_step};
use crate::config::ExecutionPolicy;
use crate::listener::tests::hosting;
use crate::setup::JobSettings;
use crate::setup::tests::{blobs, job_body, run_job, serving, settings};
use crate::test_files::host_env;

const FILES: usize = 1000;

fn host(root: &Path) -> JobSettings {
    let mut settings = settings(root);
    settings.execution_mode = ExecutionPolicy::Auto;
    settings.cwd = root.display().to_string();
    settings.env = host_env();
    settings
}

async fn serve(tls: &TlsMock, steps: &[Value]) {
    let mut body = job_body(tls);
    body["steps"] = json!(steps);
    serving(tls, &body).await;
    blobs(tls, 201).await;
}

/// Follows a directory while other work goes on in the same thread.
struct Watched {
    dir: PathBuf,
    was_full: bool,
    /// Whether it was seen while only a part of its files was gone.
    was_partly_removed: bool,
}

impl Watched {
    const fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            was_full: false,
            was_partly_removed: false,
        }
    }

    /// Reads the directory until it was seen half removed: each read holds up
    /// the removal.
    fn look(&mut self) {
        if self.was_partly_removed {
            return;
        }
        let count = fs::read_dir(&self.dir).map_or(0, Iterator::count);
        self.was_full |= count >= FILES;
        self.was_partly_removed |= self.was_full && (1..FILES).contains(&count);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn other_work_goes_on_while_the_files_of_a_job_are_removed() {
    let tls = TlsMock::start().await;
    let root = TempDir::new().unwrap();
    let fill = format!(
        "for dir in . \"$RUNNER_TEMP/many\"; do mkdir -p \"$dir\"; i=0; while [ $i -lt {FILES} ]; do : > \"$dir/$i\"; i=$((i+1)); done; done"
    );
    serve(&tls, &[sh_step("01", "fill", "success()", &fill)]).await;
    let mut watched = [
        Watched::new(root.path().join(WORKSPACE)),
        Watched::new(root.path().join("work/runner/_temp/many")),
    ];
    let watch = async {
        loop {
            watched.iter_mut().for_each(Watched::look);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        _ = run_job(&tls, hosting(host(root.path()))) => {}
        () = watch => {}
    }
    let log = job_log(&tls).await;
    assert_eq!(completion(&tls).await.0, "succeeded", "{log:#?}");
    for one in watched {
        let dir = one.dir.display();
        assert!(one.was_full, "{dir}: {log:#?}");
        assert!(one.was_partly_removed, "{dir}");
        assert_eq!(fs::read_dir(&one.dir).map_or(0, Iterator::count), 0);
    }
}

/// Holds the file `held` of the current directory and writes new files
/// there; it is no test of its own.
#[test]
#[ignore = "the job of a test below starts it as a process"]
fn holder() {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true);
    // No other program may remove the file while it is open.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
    let _held = options.open("held").unwrap();
    for number in 0..30_000 {
        fs::write(format!("new-{number}"), "").unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The next job must not find what a program of this one had open or still
/// wrote as the job ended.
#[tokio::test(flavor = "current_thread")]
async fn a_program_that_the_job_left_running_leaves_no_file_in_the_workspace() {
    let tls = TlsMock::start().await;
    let root = TempDir::new().unwrap();
    let leave = format!(
        "'{}' --ignored --exact steps::tests::workspace_tests::holder > /dev/null 2>&1 &\nwhile [ ! -f new-0 ]; do sleep 0.1; done",
        std::env::current_exe().unwrap().display(),
    );
    serve(&tls, &[sh_step("01", "leave", "success()", &leave)]).await;
    run_job(&tls, hosting(host(root.path()))).await;
    let log = job_log(&tls).await;
    assert_eq!(completion(&tls).await.0, "succeeded", "{log:#?}");
    assert_eq!(names(&root.path().join(WORKSPACE)), [] as [String; 0]);
    assert!(
        !log.iter().any(|line| line.contains("##[warning]")),
        "{log:#?}"
    );
}

fn names(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).unwrap();
    entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// Lets nobody remove the file until the answer is called.
#[cfg(target_os = "macos")]
fn hold(file: &Path) -> impl FnOnce() + use<> {
    let mark = |flag: &str, file: &Path| {
        let mut command = std::process::Command::new("/usr/bin/chflags");
        assert!(command.arg(flag).arg(file).status().unwrap().success());
    };
    mark("uchg", file);
    let file = file.to_owned();
    move || mark("nouchg", &file)
}

#[cfg(windows)]
fn hold(file: &Path) -> impl FnOnce() + use<> {
    let dir = file.parent().unwrap();
    let name = file.file_name().unwrap().to_str().unwrap();
    crate::test_files::unremovable(dir, name)
}

/// On Linux only the administrator can make such a file.
#[cfg(any(target_os = "macos", windows))]
#[tokio::test(flavor = "current_thread")]
async fn a_file_that_cannot_be_removed_is_named_in_the_log() {
    let tls = TlsMock::start().await;
    let root = TempDir::new().unwrap();
    let make = "mkdir sub; : > sub/held; : > other; while [ ! -f go ]; do sleep 0.1; done";
    serve(&tls, &[sh_step("01", "make", "success()", make)]).await;
    let workspace = root.path().join(WORKSPACE);
    let held = workspace.join("sub").join("held");
    let holding = async {
        while !workspace.join("other").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let release = hold(&held);
        fs::write(workspace.join("go"), "").unwrap();
        release
    };
    let (_, release) = tokio::join!(run_job(&tls, hosting(host(root.path()))), holding);
    let left = (names(&workspace), held.is_file());
    release();
    let log = job_log(&tls).await;
    // The job itself did all it had to do.
    assert_eq!(completion(&tls).await.0, "succeeded", "{log:#?}");
    assert_eq!(left, (vec!["sub".to_owned()], true));
    let shown = Path::new("sub").join("held");
    let warning = format!(
        "##[warning]The workspace holds files that could not be removed. The next job can find them: '{}'",
        shown.display()
    );
    assert!(log.contains(&warning), "{log:#?}");
}
