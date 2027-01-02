# Web Interface and MCP

The running service can serve a web interface and an MCP server. Both are off by default, and both do the same things:

- show the state of each registration
- show the running and the ended jobs, with the log of each step and the step summaries
- cancel a running job
- change the settings of `config.toml`
- add and remove registrations
- install a new version of OpenRunner
- restart the service
- show and manage [other OpenRunner servers](multiple-servers.md) from one page

The web interface is for a browser. The MCP server is for an AI client, for example Claude Code. They share one address and port, and each one has its own secret. You can use one without the other.

!!! warning "Whoever signs in controls the runner"
    Everyone who can sign in, and everyone with the MCP token, can change where jobs run and can register other repositories. Protect both like an administrator password of the server.

## Turning On the Web Interface

1. Make the hash of your password. The command asks for the password twice and prints one line. The password needs at least 15 characters.

    === "Linux (`systemd`)"

        ```sh
        sudo -u openrunner openrunner web-password
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        OPENRUNNER_CONFIG="$HOME/.config/openrunner/config.toml" "$HOME/.local/bin/openrunner" web-password
        ```

    === "Windows"

        ```powershell
        openrunner web-password
        ```

2. Add these lines to `config.toml`, with the line from step 1 as the last one. Put them above the first `[registrations.<name>]` section, because TOML counts every line below a section header as part of that section.

    ```toml
    web_listen = "127.0.0.1:8090"
    web_admin_user = "admin"
    web_admin_password_hash = "pbkdf2-sha256:600000:<salt>:<hash>"
    ```

3. Restart the service once when no job runs, because `web_listen` is read only at the start:

    === "Linux (`systemd`)"

        ```sh
        sudo systemctl restart openrunner
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        launchctl kickstart -k "gui/$(id -u)/com.openrunner.agent"
        ```

    === "Windows"

        ```powershell
        Restart-Service openrunner
        ```

The service log then shows the address of the web interface. When `web_listen` is set and there is neither a login nor an MCP token, the service does not start.

There is one user with a password. To change the username or the password later, open **Settings**, then **Sign-in**. The change holds at once and ends every session that was opened with the password. An edit of `config.toml` does the same.

## Signing In with SSO

People can sign in with the account of their organization. It works with each provider of OpenID Connect, for example Google Workspace, Microsoft Entra ID, Okta, Keycloak, Authentik, or GitLab. SAML is not supported.

