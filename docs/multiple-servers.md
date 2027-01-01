# Several Servers with One Center

You can manage several OpenRunner servers from one web interface. One of your servers becomes the center. The others, for example a second Linux server, a Windows computer and a Mac, belong to it. The center runs jobs like before.

- You see the running and the ended jobs, the registrations and the settings of all servers in one place.
- You connect your [GitHub accounts](github-app.md) with one server and choose the repositories once. Every server gets a registration for them.
- Each server talks to GitHub itself. While the center is off, the jobs and the registrations of the other servers go on. Only the common page and changes in the choice of repositories wait.

## What You Need

- The center has the [web interface](web-interface.md) with a login and an `https` address in `web_url`.
- Each other server has OpenRunner [installed](installation.md) and can reach that address. It opens the connection itself, so it needs no open port, no web interface and no login of its own.
- A server belongs to one center, and a center cannot belong to another one.

Caddy passes the connection on without a setting. nginx needs a location for it:

```nginx
location = /api/member/link {
    proxy_pass http://127.0.0.1:8090;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
}
```

## Adding a Server

1. Open the web interface of the center. Select **Add a server** on the **System** page, or on the **Servers** page when there are other servers already.
2. Type the password of the web interface, or [sign in with SSO again](web-interface.md#confirming-a-change). The page then shows a command and a code. The code is good for one server and 10 minutes.
3. Run the command on the other server and type the code when it asks:

    === "Linux (`systemd`)"

        ```sh
        sudo -u openrunner openrunner join https://runner.example.com
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        OPENRUNNER_CONFIG="$HOME/.config/openrunner/config.toml" "$HOME/.local/bin/openrunner" join https://runner.example.com
        ```

    === "Windows"

        ```powershell
        openrunner join https://runner.example.com
        ```

The running service connects within 5 seconds, without a restart. The server has the name of its computer. When the center has a server with that name, add `--name <name>` to the command.

An AI client on the [MCP server](web-interface.md#turning-on-the-mcp-server) cannot get a code.

## Which Repositories a Server Takes

A new server takes every repository that you chose on GitHub. Its page under **Servers** has a list to change that:

| Choice                              | What the server gets                                          |
|-------------------------------------|---------------------------------------------------------------|
| **All repositories**                | Every repository of the App                                   |
| **Only private repositories**       | A repository that becomes public later loses its registration |
| **Only repositories of** an account | The repositories of one account or organization               |

The registrations have the name `<server>-<repository>`. Registrations that you added yourself on a server stay as they are, and their repositories get no second one there.

The GitHub accounts of the other server itself are not read while the server belongs to a center. They stay connected, and their registrations keep running.

When the center cannot read one of its accounts, no server gets a new list, and nothing changes on the servers until the account can be read again or you remove it. A server can keep 10,000 registrations for its center. An older version can keep 1,000: with more, give it a rule or update it.

## Labels: Which Server Runs a Job

GitHub gives a job to any free runner that has all labels of `runs-on`. A job that names no operating system could then start on the wrong one. So only the servers with the operating system and the processor of the center get the label `openrunner` (or the one of the setting `label` of the center). The others have the labels of their system:

| Server                      | `runs-on`                                                      |
|-----------------------------|----------------------------------------------------------------|
| The same kind as the center | `[self-hosted, openrunner]`                                    |
| Linux on x64 or ARM         | `[self-hosted, Linux, X64]`, `[self-hosted, Linux, ARM64]`     |
| Windows on x64 or ARM       | `[self-hosted, Windows, X64]`, `[self-hosted, Windows, ARM64]` |
| A Mac with Apple Silicon    | `[self-hosted, macOS, ARM64]`                                  |

Workflows with `[self-hosted, openrunner]` need no change when you add a server.

This holds for the registrations that a server opens for the center. A registration that you add on a server with a token gets the label of the setting `label` of that server.

## What the Center Can Do on a Server

The center can do what the web interface of that server can do: read jobs and logs, cancel jobs, change settings, add and remove registrations, install an update and restart the service. Two things can be changed only on the server itself:

- its login, its SSO settings and its MCP token
- the environment variables of a registration (`extra_env`), because they can start any program, for example a [hook](security-and-hooks.md#job-lifecycle-hooks)

**Update all** on the **Servers** page updates every server that can install a newer version. Each server downloads the version itself and checks its signature. A failure on one server does not stop the others.

The MCP tools take the name of a server in the argument `server`. The tool `list_servers` shows the names. Without the argument a tool works on the center.

!!! warning "Whoever controls the center controls the jobs of every server"
    Everyone who can sign in to the center, and everyone with its MCP token, can add a repository of their own on every server and run its jobs there. Protect both like an administrator password of all servers.

## Security

- **Keys**: The private keys of the GitHub Apps stay at the center. A server asks the center for a registration token for each new registration, and the center gives one only for a repository that the rule of that server allows. The key of each registration stays on its own server.
- **The identity of a server**: `<data_dir>/center.json` lets the server connect to the center. The center keeps only a hash of it in `<data_dir>/servers.json`. In `host` mode a job can read the files of the service. With this file it could add a runner of its own to the repositories that the server may have. Remove a server whose jobs you do not trust any more; its identity ends at once.
- **Answers of a server**: The center treats them as text of a stranger. A server cannot start anything at the center.

## Removing a Server

- **At the center**: Open the server under **Servers** and select **Remove the server**. A server that is off learns it when it connects the next time.
- **On the server**: Run `openrunner leave`. When the center cannot be reached, remove the server there too.

The server then ends its running jobs and closes the registrations that it opened for the center. The registrations that you added yourself stay. GitHub can show the closed ones as offline until you delete them there. When the server gets such a repository again, from its own GitHub App or from a center, it takes the same row over.

Only this closes registrations. A center that is off, a broken connection or an error of a proxy closes none.

To move a server to another center, run `openrunner leave` and then `openrunner join` with the new address. Do the same when a center is lost for good.

## When Something Goes Wrong

- **The code is refused**: It was used, is older than 10 minutes, or a newer one was made. Make a new code.
- **What answered is not an OpenRunner that takes servers**: The address leads to another program, to an OpenRunner without this function, or to one without a login for the web interface.
- **The server is not connected**: [`openrunner status`](cli.md#openrunner-status) on the server shows the center and whether the connection is open. The service log has the reason in a line with `No connection to the center`. The service tries again by itself, at the latest after one minute.
- **A repository gets no registration**: See [When Something Goes Wrong](github-app.md#when-something-goes-wrong) for the App. The log lines of a server name the center instead of the GitHub App.
- **The page says that the server has an older version**: Update that server.