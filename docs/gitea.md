# Gitea and Forgejo Actions

OpenRunner also runs the jobs of Gitea and Forgejo servers. One service can serve registrations on GitHub and on one or more of these servers at the same time.

Gitea 1.27.0 or later and Forgejo 15 or later are supported, with Actions turned on.

## Adding a Registration

The address in `--url` tells whose jobs the registration takes:

| Jobs of          | Runner settings on the server                 | `--url`                              |
|------------------|-----------------------------------------------|--------------------------------------|
| One repository   | Repository **Settings > Actions > Runners**   | `https://git.example.com/OWNER/REPO` |
| An organization  | Organization **Settings > Actions > Runners** | `https://git.example.com/ORG`        |
| The whole server | **Site Administration > Actions > Runners**   | `https://git.example.com`            |

The running service takes a new registration within a few seconds. On macOS and Windows, start the commands below as [the CLI reference](cli.md#multi-registration-workflow) describes.

### On Gitea

1. Open the runner settings on the server and copy the registration token from **Create new Runner**.
2. Register on the machine that runs OpenRunner:

    ```sh
    sudo -u openrunner openrunner configure --unattended --server-type gitea \
      --url https://git.example.com/OWNER/REPO --token <token> --registration <name>
    ```

### On Forgejo

1. Open the runner settings on the server and create a runner with **Create new runner**. The page then shows its UUID and its token.
2. Register on the machine that runs OpenRunner:

    ```sh
    sudo -u openrunner openrunner configure --unattended --server-type forgejo \
      --url https://git.example.com/OWNER/REPO --uuid <uuid> --token <token>
    ```

The runner keeps the name that you gave it on Forgejo. OpenRunner saves this token, because the registration works with it. The registration tokens of Forgejo are not supported, because Forgejo has marked them as deprecated.

### With an Access Token

Instead of `--token` you can pass `--pat` with an access token of the server. OpenRunner then makes the runner itself, and `--name` sets its name. The access token needs the scope `write:repository` for a repository, `write:organization` for an organization, or `write:admin` for the whole server. OpenRunner does not save it.

On Forgejo, `--ephemeral` needs `--pat` or a runner that you created for one job.

### In the Web Interface

You can also add a registration on the **Registrations** page of the [web interface](web-interface.md) or with the MCP tool `add_registration`. Both reach only servers with `https` and a certificate that the system trusts.

## Labels

A label tells the server which jobs the registration takes, and it tells OpenRunner where these jobs run:

| Label                           | `runs-on` in the workflow | Where the job runs          |
|---------------------------------|---------------------------|-----------------------------|
| `linux:host` or `linux`         | `linux`                   | On the machine              |
| `ubuntu:docker://debian:stable` | `ubuntu`                  | In a container of the image |

Without `--labels`, a registration gets `ubuntu-latest`, `ubuntu-26.04`, `ubuntu-24.04`, and `ubuntu-22.04`. Their jobs run in a container of the [`default_image`](configuration.md#global-settings) that was set when you added the registration. All four use the same image, so the name does not choose the version of Ubuntu. To change the image later, register again with `--replace`. On macOS and Windows, pass labels such as `--labels macos:host`.

`--labels` replaces the default labels. The labels `self-hosted` and `openrunner` are not added by themselves.

The [`execution_mode`](execution-modes.md) of the registration is a limit for the labels:

- **`auto`**: The label decides.
- **`host`**: A job whose label names an image fails with an error.
- **`container`**: A job whose label names the host fails with an error, unless the job has a `container:` of its own.

## Servers with `http` or a Private Certificate Authority

OpenRunner reaches a Gitea or Forgejo server only over `https` with a certificate that the system trusts. Two options of `configure` change this for one registration:

- **`--ca-file <path>`** takes a PEM file with the certificates of your certificate authority. OpenRunner saves the content, so you can delete the file. Actions in JavaScript and the `git` that downloads actions trust this authority too. A program that a `run:` step starts, such as `curl`, does not.
- **`--allow-http`** permits an address with `http`. The tokens, the secrets of the jobs, and the logs are then not encrypted on the way. Use it only in a network that you trust.

To change one of them later, register again with `--replace`.

When the server redirects a request to another address, OpenRunner does not follow it and shows the new address. Register with that address.

## Actions

`uses: owner/repo@ref` downloads the action from the address that the server names. Unless the administrator changed it, this is `github.com` for Gitea and `data.forgejo.org` for Forgejo. A full address such as `uses: https://git.example.com/owner/repo@v1` works too. OpenRunner sends the token of the job only to the server of the job, so actions on another server must be public.

OpenRunner needs no `git` for this. It uses the `git` of the machine only when the server offers no archive or when the address begins with `ssh://`. Actions that are written in Go need Go on the machine or in the image.

`actions/checkout` works without a change in the workflow. The actions for artifacts depend on the server:

| Server  | Artifact actions that work                                                                                              |
|---------|-------------------------------------------------------------------------------------------------------------------------|
| Gitea   | `actions/upload-artifact` and `actions/download-artifact`                                                               |
| Forgejo | `forgejo/upload-artifact@v4` and `forgejo/download-artifact@v4`; `actions/upload-artifact` in the versions 4 and 5 only |

## Caches

Gitea and Forgejo have no storage for the caches of `actions/cache` and similar actions. Their registrations therefore use the [local cache server](configuration.md#keeping-the-dependency-caches-on-the-server) unless you set `cache_server = false`. With `false`, these actions only write a warning.

## Workflows on Forgejo

- **Contexts**: The `github` context is also available as `forgejo` and `forge`.
- **Token**: Every `run:` step finds the token of the job in `FORGEJO_TOKEN` and `GITHUB_TOKEN`, unless the workflow gives these variables another value. On GitHub and Gitea, a step gets the token only when the workflow asks for it.
- **Summaries**: Forgejo 15 does not keep the text that a step writes to `GITHUB_STEP_SUMMARY`.

## Removing and Replacing a Registration

```sh
sudo -u openrunner openrunner remove --pat <access token> --registration <name>
```

Gitea and Forgejo delete a runner only with an access token, so `--token` does not work here. The access token needs the same scope as above. With `--local`, OpenRunner deletes only its own files. Then delete the runner in the settings of the server.

Neither server replaces a runner. `configure --replace` adds a new one, and with `--pat` it then deletes the old one. Without `--pat`, the old runner stays on the server, and the command names it.

## What Is Different from GitHub

- **Parallel jobs**: A registration runs one job at a time, as on GitHub. For more parallel jobs, add more registrations. [`max_concurrent_jobs`](configuration.md#limiting-the-jobs-of-the-server) counts the jobs of all servers together.
- **Not available**: `--jitconfig` and the [GitHub App](github-app.md) work only with GitHub. `--runnergroup`, `--work`, and `--disableupdate` have no effect.
- **Kubernetes**: Labels with `kubernetes://` are refused.
- **Pull requests from forks**: Their jobs, and those of pull requests pushed to `refs/for/<branch>`, are refused on Gitea and Forgejo too, unless [`fork_pull_requests`](security-and-hooks.md#fork-pull-request-protection) is on.