You need the [public address with HTTPS](#through-a-reverse-proxy-with-https) in `web_url`, because the provider sends the browser back to it.

1. Open **Settings**, then **Sign-in**, and select **Set up SSO**. The window shows the redirect URI, for example `https://runner.example.com/sso/callback`, and the back-channel logout URL.
2. At your provider, register a web application with this redirect URI. When the provider has a field for a back-channel logout URL, [type the second address there](#signing-out-with-sso). The provider gives you a client ID and a client secret.
3. Type the address of the provider, the client ID, and the client secret into the window:

    | Provider           | Address of the provider                              |
    |--------------------|------------------------------------------------------|
    | Google Workspace   | `https://accounts.google.com`                        |
    | Microsoft Entra ID | `https://login.microsoftonline.com/<tenant ID>/v2.0` |
    | Okta               | `https://<your organization>.okta.com`               |
    | Keycloak           | `https://<server>/realms/<realm>`                    |
    | Authentik          | `https://<server>/application/o/<application>/`      |
    | GitLab             | `https://gitlab.com`, or the address of your server  |

4. Type who may sign in, one on each line: an e-mail address, or a domain for everyone in it. A domain does not include its subdomains.
5. Save with the password of the web interface. The service asks the provider at once and saves nothing when it does not answer.

The login page then shows **Sign in with SSO** above the password. You do not restart the service.

- **Rights**: Everyone who signs in can do all that the admin can do. The service log names each person who signs in.
- **Sessions**: A session ends 12 hours after the login. It ends at once when you take the person off the list or turn SSO off, and when the provider [tells of a sign-out](#signing-out-with-sso).
- **Password**: The password stays as the second way in, for the time when the provider does not work.
- **Groups**: The list has only addresses and domains. Groups of the provider are not read.
- **Verified addresses**: The provider must tell that it verified the address. Microsoft Entra ID does not tell it, so there only the address of one tenant is accepted, whose addresses your own admin sets. At Google, a private account with the address of your company is refused. Authentik calls every address not verified until you [change that](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/verify-email-address/).

### Signing Out with SSO

**In the web interface**: **Sign out** ends the session here and then opens the sign-out page of the provider. Without it, anybody at the same browser could sign in again without a password. The provider can ask for a confirmation, and can also sign the person out of other applications, and out of this one in another browser. It then sends the browser back to the redirect URI. Some providers have a separate list for this: type the same redirect URI there. In Keycloak it is **Valid post logout redirect URIs**, and an empty list needs no change. Without the address, the provider shows an error, and the person stays signed in there. Google has no such page, so there only the session here ends.

**At the provider**: When a person signs out at the provider, or an admin there ends the session or disables the account, the provider can tell the service at once. The session of the web interface ends then. Without this, it can stay open for up to 12 hours.

Type the back-channel logout URL, for example `https://runner.example.com/sso/backchannel-logout`, into the settings of the application at the provider. The provider must reach this address. You can add it to an application that is already registered, and you change nothing on the server.

- The provider must sign its message with `RS256`, which is the default of OpenID Connect. The service refuses a message without a right signature, and one without the time at which it ends (`exp`).
- Keycloak calls the field **Backchannel logout URL**.
- The documents of Google and Microsoft Entra ID name no back-channel logout. There, the session ends after 12 hours or when you take the person off the list.
- When you turn SSO off, also remove the address at the provider, because it can report each refused message as an error.
- With `log_level = "debug"`, the service log tells why a message was refused.

### Confirming a Change

A new password, a new MCP token, a change of the SSO settings, and the code for [another server](multiple-servers.md) need a confirmation. Who signed in with the password types it again. Who signed in with SSO signs in there again, and has 5 minutes for one change then.

At Microsoft Entra ID, first add the optional claim `auth_time` to the ID token of the app registration (**Token configuration**, **Add optional claim**). Without it, Entra ID does not tell when the person signed in, and the service refuses the confirmation. The login itself works without it.

!!! note "Google and GitLab"
    These two do not tell when the person typed the password last. When you are still signed in there, the confirmation can pass without a password.

## Opening the Web Interface

`web_listen` takes only a loopback address such as `127.0.0.1` or `[::1]`, so other machines cannot reach the port. There are two ways to open the page from another machine.

### Through an SSH Tunnel

```sh
ssh -L 8090:127.0.0.1:8090 <user>@<server>
```

Keep the tunnel open and go to `http://127.0.0.1:8090`. Use the same port number on both sides, because the service refuses requests for another port.

Safari does not keep the session at an address without HTTPS. Use Chrome or Firefox for the tunnel, or a reverse proxy with HTTPS.

### Through a Reverse Proxy with HTTPS

Put a reverse proxy on the same machine and set its address in `config.toml`:

```toml
web_url = "https://runner.example.com"
```

`web_url` is an `https://` address without a path. The service answers only requests whose `Host` header is the host of `web_url` or its own loopback address. Caddy sends the first one and nginx the second one by default, so neither needs a setting for it.

=== "Caddy"

    ```text
    runner.example.com {
        reverse_proxy 127.0.0.1:8090
    }
    ```

=== "nginx"

    ```nginx
    location / {
        proxy_pass http://127.0.0.1:8090;
    }
    ```

The proxy must send every visitor of port 80 to HTTPS. A page that is opened at `http://` takes no login.

## Using the Web Interface

The language follows your browser and the theme follows your system. Two buttons at the top of each page change them. The search field beside them finds registrations, repositories and settings; the key `/` leads to it.

| Page              | What you do there                                                                                                                                                                                                                                            |
|-------------------|--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| **Now**           | See each running job as a line of its steps, with the end of its log; see what went wrong with its first error, and the jobs that ended last                                                                                                                 |
| **Jobs**          | Filter the jobs by state, repository and registration; open a job to see its steps, logs and summaries, follow a running step live, or cancel the job                                                                                                        |
| **Registrations** | Search the registrations or show only the ones with a problem; open one to see its jobs, change its own settings or remove it; add a repository, an organization, or an enterprise on GitHub or on a [Gitea or Forgejo server](gitea.md) with `https`        |
| **Accounts**      | Connect the server with your [GitHub account](github-app.md) or an organization, choose its repositories, and remove an account                                                                                                                              |
| **Settings**      | Change the settings of `config.toml` that hold for the whole server, and the sign-in with its password, SSO and MCP token; the page names the settings that wait for a restart or for the next command, and locks the ones that an environment variable sets |
| **System**        | See the version and the machine, install a new version, or restart the service                                                                                                                                                                               |

- **Several servers**: When [other servers](multiple-servers.md) belong to this one, the pages show the jobs and registrations of all of them with the name of the server, and **Servers** takes the place of **System**.
- **Sessions**: A session with the password ends 7 days after its last use, and one with [SSO](#signing-in-with-sso) 12 hours after the login. A restart of the service also ends it. When a session ends while you work, the page keeps what you typed, and the sign-in with SSO opens in a new tab.
- **Starting**: After a start, a registration shows as starting while the service cleans up. It takes no job until then. See [Startup Crash Cleanup](observability-and-maintenance.md#startup-crash-cleanup).
- **Waiting**: While a [limit for new jobs](configuration.md#limiting-the-jobs-of-the-server) is reached, the **Now** page names the reason, and the **Registrations** page shows each idle registration as waiting. GitHub can show such a registration as offline.
- **Jobs**: The page shows the jobs that this service ran while the web interface or the MCP server was on. See [Job History](observability-and-maintenance.md#job-history).
- **Registrations**: You type a registration token, a removal token, or a personal access token (PAT) each time. The service uses it for that one step and does not save it. Removing a registration here also deletes its own values from `config.toml`. `openrunner remove` leaves them in the file.
- **Settings**: The search field also finds a setting by its name in `config.toml`, and the page shows that name when you point at a setting. A saved change keeps the comments of the file. If the service could not start with a change, it refuses the change and leaves the file as it is.
- **Restart and update**: The service takes no new job, waits for the running jobs, and then restarts. See [Updating from the Web Interface](updating-and-troubleshooting.md#updating-from-the-web-interface).

### The Settings Page Is Read-Only

The service needs write access to the directory of `config.toml`. On Linux, an installation from before the web interface does not give it. Run the new `deploy/install.sh` once, then restart the service with `sudo systemctl restart openrunner` when no job runs. `openrunner update` does not change the `systemd` unit.

## Turning On the MCP Server

When the web interface is on, open **Settings**, then **Sign-in**, and select **Make a new token**. The window shows the address and the token once. The token works at once.

Without the web interface, do this on the server:

1. Make a token. The command shows the token once and prints the line for `config.toml` with its hash:

    === "Linux (`systemd`)"

        ```sh
        sudo -u openrunner openrunner mcp-token
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        OPENRUNNER_CONFIG="$HOME/.config/openrunner/config.toml" "$HOME/.local/bin/openrunner" mcp-token
        ```

    === "Windows"

        ```powershell
        openrunner mcp-token
        ```

2. Add the line to `config.toml`, above the first `[registrations.<name>]` section:

    ```toml
    web_listen = "127.0.0.1:8090"
    mcp_token_hash = "sha256:<hash>"
    ```

3. If `web_listen` is new, restart the service once. A running service with `web_listen` takes the token without a restart.

The address is `<address of the web interface>/mcp`, for example `http://127.0.0.1:8090/mcp` or `https://runner.example.com/mcp`. The [SSH tunnel and the reverse proxy](#opening-the-web-interface) work for it in the same way.

To replace a lost token, make a new one in the same way. The old token then stops working. A change of the password, the token, or the SSO settings also ends an open address that connects a GitHub account and the code for another server.

### Connecting a Client

The server speaks Streamable HTTP with the protocol revision `2026-07-28`. A client that knows only older revisions gets an error that names this revision. The client sends the token in the `Authorization` header.

Claude Code:

```sh
claude mcp add --transport http openrunner http://127.0.0.1:8090/mcp --header "Authorization: Bearer <token>"
```

Clients with a JSON configuration often take this form:

```json
{
  "mcpServers": {
    "openrunner": {
      "type": "http",
      "url": "http://127.0.0.1:8090/mcp",
      "headers": { "Authorization": "Bearer <token>" }
    }
  }
}
```

### Tools

| Tool                    | Changes something | What it does                                                                                             |
|-------------------------|-------------------|----------------------------------------------------------------------------------------------------------|
| `get_status`            | No                | Shows the version, a newer version, each registration, and why no new job is taken                       |
| `list_servers`          | No                | Shows the [other servers](multiple-servers.md) that belong to this one                                   |
| `list_jobs`             | No                | Lists the jobs in the history, 25 on a page, all or by state, repository and registration                |
| `get_job`               | No                | Shows a job with its steps and errors                                                                    |
| `get_step_log`          | No                | Reads the log of a step in parts of at most 32 KiB                                                       |
| `get_step_summary`      | No                | Reads the summary of a step in parts of at most 32 KiB                                                   |
| `cancel_job`            | Yes               | Cancels a running job                                                                                    |
| `get_settings`          | No                | Shows the settings and when a change of each one is used                                                 |
| `change_settings`       | Yes               | Changes settings in `config.toml`                                                                        |
| `add_registration`      | Yes               | Adds a repository, an organization, or an enterprise                                                     |
| `connect_github_app`    | Yes               | Gives the address of a page that connects the service with a GitHub account and its [App](github-app.md) |
| `read_github_app`       | Yes               | Reads at once which repositories the owners chose on GitHub                                              |
| `remove_github_account` | Yes               | Ends the connection with a GitHub account and closes the registrations that the service added for it     |
| `remove_registration`   | Yes               | Removes a registration and its own values in `config.toml`                                               |
| `install_update`        | Yes               | Installs the newer version that `get_status` shows                                                       |
| `get_operation`         | No                | Shows the result of the last added or removed registration or installed version                          |
| `restart_service`       | Yes               | Restarts the service after its running jobs                                                              |

The tools take the name of another server in the argument `server`, except `list_servers` and the three tools of the GitHub accounts. Without it they work on this server.

### Before You Give an AI Client Access

- **GitHub tokens reach the AI provider.** To add or remove a registration, you give the GitHub token to the client. The token then goes to the provider of the AI model and stays in the conversation. Use the registration token or the removal token, because it is valid for only one hour. A PAT stays valid until it expires or you revoke it. To use a PAT, add the registration in the web interface instead.
- **Jobs write text that the AI reads.** Job names, logs, and summaries come from workflows. A pull request can put instructions for the AI into them. Let the client ask you before it uses a tool that changes something.