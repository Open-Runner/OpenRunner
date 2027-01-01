# GitHub Actions on your own machine

OpenRunner runs the jobs of your workflows on your own server or Mac. One service is enough for all your repositories.

## Install

=== "macOS"

    ```sh
    brew install --cask KilimcininKorOglu/tap/openrunner
    ```

=== "Linux"

    Download the package from the [latest release](https://github.com/Open-Runner/OpenRunner/releases/latest), then install it with the command of your distribution.

    ```sh
    sudo apt install ./openrunner_<version>_amd64.deb
    sudo dnf install ./openrunner-<version>-1.x86_64.rpm
    ```

=== "Windows"

    Download the program and `install.ps1` from the [latest release](https://github.com/Open-Runner/OpenRunner/releases/latest). Run this in PowerShell as an administrator.

    ```powershell
    powershell -ExecutionPolicy Bypass -File .\install.ps1 -Binary .\openrunner-windows-x64.exe -Version <version> -Apply
    ```

## Connect GitHub

Open the address that the command prints and choose your repositories.

=== "macOS"

    ```sh
    openrunner app connect
    ```

=== "Linux"

    ```sh
    sudo -u openrunner openrunner app connect
    ```

=== "Windows"

    ```powershell
    openrunner app connect
    ```

## Change your workflow

The next run of the workflow starts on your machine.

```yaml
runs-on: [self-hosted, openrunner]
```

Your AI coding agent can do this step for you: install the [skill](agent-skill.md) and ask it to move your jobs.

## Go on

- [Web Interface and MCP](web-interface.md): follow the jobs in the browser
- [Configuration](configuration.md): change limits, caches, and the proxy
- [Quick Start](getting-started.md): verify the download and register with a token
- [Gitea and Forgejo](gitea.md): run the jobs of these servers too
