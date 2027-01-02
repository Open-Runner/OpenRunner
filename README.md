<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/openrunner-logo-dark.svg">
    <img src="docs/assets/openrunner-logo-light.svg" alt="OpenRunner" height="56">
  </picture>
</h1>

[Türkçe](README.tr.md) | [Documentation](https://openrunner.keremgok.tr/) | [Releases](https://github.com/Open-Runner/OpenRunner/releases) | [Changelog](CHANGELOG.md)

OpenRunner is an open-source self-hosted runner for GitHub Actions, written in Rust. It also runs the jobs of Gitea and Forgejo. One process serves many repositories, organizations, and enterprises. With three registrations, it [used about 10 MB of memory](#comparison-with-the-official-runner) while it waited for jobs.

[![Film of OpenRunner: idle memory next to the official runner, repositories chosen on GitHub, several accounts and servers, running jobs, the first error of a failed job, the search, and an AI client over MCP](docs/assets/openrunner-demo.webp)](https://openrunner.keremgok.tr/assets/openrunner-demo.mp4)

Select the picture to watch the film in full quality and with sound.

## Features

- **One service for all registrations**: Add a repository, organization, or enterprise without another installation and without a restart.
- **Repositories chosen on GitHub**: [Connect the server](docs/github-app.md) with your account and your organizations. Each repository that you choose on GitHub then gets its registration by itself, without a token.
- **Several servers, one page**: [Manage your Linux, Windows, and macOS servers](docs/multiple-servers.md) from the web interface of one of them.
- **Gitea and Forgejo Actions**: [Serve the jobs of a Gitea or Forgejo server](docs/gitea.md) next to the ones of GitHub.
- **Host and container jobs**: Plain jobs run directly on the machine and need no Docker. Jobs with `container:`, `services:`, or Docker actions run in Docker. You can also [fix one mode](docs/execution-modes.md) for the server or for a registration, and use [ready job images](docs/job-images.md) with the common build tools.
- **Web interface and MCP server**: [Follow running jobs, see the first error of a failed one, and change settings](docs/web-interface.md) from a browser or an AI client. Both are off by default.
- **Sign-in with your organization's account**: [Set up SSO](docs/web-interface.md#signing-in-with-sso) for the web interface with an OpenID Connect provider, and choose who may sign in by e-mail address or domain. A sign-out at the provider [can end the session here too](docs/web-interface.md#signing-out-with-sso).
- **Protection from forks**: The jobs of pull requests from forks, and of all others that do not come from a branch of the repository itself, [are refused](docs/security-and-hooks.md#fork-pull-request-protection) until you allow them for a registration or for the server.
- **Caches and limits**: [Keep the dependency caches on the server](docs/configuration.md#keeping-the-dependency-caches-on-the-server), and [limit how many jobs run at the same time](docs/configuration.md#limiting-the-jobs-of-the-server).
- **Signed updates**: `openrunner update` checks the signature of each release, and running jobs end before the service restarts.

## Supported Platforms

| System  | Architecture          | Service         | Docker jobs |
|---------|-----------------------|-----------------|-------------|
| Linux   | `x64`, `arm64`        | `systemd`       | Yes         |
| macOS   | `arm64` Apple Silicon | `LaunchAgent`   | Yes         |
| Windows | `x64`, `arm64`        | Windows service | No          |

## Quick Start

### 1. Install

Download the files for your system from the [Releases](https://github.com/Open-Runner/OpenRunner/releases) page and [verify their signatures](docs/installation.md#verifying-downloads). Homebrew downloads the release itself. Each of these commands also starts the service.

**Debian and Ubuntu**

```sh
sudo apt install ./openrunner_<version>_amd64.deb
```

**RHEL, AlmaLinux, and Fedora**

```sh
sudo dnf install ./openrunner-<version>-1.x86_64.rpm
```

**macOS**

```sh
brew install --cask KilimcininKorOglu/tap/openrunner
```

**Windows**, in PowerShell as an administrator

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -Binary .\openrunner-windows-x64.exe -Version <version> -Apply
```

The [Installation](docs/installation.md) guide covers `arm64`, other Linux distributions, and the install scripts.

### 2. Register

Choose one of the two ways. On Linux, put `sudo -u openrunner` in front of each command. On Windows, open a new PowerShell window as an administrator first.

**One repository, with a token**

Copy a registration token from **Settings > Actions > Runners > New self-hosted runner** on GitHub. Then run:

```sh
openrunner configure --unattended --url https://github.com/<owner>/<repo> --token <token> --registration <name>
```

The running service takes the registration within a few seconds.

**Many repositories, chosen on GitHub**

```sh
openrunner app connect
```

Open the address that the command prints, confirm the GitHub App, and choose the repositories. The server adds a registration for each of them, and for each one that you choose later. For an organization, add `--organization <name>`. When the server has no browser, use the SSH tunnel that the command prints. [Registrations Through a GitHub App](docs/github-app.md) has the details.

### 3. Use It in a Workflow

```yaml
jobs:
  build:
    runs-on: [self-hosted, openrunner]
```

With servers of different systems, name the system too, for example `[self-hosted, Windows, X64]` or `[self-hosted, macOS, ARM64]`.

## Plugin for Coding Agents

The plugin adds a skill that moves the Actions jobs of a repository on GitHub, Gitea or Forgejo onto your OpenRunner server. Install it, open the repository in your agent, and ask the agent to move its jobs to OpenRunner. The [guide](docs/agent-skill.md) shows each step that the skill takes.

| Agent              | Install                                                                                                      | Updates                                                                                 |
|--------------------|--------------------------------------------------------------------------------------------------------------|-----------------------------------------------------------------------------------------|
| Claude Code        | `/plugin install openrunner --marketplace Open-Runner/OpenRunner`                                            | Automatic after you turn on auto-update once: `/plugin`, **Marketplaces**, `openrunner` |
| Codex              | `codex plugin marketplace add Open-Runner/OpenRunner`, then `codex plugin add openrunner@openrunner`         | Automatic                                                                               |
| OpenCode           | `opencode plugin add 'github:Open-Runner/OpenRunner#main::path:plugins/openrunner'`                          | Automatic                                                                               |
| GitHub Copilot CLI | `copilot plugin marketplace add Open-Runner/OpenRunner`, then `copilot plugin install openrunner@openrunner` | `copilot plugin update openrunner`                                                      |
| Devin CLI          | `devin plugins install 'Open-Runner/OpenRunner#plugins/openrunner'`                                          | `devin plugins update openrunner`                                                       |
| Antigravity        | `agy plugin install https://github.com/Open-Runner/OpenRunner/tree/main/plugins/openrunner`                  | Run the install command again                                                           |

## Comparison with the Official Runner

Idle memory with the same three repositories on AlmaLinux `arm64`. The table compares the lowest result of the official runner ([`actions/runner` at `2c08e0f`](https://github.com/actions/runner/commit/2c08e0f25a4a47d58d3b7a04f70bb13cd84861e6)) with the highest result of OpenRunner:

| Runner          | Services | Processes | Threads | Memory (`Pss`) |
|-----------------|----------|-----------|---------|----------------|
| Official runner | 3        | 6         | 65      | 272,278 kB     |
| OpenRunner      | 1        | 1         | 1       | 10,196 kB      |

The 13 workflows of the test repository gave the same conclusions, outputs, masked secrets, and annotations on both runners. The [Benchmarks](docs/benchmarks.md) page has the method and every result.

## Documentation

| Guide                                                                  | Topic                                                           |
|------------------------------------------------------------------------|-----------------------------------------------------------------|
| [Quick Start](docs/getting-started.md)                                 | From the download to the first job                              |
| [Skill for AI Coding Agents](docs/agent-skill.md)                      | Jobs moved to your server by your coding agent                  |
| [Installation](docs/installation.md)                                   | Packages, Homebrew, install scripts, and source builds          |
| [Configuration](docs/configuration.md)                                 | `config.toml`, environment variables, limits, and proxies       |
| [CLI Reference](docs/cli.md)                                           | All commands and options                                        |
| [Registrations Through a GitHub App](docs/github-app.md)               | Repositories chosen on GitHub, without a token on the server    |
| [Several Servers with One Center](docs/multiple-servers.md)            | All servers in one web interface, the same repositories for all |
| [Gitea and Forgejo Actions](docs/gitea.md)                             | Registrations on Gitea and Forgejo, labels, and certificates    |
| [Web Interface and MCP](docs/web-interface.md)                         | Management from a browser or an AI client, and SSO              |
| [Execution Modes](docs/execution-modes.md)                             | Where a job runs: on the machine or in Docker                   |
| [Job Images](docs/job-images.md)                                       | Ready images with build tools for container jobs                |
| [Security and Hooks](docs/security-and-hooks.md)                       | Fork pull requests, permissions, secret masking, and hooks      |
| [Observability and Maintenance](docs/observability-and-maintenance.md) | Prometheus metrics, caches, clean-up, and diagnostic logs       |
| [Updating and Troubleshooting](docs/updating-and-troubleshooting.md)   | Updates, restarts, and solutions to common problems             |
| [Benchmarks](docs/benchmarks.md)                                       | Memory and workflow results next to the official runner         |
| [Runner Protocol](docs/protocol.md)                                    | The protocol between GitHub and a runner                        |

## Development

`rust-toolchain.toml` pins the Rust version. [Building from Source](docs/installation.md#building-from-source) describes the checks and the release builds. The `Makefile` uses `cargo gc` by default; `CARGO=cargo` selects plain Cargo.

```sh
make build CARGO=cargo   # compile the workspace
make check CARGO=cargo   # run the lints and all tests
```

## License

OpenRunner is licensed under the [Apache License 2.0](LICENSE-APACHE) or the [MIT license](LICENSE-MIT), at your option. Each release has the license texts of its third-party code in `THIRD_PARTY_LICENSES.txt`.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.