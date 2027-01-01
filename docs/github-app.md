# Registrations Through a GitHub App

A server can add its registrations itself. You connect the server with your GitHub account once. After that you choose the repositories on GitHub, and the server adds a registration for each one. You type no token on the server.

Registrations that you add with a token work as before, next to the ones of the App.

One server can be connected with [several accounts](#several-accounts), for example your own account and two organizations.

With [several servers](multiple-servers.md), you connect the accounts with the center. The other servers get the repositories too.

## How It Works

1. **Connect**: The server asks GitHub to create a private GitHub App in the account. You confirm it in the browser. The App belongs to this one server and this one account.
2. **Choose the repositories**: On GitHub, you install the App on the account and choose all repositories or some of them.
3. **The server adds the registrations**: The service reads every 5 minutes which repositories the App may see. It adds a registration for each repository that has none on this server.
4. **Use it**: A job with `runs-on: [self-hosted, openrunner]` in such a repository runs on this server.

The first read comes 20 seconds after the start of the service. While you connect the App, the service reads every 5 seconds, so the registrations are there soon after you choose the repositories. It does so for 10 minutes at most. After that, a new repository gets its registration 5 minutes after you choose it, at the latest.

## Connecting the Server

Use one of these three ways.

- **Web interface**: Open the **Accounts** page, select **Add an account**, and choose your own account or an organization.
- **Command line**: Run [`openrunner app connect`](cli.md#openrunner-app-connect) on the server and open the address that it prints. For an organization, add `--organization <name>`.
- **MCP**: The tool `connect_github_app` gives an address, for an organization with its name in `organization`. Open it in a browser. The address starts with `web_url` when you set one. Without it, the browser must reach the service under the same address as the AI client.

The address of the command and of the tool is good for one hour and for one use. To connect an organization, you must be its owner.

GitHub asks you two things, one after the other: to create the App, and to choose its repositories. The server takes the browser from the first page to the second one. Select the repositories there and select **Install**. Until you do, the **Accounts** page and [`openrunner status`](cli.md#openrunner-status) tell that one step is left and show the address of that page.

You can change the choice later: select **Choose repositories** beside the account on the **Accounts** page. On GitHub, the same page is under **Settings**, **Applications**, **Installed GitHub Apps**, **Configure**. An organization has it in its own settings under **Third-party Access**, **GitHub Apps**.

When you connect the App in the web interface under an address with `https`, GitHub brings you back to the **Accounts** page after each choice, and the server reads the repositories at once. In the other cases you stay on GitHub, and the server finds the change by itself. The MCP tool `read_github_app` asks for a read at once too.

## Several Accounts

Each account gets a private App of its own, so nobody else can install it. A server can be connected with 50 accounts, and each one can give it 1,000 repositories.

- **Each account on its own**: The server reads each account separately. When it cannot read one of them, the registrations of that account stay as they are, and the other accounts go on. The **Accounts** page shows the reason beside the account.
- **Names**: Two accounts can have a repository with the same name. The second registration then gets the name `<server>-<account>-<repository>`. Registrations that are there keep their names.
- **An account twice**: The server refuses an account that is connected already. GitHub has registered the new App by then, so delete that App there.

### Removing an Account

Select **Remove** beside the account on the **Accounts** page, or use the MCP tool `remove_github_account`. The server deletes the key of the App. It closes the registrations that it added for the account after their running jobs, also while `github_app_sync` is off. Registrations that you added with a token stay.

The App itself stays on GitHub. Delete it there under **Settings**, **Developer settings**, **GitHub Apps**. When you connect the account again, the registrations come back under their old names.

## What the Server Does with Your Choice

| You do this on GitHub                 | The server does this                                                                |
|---------------------------------------|-------------------------------------------------------------------------------------|
| Choose a repository                   | Adds a registration with the name `<server>-<repository>`                           |
| Choose a repository that has one here | Nothing; the registration that you added stays the only one                         |
| Take a repository out of the choice   | Removes the registration that it added for it; a job that runs there ends normally  |
| Uninstall the App from the account    | Removes every registration that it added                                            |
| Rename a repository                   | Keeps its registration, with the old name and its own settings                      |
| Rename the account                    | Keeps the registrations and adds no new one; the **Accounts** page shows the reason |

- **Your own registrations**: The server never removes or changes a registration that you added with a token.
- **Settings of a registration**: A registration of the App takes the settings of `config.toml` like every other one. You can give it values of its own in a `[registrations.<name>]` section. These values stay when the server removes the registration, so the registration has them again when you choose the repository again.
- **The row on GitHub**: After you take a repository out of the choice, the App can no longer reach it. The runner list of that repository keeps the row of the server as offline. Delete the row there, or leave it: when you choose the repository again, here or at a [center](multiple-servers.md), the server takes the same row over.
- **A registration that you remove yourself**: While its repository is still chosen, the server adds it again at the next read. Take the repository out of the choice on GitHub first.
- **One connection per repository**: Each registration holds one open connection to GitHub and runs one job at a time. With "All repositories", the server adds a registration for every repository of the account.

## Turning the Automatic Registrations Off

The setting `github_app_sync` is on by default. With `github_app_sync = false` the server adds and removes no registration by itself. The accounts stay connected, and the registrations that are there keep running.

```sh
sudo -u openrunner openrunner set github_app_sync false
```

The change needs no restart. See [Configuration](configuration.md#global-settings).

## What the Server Keeps

| File                                       | Content                                                      |
|--------------------------------------------|--------------------------------------------------------------|
| `<data_dir>/github-app.json`               | The ID of the first App and its private key (mode `0600`)    |
| `<data_dir>/github-app-registrations.json` | The registrations that the server added for it (mode `0600`) |
| `<data_dir>/github-apps/`                  | The same two files for each further account                  |

The private keys stay on the server. With them, the server can add and remove self-hosted runners in the repositories that you chose, and it can do nothing in a repository that you did not choose. The App has the permission "Administration: read and write" for these repositories, because GitHub asks for it to register a runner. Keep `<data_dir>` readable only by the service account.

To take the access away, remove the account on the server and delete its App on GitHub.

## When Something Goes Wrong

- **The repositories were not read**: The service log has the line `The repositories of the GitHub App were not read` with the reason, once for each reason. With several accounts the line names the account. The **Accounts** page and [`openrunner status`](cli.md#openrunner-status) show the last read. A read that fails changes no registration.
- **No registration is added**: The service adds no registration for the App while it cannot read one of the registrations on the server, or while a directory of a removed registration still holds other files. The service log names that registration. Repair or delete it, and the next read goes on.
- **The name is taken on GitHub**: When another runner of the repository already has the name `<server>-<repository>`, the server adds no registration and writes the reason to the service log once. Remove that runner on GitHub, or add the registration yourself under another name.
- **An operation is running**: The web interface and MCP start no other operation while the service adds or removes a registration for the App. Try again a few seconds later.