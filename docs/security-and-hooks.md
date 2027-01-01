# Security and Hooks

OpenRunner enforces strict credential permissions, TLS verification, secret masking, fork pull request controls, and pre/post-job host hooks.

## Fork Pull Request Protection

Anyone can open a pull request from a fork, and its jobs run the code of that person. OpenRunner therefore refuses these jobs on every registration, without a setting.

Only a pull request from a branch of the repository itself runs, because its author can write to the repository. All others are refused in the same way:

- pull requests from a fork, or from the original repository into your fork
- pull requests whose source repository was deleted
- on Gitea and Forgejo, pull requests that were pushed to `refs/for/<branch>` without a fork. Read access to the repository is enough for such a push

On Gitea and Forgejo, a pull request whose branch was deleted looks the same as one without a fork. Jobs that start for it after the deletion are refused too. The jobs of a merge still run.

To run them on one registration, turn `fork_pull_requests` on there. In the web interface, open the registration on the **Registrations** page; its settings are there:

```toml
[registrations.repo-a]
fork_pull_requests = true
```

Above the sections of the registrations, or with `OPENRUNNER_FORK_PULL_REQUESTS=true`, it holds for all registrations. A registration with `fork_pull_requests = false` still refuses these jobs then.

The older list `fork_pull_requests_disabled = ["repo-a"]` keeps its meaning: a registration in it refuses the jobs unless it has a value of its own. You do not need the list any more.

A refused job fails in `Set up job` before any step runs:

```text
Fork pull request jobs are disabled for this registration.
```

