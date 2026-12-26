//! Runs an action that is a Go program: the job builds it, then starts it.

use std::path::Path;

use openrunner_worker::containers::escape;
use openrunner_worker::process::Cancel;

use crate::action_exec::ProgramRun;
use crate::contexts::JobContexts;
use crate::script::{self, Job, Outcome, Sink};

const COMPILER: &str = "go";

/// Builds the program `script` of the action in `action_dir` and runs it in
/// the workspace.
pub(crate) async fn run(
    run: &mut ProgramRun<'_>,
    (action_dir, script): (&Path, &str),
    job: &mut Job<'_>,
    contexts: &mut JobContexts,
    cancel: &mut Cancel<'_>,
    log: &mut dyn Sink,
) -> Outcome {
    let compiler = if run.host.container.is_some() {
        COMPILER.to_owned()
    } else {
        match script::host_program(&run.script_host(), job, COMPILER) {
            Ok(compiler) => compiler,
            Err(outcome) => return outcome,
        }
    };
    let output = format!("{script}.out");
    let build = format!("build -o {} {}", escape(&output), escape(script));
    let directory = run.target(&action_dir.to_string_lossy());
    let build = (compiler.as_str(), build.as_str(), directory.as_str());
    let outcome = run.program(build, job, contexts, cancel, log).await;
    if outcome != Outcome::Succeeded {
        return outcome;
    }
    let program = run.target(&action_dir.join(output).to_string_lossy());
    let workspace = run.workspace(contexts);
    let program = (program.as_str(), "", workspace.as_str());
    run.program(program, job, contexts, cancel, log).await
}
