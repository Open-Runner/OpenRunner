//! What becomes of the workspace and the temp folder of a job on the host.

use std::fs;
use std::path::{Path, PathBuf};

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

const FILES: usize = 3000;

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

    fn look(&mut self) {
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
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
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