With `keep_workspace = true`, host jobs leave their files to the next job. The jobs of pull requests from forks are not part of this: they start and end with an empty workspace. Keep `keep_workspace_fork_pull_requests` off for a public repository, because the code of a fork could otherwise leave files that a later job runs (see [Workspace of Host Jobs](execution-modes.md#workspace-of-host-jobs)).

## Credential Storage and File Permissions

- All registration state files (`.runner`, `.credentials`, `.credentials_rsaparams`, `.service`, session keys) and installer-created `config.toml` files are written atomically via temporary files with mode `0600`.
- RSA registration keys are stored only per registration under `<data_dir>/registrations/<name>` with mode `0600`.
- Directory creation uses mode `0750` under `deploy/install.sh` (`openrunner:openrunner`).
- On Windows, the files inherit the access list of their directory: the service account, `SYSTEM`, and the administrators. OpenRunner refuses a credential file that another account can read. The RSA key of a registration is also encrypted for the machine, so a copy of the file is of no use on another one.

## Secret Masking

OpenRunner automatically masks:

- Job secrets from the job message, including multiline secret values.
- OAuth tokens and GitHub token inputs.
- Proxy credentials when a proxy URL contains userinfo.
- Values added dynamically during step execution via `::add-mask::<secret>`.

Masked values are replaced with `***` before log blocks are uploaded or streamed to live logs. `ACTIONS_STEP_DEBUG` and `ACTIONS_RUNNER_DEBUG` values are intentionally excluded from masking when explicitly enabled for diagnostics.

## Transport Layer Security (TLS)

- Uses `rustls` with `aws-lc-rs` cryptography and the operating system certificate store (`rustls-platform-verifier`).
- TLS session resumption is disabled.
- `update_url` strictly requires `https://` and refuses query strings or fragments. Release asset download URLs are also checked to require `https://`.
- HTTP requests refuse redirects that downgrade HTTPS or exceed 5 redirects during self-update.

## Host and Service Hardening

### Linux (`systemd`)

The unit file `deploy/openrunner.service` runs under the unprivileged `openrunner` user with systemd sandboxing directives:

- `ProtectSystem=strict`
- `ProtectHome=true`
- `ReadWritePaths=/var/lib/openrunner -/etc/openrunner`
- `NoNewPrivileges=true`
- `PrivateTmp=true`
- `ProtectKernelTunables=true`
- `ProtectControlGroups=true`
- `LockPersonality=true`
- `RestrictRealtime=true`

Host jobs run as the same user inside the same sandbox. A job of a host-mode registration can therefore change `config.toml`, the registrations, and the installed binaries. Container jobs get the Docker socket, through which they can reach the same files. Register OpenRunner only for repositories whose workflows you trust.

`deploy/install.sh --host-sudo` turns off `NoNewPrivileges`, `ProtectSystem`, `ProtectHome`, `ProtectKernelTunables`, `LockPersonality`, and `RestrictRealtime` with a drop-in, and gives the `openrunner` user passwordless `sudo` for all commands. Every job of a host-mode registration can then run commands as `root`. Use it only for registrations that run trusted workflows. Membership in the `docker` group already gives the `openrunner` user access equal to `root`. See [Host Jobs with `sudo`](installation.md#host-jobs-with-sudo).

On SELinux-enforcing distributions, `deploy/install.sh` labels `<data_dir>/versions` as `bin_t` so `systemd` can execute the binary without relaxing SELinux policy.

### Windows

The service and the jobs run as `NT AUTHORITY\NetworkService`, an account with few rights, unless you choose [another account](installation.md#account-of-the-service). Windows has no sandbox like the one of `systemd`. A job can therefore change `config.toml`, the registrations, and the installed binaries, and a job with an administrator account can change the whole machine. Register OpenRunner only for repositories whose workflows you trust.

### Prometheus Endpoint Binding

Bind `metrics_listen` to a loopback address (`127.0.0.1:9090` or `[::1]:9090`) so `/metrics` is not exposed directly on external network interfaces.

### Web Interface and MCP Server

Both are off by default. While they are on, these rules hold:

- `web_listen` takes only a loopback address. A reverse proxy on the same machine provides HTTPS for access from outside.
- `config.toml` holds only a hash of the password (PBKDF2 with SHA-256 and a salt) and of the MCP token (SHA-256 of a random token), because a host job can read this file.
- The service refuses requests for a host name that it does not know, and requests that another website sends from your browser.
- The answer to a wrong password comes after one second. Nobody is locked out, so an attacker cannot lock you out either. When requests without a login fill every connection, a new one closes the oldest. Sessions, MCP clients and the servers of a center keep their connections.
- Sessions are only in memory. The session cookie is `HttpOnly`, `Secure`, and `SameSite=Strict`.
- An open session alone changes neither the password, the MCP token nor the [SSO settings](web-interface.md#signing-in-with-sso). Each of these changes needs the password again, or a new login at the provider. MCP and a center cannot change them at all.
- The SSO settings with the client secret are in `sso.json` in the data directory, with mode `0600`. No page, command or log shows the secret. A host job runs as the same user, so it can read this file.
- Job logs are shown as text. In summaries, only Markdown and harmless HTML tags such as headings, tables, lists, code, `details` and web links are used. Scripts, styles and the other attributes of the tags have no effect, and images are not loaded.

A server that manages others gives whoever signs in control of the jobs on all of them. See [Security](multiple-servers.md#security) of several servers.

See [Web Interface and MCP](web-interface.md), and read [Before You Give an AI Client Access](web-interface.md#before-you-give-an-ai-client-access) before you connect an AI client.

## Job Lifecycle Hooks

OpenRunner runs custom host scripts before and after every job when configured via environment variables in the runner environment of the service: with `Environment=` in a drop-in of the `systemd` unit, in `EnvironmentVariables` of the `LaunchAgent` plist, or in the value `Environment` of the service on Windows.

| Environment Variable                | Stage Name        | When It Runs                                    |
|-------------------------------------|-------------------|-------------------------------------------------|
| `ACTIONS_RUNNER_HOOK_JOB_STARTED`   | `Set up runner`   | Before job container startup and workflow steps |
| `ACTIONS_RUNNER_HOOK_JOB_COMPLETED` | `Complete runner` | After workflow steps and container teardown     |

These variables hold for the jobs of every registration. To give one registration a hook of its own, set the variable in its [`extra_env`](configuration.md#environment-variables-for-the-jobs-of-one-registration). Its jobs then run only that hook, and the general one does not run. An empty value turns the hook off for the registration.

The web interface and MCP can change `extra_env`. Everyone who can sign in or has the MCP token can therefore make the service run a script that is on the server.

### Supported Hook Script Extensions

Hook paths must point to an existing file with one of the supported extensions:

- `.sh`: Executed via `sh` / `bash` on the host.
- `.ps1`: Executed via PowerShell (`pwsh`) when available, otherwise via Windows PowerShell (`powershell`).
- `.js`: Executed via OpenRunner's Node.js 24 runtime (`<data_dir>/externals`). OpenRunner downloads the runtime when a hook needs it for the first time.

Hook scripts can write workflow commands (`GITHUB_ENV`, `GITHUB_PATH`, `::add-mask::`, `::warning::`, `::error::`) just like job steps. If a pre-job hook exits non-zero, the job fails and the usual steps are skipped. A step with a condition such as `if: always()` or `if: failure()` still runs, as with the official runner. A hook therefore cannot keep a job from running its own code: whoever writes the workflow can pass it.
