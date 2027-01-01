# Skill for AI Coding Agents

The OpenRunner skill lets your AI coding agent move the GitHub Actions jobs of a repository onto your OpenRunner server. You do not have to know workflow files, runner labels, or Docker: the agent reads your project, tells you what it found, asks for your choices, and makes the changes.

## Before You Start

- **OpenRunner is installed on a server or on your computer.** The skill does not install it. The [Quick Start](getting-started.md) shows how.
- **The repository is on your computer**, with at least one workflow file in it.
- **The GitHub CLI (`gh`) is signed in.** `gh auth status` shows it, and `gh auth login` signs you in. A repository on a [Gitea or Forgejo](gitea.md) server needs no `gh`; the agent tells you how to give it a token without showing it in the conversation.

## Install the Skill

Choose your agent. You install the skill once, and it then works in all your projects.

=== "Claude Code"

    Write this in Claude Code:

    ```text
    /plugin install openrunner --marketplace Open-Runner/OpenRunner
    ```

    To get new versions by itself, open `/plugin`, choose **Marketplaces**, then `openrunner`, and turn on auto-update once.

=== "Codex"

    Run these in a terminal:

    ```sh
    codex plugin marketplace add Open-Runner/OpenRunner
    codex plugin add openrunner@openrunner
    ```

    New versions come by themselves.

=== "OpenCode"

    Run this in a terminal:

    ```sh
    opencode plugin add 'github:Open-Runner/OpenRunner#main::path:plugins/openrunner'
    ```

    New versions come by themselves.

=== "Copilot CLI"

    Run these in a terminal:

    ```sh
    copilot plugin marketplace add Open-Runner/OpenRunner
    copilot plugin install openrunner@openrunner
    ```

    To get a new version:

    ```sh
    copilot plugin update openrunner
    ```

=== "Devin"

    Run this in a terminal:

    ```sh
    devin plugins install 'Open-Runner/OpenRunner#plugins/openrunner'
    ```

    To get a new version:

    ```sh
    devin plugins update openrunner
    ```

=== "Antigravity"

    Run this in a terminal:

    ```sh
    agy plugin install https://github.com/Open-Runner/OpenRunner/tree/main/plugins/openrunner
    ```

    To get a new version, run the same command again.

Start the agent again after the installation if it was open.

## Use It

1. Open the folder of your repository in the agent.
2. Write what you want in your own words, in any language. For example:

    ```text
    Move the GitHub Actions jobs of this repository to my OpenRunner server.
    ```

3. Answer the questions. Each one names a recommended choice and what it means for your project.

In Claude Code, `/openrunner:openrunner` starts the skill too.

You can also only ask, and change nothing:

```text
Can the jobs of this repository run on OpenRunner? Show me the report and change nothing.
```

## What the Skill Does

1. **Reads your project.** It looks at every workflow, the scripts that they call, and the tests, and lists the programs that your jobs need.
2. **Finds your runner.** It asks GitHub which runners the repository has. When there is none, it shows you how the repository gets one.
3. **Measures the server, if you allow it.** Over SSH or on your own computer, it reads the version, the settings, and which of the needed programs are there. It works without this step too, and then marks what it did not measure.
4. **Shows a report.** You see which jobs can move, which cannot and why, and what would break in a container or directly on the machine.
5. **Asks for your choices.** You choose where the jobs run, how many run at the same time, and what happens to the jobs that cannot move.
6. **Changes the workflow files.** It replaces `runs-on`, fixes what the report named, checks the files, and makes a commit.
7. **Adds the repository to the server.** It lists each change on the server and waits for your approval. Without SSH, it gives you the commands to run.
8. **Proves it.** It pushes the commit, which starts a real run, watches each job to its end, and tells you the result with the address of the run.

## What It Does Not Do Without You

- It changes nothing on the server before you approve the list of changes.
- It restarts the server only when no job runs on it. Current versions need no restart for this work.
- It never asks for a token in the conversation and never shows one.
- It does not guess where your server is. You name it, or you leave it out.

## When Something Is Wrong

| What you see                             | What to do                                                                                                      |
|------------------------------------------|-----------------------------------------------------------------------------------------------------------------|
| The agent does not know OpenRunner       | Start the agent again, and name the skill: "Use the openrunner skill".                                          |
| The repository has no runner             | Choose it for the [GitHub App](github-app.md) of your server. The server adds it within 5 minutes.              |
| A job waits and does not start           | Its `runs-on` must match the labels of the runner. Ask the agent: "Why does this job wait?"                     |
| A job fails because a program is missing | Ask the agent to fix it. It adds an install step or proposes a [job image](job-images.md) that has the program. |
| You want to go back                      | The change is one commit. Ask the agent to revert it, and the jobs run on GitHub again.                         |
