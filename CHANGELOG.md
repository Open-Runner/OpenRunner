# Changelog

## [2.1.3] - 2027-01-02

### Changed
- The libraries that read the settings and the answers of GitHub (serde) are at 1.0.230, because their author withdrew 1.0.229.

### Fixed
- The data of a database in `services:` no longer stays on the disk after the job. The volumes without a name that Docker makes for a container now go together with the container. Volumes with a name stay. To remove the ones that earlier versions left, run `docker volume prune` once.

## [2.1.2] - 2027-01-02

### Changed
- The web interface loads faster on a slow connection: its files are sent in gzip, which makes the scripts and styles about a third of their size.
- A field that is empty or wrong tells so below itself, in the language and the look of the page. The browser opened a window of its own before, in its own language.
- The link from a registration to its repository opens a new tab. Unsaved settings of the registration stay in the page.
- With several servers, the first page tells of a new version once for all of them. Each server had a message of its own before.

### Fixed
- In the list of registrations, a repository on several servers tells its state in words. Only the color of a dot told before that one of them had a problem.
- Badges and colored text in logs can be read in both themes, such as black on green or white on red.
- The menu at the bottom of a narrow phone shows all its entries. The last one was cut off before.
- The Accounts page no longer scrolls sideways on a narrow phone.
- The switches, the chosen entry of a menu and the line of the steps can be seen in the high contrast mode of Windows.
- With a keyboard on a narrow screen, the chosen row is no longer hidden behind the menu.
- Links in messages are underlined, so they do not differ only by their color.

## [2.1.1] - 2027-01-02

### Added
- A sign-out at the SSO provider ends the session of the web interface at once, also when an admin there ends the session or disables the account. It could stay open for up to 12 hours before. To use it, type the new back-channel logout URL from **Settings**, **Sign-in**, into the application at your provider.

### Changed
- **Sign out** in the web interface also signs a person who came with SSO out of the provider. Before, anybody at the same browser could sign in again without a password. When your provider has a separate list of addresses for the sign-out, add the redirect URI to it.

### Fixed
- A sign-in with SSO is refused when the provider says that it names itself in its answer (`iss`, RFC 9207) and the answer has no name. The code of the sign-in is not used then.

## [2.1.0] - 2027-01-02

### Fixed
- The protection from fork pull requests also refuses pull requests that were pushed to Gitea or Forgejo without a fork (`refs/for/<branch>`), those from the original repository into your fork, and those whose source repository was deleted. In a repository that is a fork itself, pull requests from its own branches now run.
- Every job gets its own copy of the actions it uses. A job that changed a file of an action changed it for all later jobs before.
- The copies of the actions in the work folders are removed when a job ends. They stayed for good before, so `cache_max_size` did not free their space.
- A server that is connected to a center and does not read its answers can no longer fill the memory of the center.
- A registration that the service adds for a GitHub App or a center while it stops or restarts is still closed when its repository is not chosen any more.
- On Linux, a host job that runs out of memory no longer stops the service and the jobs of all other registrations. An installed service gets this with the new unit file: install the new package or run `deploy/install.sh` again, then run `systemctl restart openrunner` while no job runs.
- The token of a Forgejo job is no longer sent to `data.forgejo.org`, or to another server that the administrator chose for the actions. Only the server of the job gets it.
- `fromJSON` refuses a text that is nested deeper than 64 levels, as the official runner does. Such a text, for example in an issue comment, could end the service and all its jobs before.
- `fromJSON` of an object with many keys, and a step that writes many outputs, no longer stop the service and all its jobs for seconds to minutes.
- A Gitea or Forgejo job that the server ended for its time stops here too. It could run on before, because the refused log kept OpenRunner from hearing the end.
- A new password, a new MCP token and a change of the SSO settings also end the address that connects a GitHub account and the code for another server. Somebody with the old token could still use them before.
- On Windows, a `run` step with an absolute `working-directory`, such as `${{ runner.temp }}` or `D:\build`, starts there. It could not start before.
- On macOS, an upgrade with Homebrew or `install-macos.sh` keeps the environment variables that you added to the `LaunchAgent`, such as the job hooks. They were lost before, and the next login started the service without them.
- Requests with a very long address can no longer hold up the service and its jobs. They needed no sign-in.
- On Linux, a job that runs on the host can no longer use the next package upgrade or run of `install.sh` to become root. The installer now works in the directories of the service as the user `openrunner`.
- A composite action can use a local action outside the workspace, such as `./../../_actions/current/setup`, and a local action that an earlier step changed is read anew.
- A center can no longer change the environment variables of the jobs of its servers by sending the change as a list.
- Behind a proxy that sends its own `Host` header, as nginx does by default, the login page offers **Sign in with SSO**, and the MCP tool `connect_github_app` gives an address under `web_url`.
- After a GitHub account or an organization was renamed, its registrations stay. The server closed all of them before.
- `hashFiles` no longer holds up the other jobs, the web interface and the connections to GitHub while it reads files. It ends after 120 seconds, and a named pipe in the workspace fails the step and no longer stops the service.
- A server that changes from its own GitHub App to a center, or back, adds its registrations for the same repositories again. It took its own rows on GitHub for those of another server before.
- A repository that was renamed on GitHub keeps its registration with its own settings, such as `execution_mode` and `fork_pull_requests`. It got a new registration without them before. On a server of a center, this needs the new version on both.
- Slow requests and many wrong passwords from people without a login can no longer keep you out of the web interface, MCP and the center.
- A job in an image without `find`, such as `amazonlinux:2023`, no longer fails at its end after all its steps passed.
- On a Mac, the registry password of a job (`container.credentials`) no longer stays in the keychain. It replaced your own login for that registry, and later jobs could pull with it.
- A process with `--jitconfig` no longer deletes the log files of jobs that another process runs beside it. Those jobs failed.
- `openrunner run` ends at once while another process serves the same data directory. It removed the containers and workspaces of the running jobs before.
- On Windows, another account on the machine can no longer keep the service from starting.
- On Windows, the `openrunner` command is now a copy in `C:\Program Files\OpenRunner` and no longer a link to a program that jobs can change. An existing installation gets it when you run the new `install.ps1` once.
- An update checks that the signed files are of the version that the release names. An old signed version could be published as a new one before.
- A full tool cache now loses the tools that no job used for the longest time. It lost the ones that were installed first, also when every job used them.
- A power loss right after the download of an action no longer leaves a broken action in the cache.
- A process with `--jitconfig` no longer removes tools from the cache while jobs of another process use them.
- The command `openrunner app connect` keeps the new GitHub App also when the browser closes its page too early.
- A connection that breaks while GitHub names the download addresses of the actions no longer fails the job at once. The runner asks again.
- After a crash, the start ends the programs that the jobs on the host left running, before it empties their workspaces.
- A full disk no longer blocks the name of a registration that could not be written.
- The settings page saves again after you changed the password or the MCP token on it. Before, it told that the config file was changed in between.
- The web interface shows the error of a failed action until you act again or leave the page. Before, it went away after some seconds.
- A page that is opened at an address that the server does not accept, such as `http://` in front of a reverse proxy, now names the right address. Before, it sent you to the log of the service.
- The log no longer tells that a registration was not added when only the note about it could not be written.
- An update that GitHub refuses for its rate limit no longer shows the version as unusable. The page tells you to try again later.
- The error of a failed action download no longer puts the query of the address into the job log. For a private action it held a token that opens the archive for some minutes.
- `openrunner set` refuses a setting that an environment variable of the running service sets, and `openrunner settings` shows the value that the service uses. Before, `set` saved the value to the file and the service ignored it.
- A second loss of the connection to GitHub shows as reconnecting in the status and the metrics. Before, the registration stayed connected there.
- A registration that cannot open its session after a wait for a place shows as reconnecting, no longer as waiting.
- The metric `openrunner_lock_renew_errors_total` also counts the failed first renewals of a job lock, after which a job is lost.
- The metric `openrunner_jobs_total` has the new result `skipped`. Before, a Gitea or Forgejo job whose `if` was false counted as canceled.
- The log line of a job that lost its lock has the level `error`.
- The log of a center names the server whose connection ended, and the cause.
- `fromJSON` refuses a number or a word with more characters after it, such as `1.2.3` or `truely`, and reads a number with a zero before it as the official runner does.
- A change that an SSO login confirms needs the time of that login when the provider can tell it. At Microsoft Entra ID, add the optional claim `auth_time` to the ID token, or the service refuses the confirmation. Without this check, the new login could be skipped.
- A login with SSO after the end of a session opens a new tab, so the page keeps what you typed.
- An action whose `image` holds letters outside ASCII no longer ends the runner.
- The image of a Docker action is pulled up to three times, and the image of a downloaded action is built up to three times, as with the official runner.
- A step fails when its `GITHUB_PATH` file cannot be read. Before, the directories were lost without a word.
- The post step of a step whose name begins with `Pre ` keeps the whole name.
- A Gitea or Forgejo job gets an action of another server from the shared cache only when that server gives it to everybody. Before, a job could read a private action whose commit it knew.
- The label of the containers of a registration is longer, so two registrations of a server with thousands of them cannot remove the containers of each other.
- An action can be as large as `cache_max_size`, and at least 512 MiB. Before, 512 MiB was the limit for every action, and the error did not name the setting.
- macOS gives the service up to 90 seconds to end its jobs at a stop (macOS 27 limits it to 60). Before, the system killed it after 5 seconds. Run the install script or the Homebrew upgrade once to get the new setting.
- The macOS install script writes a path with `&`, `<` or a quote correctly with every version of bash.
- Git follows no redirect while it has the token of a Gitea or Forgejo job, so the token goes to no other server.
- JavaScript actions run in an Alpine job container also when `DOCKER_HOST` leads to the engine.
- A step of a composite action can have one expression for its whole `env` or `with`.
- The expression beside a `${{ insert }}` key is evaluated in an action and in a Gitea or Forgejo workflow.
- A server of a center keeps the history of its jobs from its start, also while the center is off.
- With `metrics_listen` set, a `--jitconfig` process starts beside the service. It opens no metrics port any more.
- `openrunner update`, `join`, `leave` and `app connect` stop at a wrong option or a missing value before they change anything. Before, `openrunner update --check true` installed the new version.
- A server that leaves its center and joins another one at once ends its connection to the old one.
- A center asks a server again what it is when the first answer is missing. Before, such a server got no repositories for as long as its connection lasted.
- A center keeps its servers connected while it cannot write their last state, for example on a full disk, and tells it in the log.
- With `keep_workspace`, the workspaces of a removed registration go at the next start of the service. Before, they stayed on the disk for good.
- Each failure of the web interface is one line of the service log, with at most 1,000 characters.
- With `github_app_sync = false`, a look that is closing registrations stops at once. Before, it closed all of them.
- The sync of a GitHub App no longer closes a registration that the admin put in the place of its own a moment before.
- The `cpus` and `memory` of a registration hold for the containers of Docker actions too.
- A job with `credentials` for its image pulls it from the Docker engine of the current Docker context. On a Mac with Colima or Docker Desktop, such a job failed when nothing was at `/var/run/docker.sock`.
- The service takes changed settings and registrations also while a script asks for `openrunner status` every few seconds.
- When the service and `openrunner set` change `config.toml` at the same time, no change is lost. One that comes too late is refused with a message.
- A stop that comes while the service is about to restart itself ends it. Before, the stop was lost and the new process went on.
- On Windows, `install.ps1 -Account` gives the files of the old service account to the new one. Before, the old account stayed their owner and could take them back. If you changed the account with an earlier version, run the script once with another account and then with yours.
- In the job images `python` and `dotnet`, a job finds the programs that it installs with `pipx`, `uv tool` and `dotnet tool`.

## [2.0.0] - 2027-01-01

### Added
- People can sign in to the web interface with the account of their organization (SSO through OpenID Connect, for example Google Workspace, Microsoft Entra ID, Okta or Keycloak). You set it up under **Settings**, **Sign-in**, and choose who may sign in by e-mail address or domain. The password stays as the second way in.
- The password of the web interface and the token for AI clients can be changed on the same page. The change holds at once, without an edit of `config.toml`.
- The documentation has a page about the [skill for AI coding agents](https://openrunner.keremgok.tr/agent-skill/).

### Fixed
- When you add a server and this page has no outside address yet, the message names the right group of the settings (**Addresses**).

## [1.9.4] - 2027-01-01

### Added
- OpenRunner has a logo. The web interface shows it in the top bar, on the login page and in the tab of the browser.

### Changed
- The web interface loads its files only once. A later visit gets about 14 KB instead of 318 KB, and after an update the browser loads the new files at once.
- The [documentation site](https://openrunner.keremgok.tr/) has a new design, and its home page shows the steps to the first job.

### Fixed
- The line of a job with many steps no longer tells "1 steps before".
- The entries of the menu stay on one line when the window is narrow.

## [1.9.3] - 2027-01-01

### Added
- One server can be connected with several GitHub accounts, for example your own account and your organizations. Each account gets a private GitHub App of its own, and you choose its repositories on GitHub.
- The web interface has a page **Accounts**. It shows each connected account with the number of its repositories, adds an account or an organization, and removes one.
- When you remove an account, the registrations that the server added for it close after their running jobs. Registrations that you added with a token stay. When you connect the account again, the registrations come back under their old names.
- `openrunner app connect --organization <name>` connects an organization. The MCP tool `connect_github_app` takes `organization` too, and the new tool `remove_github_account` removes an account.
- A server can keep 10,000 registrations for its center instead of 1,000.

### Changed
- The connection with GitHub moved from the page **Registrations** to the page **Accounts**.
- When the name `<server>-<repository>` is taken already, the registration of a chosen repository gets the name `<server>-<account>-<repository>`. The server did not add it before.

## [1.9.2] - 2027-01-01

### Added
- One server can manage others. Add a second Linux server, a Windows computer or a Mac with `openrunner join` and a code from the web interface. The pages then show the jobs, the registrations and the settings of all servers, and **Servers** takes the place of **System**. See the new guide "Several Servers with One Center".
- The repositories that you choose for the GitHub App of the center get a registration on every server. A rule can limit a server to the private repositories or to those of one account.
- Only the servers with the operating system and the processor of the center get its label (default `openrunner`), so a job with `[self-hosted, openrunner]` does not start on another system.
- **Update all** installs a newer version on every server that can take it.
- The MCP tool `list_servers` shows the other servers, and the other tools work on one of them with the argument `server`.
- `openrunner leave` takes a server away from its center. The registrations that it opened for the center close after their running jobs, and your own registrations stay.

### Fixed
- The ring of a running job turns also when the system is set to reduce motion.

## [1.9.1] - 2027-01-01

### Added
- A search field on every page of the web interface finds registrations, repositories and settings. The key `/` leads to it.
- Each registration has its own page in the web interface, with its last jobs, its own settings and its removal. Its settings were on the **Settings** page before.

### Changed
- The web interface has a new design, in a light and a dark theme. Each job is a line of its steps that shows which ones are done, which one runs and where the job stopped.
- The first page is **Now** instead of **Status**. It shows the running jobs with the end of their logs, the failed jobs with their first error, and the jobs that ended last.
- The **Registrations** page has a search and can show only the registrations that run a job or have a problem.
- The **Settings** page is split into groups and gives each setting a plain name. The name in `config.toml` appears when you point at a setting, and the search finds it too.
- Two buttons at the top of each page change the theme and the language.

## [1.9.0] - 2026-12-31

### Added
- The setting `fork_pull_requests` runs the jobs of pull requests from forks, for all registrations or for one. It is a switch on the **Settings** page of the web interface, and `openrunner set` and the MCP tools change it too.
- The web interface shows the harmless HTML tags of a step summary, such as headings, tables, lists, code, `details` and web links. Actions like `github-script` write their summaries that way, and the page showed the tags as text before. Scripts, styles and other attributes still have no effect.

### Changed
- **The jobs of pull requests from forks are refused by default on every registration.** They ran before unless the registration was in the list `fork_pull_requests_disabled`. To run them, set `fork_pull_requests = true`, globally or under `[registrations.<name>]`. The older list may stay in `config.toml`: a registration in it still refuses these jobs, but `openrunner set` and the web interface do not change the list any more.

### Fixed
- A service with more than about 100 registrations keeps all of them connected. They shared one connection to GitHub, which takes 100 waiting requests at once, so the others lost their connection again and again and got their jobs late.

## [1.8.0] - 2026-12-31

### Added
- The MCP tool `read_github_app` asks the service to read at once which repositories you chose for its GitHub App.
- Each release has the file `THIRD_PARTY_LICENSES.txt` with the license texts of the third-party code in the binaries. The Linux packages and the Homebrew archive hold it too.

### Changed
- Connecting a GitHub App is one way now. When GitHub has created the App, the browser goes on to the page where you choose its repositories by itself, from the web interface, from `openrunner app connect` and from the address of the MCP tool `connect_github_app`.
- When you connect the App in the web interface under an address with `https`, GitHub brings you back to the **Registrations** page after each choice of repositories, and the service reads the choice at once. An App that you connected with an earlier version works as before.
- While you connect the App, the service looks for your choice every 5 seconds, so the registrations are there within seconds and not after up to 5 minutes.
- The **Registrations** page and `openrunner status` say that one step is left while the App is installed nowhere. They showed 0 repositories before.

## [1.7.1] - 2026-12-27

### Fixed
- A Linux machine or a job image that uses glibc and also has the package `musl` or `musl-tools`, such as the job image `rust`, now gets the Node.js build for glibc. Earlier versions took the build for Alpine there. On `arm64`, `setup-python` then passed the library directory of that build on to the later steps, and programs such as `node` stopped with `libc.musl-aarch64.so.1: cannot open shared object file`. (#6, thanks to @doguerg)

## [1.7.0] - 2026-12-27

### Added
- OpenRunner runs the jobs of Gitea servers, version 1.27.0 or later, and of Forgejo servers, version 15 or later, next to the ones of GitHub in the same service. Add a registration with `openrunner configure --server-type gitea` or `--server-type forgejo`, on the **Registrations** page of the web interface or with the MCP tool `add_registration`. The new guide "Gitea and Forgejo Actions" describes the labels, the certificates and what differs from GitHub.
- `--ca-file` lets a registration on Gitea or Forgejo trust your own certificate authority, and `--allow-http` permits a server without `https`.
- The history of a job keeps the address of its server, so the link of a job on Gitea or Forgejo leads to that server.
- The skill of the plugin also moves the jobs of a repository on a Gitea or Forgejo server. It can now measure a Mac and the computer it runs on, it changes the settings with `openrunner set`, and it checks that a server is connected with its GitHub App before it relies on the App.

### Changed
- The **Settings** page of the web interface shows `cache_server` as a list: on, off, or the default, which is on only for registrations on Gitea and Forgejo. While the setting is not in `config.toml`, the MCP tool `get_settings` gives `null` for it instead of `false`.

### Fixed
- A canceled job and a stop of the service no longer wait until the download of Node.js ends. Only the first JavaScript action on a machine downloads it, and on a slow connection the job went on for minutes after the cancel. The time limit of the step now ends the download too.
- The skill of the plugin no longer shows the hash of the web password and of the MCP token when it reads the settings of a server.

## [1.6.1] - 2026-12-26

### Added
- The web interface shows the repository, organization or enterprise of each registration with a link to it. The MCP tool `get_status` gives the address too.
- The web interface and the MCP tool `get_status` show why a registration failed, until it is connected again. The reason was only in the log of the service before.
- The **Jobs** page of the web interface filters the jobs by state, repository and registration, and the address of the page keeps the filter. The MCP tool `list_jobs` takes the same filters.
- The log of a step has a button that leads to its first error when that error is far down.

### Changed
- The whole row of a job leads to the job, and a job of the last 24 hours tells how long ago it started.
- The **Status** page of the web interface lists the registrations with a problem first and then the ones that run a job, tells how many have a problem, and leads to the form when there is no registration. The version and the machine are on the **System** page only.
- The form for a new registration tells where the token comes from beside the token.
- The **Settings** page of the web interface groups the settings by topic. The values of each registration are closed until you open them, and the closed line names the values that the registration has of its own. The button that saves stays in sight.
- The **Settings** page of the web interface shows the switches of a registration as "On" and "Off" instead of `true` and `false`.
- The menu of the web interface leads to the documentation, and the title of the browser tab names the page.

### Fixed
- The web interface is easier to use with a keyboard and a screen reader: the focus goes to the new page after a choice in the menu, Escape closes the menu on a small screen, and the borders of the fields and the examples in them have enough contrast.
- A page of the web interface shows its heading at once and not only when its data is there.
- When the service refuses a value on the **Settings** page of the web interface, the reason now shows below that value. Earlier versions showed it at the end of the page, often out of sight. A refused value of a registration is found too.

## [1.6.0] - 2026-12-26

### Added
- The skill that moves a repository onto OpenRunner is now a plugin for Claude Code, Codex, OpenCode, Devin CLI, GitHub Copilot CLI and Antigravity. The README has the install command and the way updates arrive for each agent. The skill moved from `skills/openrunner/` to `plugins/openrunner/skills/openrunner/`. A copy in `~/.claude/skills/` gets no updates, so delete it after you install the plugin.
- `keep_workspace = true` leaves the workspace of a job on the host to the next job, so `actions/checkout` gets only the changes. It is off by default, for all registrations or for one under `[registrations.<name>]`. Jobs of pull requests from forks still start and end with an empty workspace, unless `keep_workspace_fork_pull_requests` is on too. Jobs in containers do not change. A restart and an update keep these workspaces.

### Changed
- Each job that does not keep its workspace now empties it at the start too, not only at the end, so files of a job that was cut off do not reach the next one. OpenRunner puts a small file with the name `not kept` beside such a workspace. A link in the place of the workspace or of the directory above it is removed at the start of a job, and what it leads to stays.

### Fixed
- The removal of the workspace and of the temp folder of a job no longer stops the rest of the service. In earlier versions, the logs of the other jobs, the web interface and `/metrics` waited while the files of a large job on the host were removed.
- A job on the host no longer leaves files for the next job when one of its programs still runs at the end. The programs that the job left running now end before its workspace is emptied. On Windows, a file that such a program had open stayed there, and the next job of the registration found it. A file that still cannot be removed is now a warning in "Complete job".

## [1.5.1] - 2026-12-26

### Fixed
- On Windows, the end of a job finds more of the programs that the job left running. Earlier versions could miss a program that gave back memory at that moment, and the program stayed open.

## [1.5.0] - 2026-12-26

### Added
- A server can add its registrations itself through a GitHub App of its own. You connect the server once from the web interface, with `openrunner app connect`, or with the MCP tool `connect_github_app`, and then choose the repositories on GitHub. The server adds a registration for each chosen repository within 5 minutes, and removes the one that it added when you take the repository out of the choice. It never changes a registration that you added with a token. `github_app_sync = false` turns the automatic registrations off.
- Windows `x64` and `arm64`. `install.ps1` installs OpenRunner as a Windows service that runs the jobs of all registrations on the machine, by default under the account `NT AUTHORITY\NetworkService`. `openrunner update`, the web interface and `auto_update` install later versions, and the running jobs end first. `container:`, `services:` and Docker actions do not run on Windows, as with the official runner. A job finds the programs that Git for Windows brings, such as the `gzip` that `actions/cache` needs, without a change of `PATH`.

### Changed
- The project moved to `github.com/Open-Runner/OpenRunner`. Links to the old address and `openrunner update` of earlier versions still work. The job images are now at `ghcr.io/open-runner/openrunner-job`. The images at `ghcr.io/kilimcininkoroglu/openrunner-job` stay, but they get no new builds. A server without `default_image` uses the new address after the update. Change the address in a workflow or in a `default_image` that names the old one.
- A job downloads up to four of its actions at the same time. "Set up job" takes less time for a job with several actions, and its log keeps the same lines in the same order.
- The clean-up of the action and tool caches at the end of a job no longer holds up the live logs and the lock renewals of the other jobs. During a clean-up, a directory whose name ends with `.evicted` and a number can show up in these caches.

### Fixed
- A `run` step in host mode shows the full path of its shell in the `shell:` line, as the official runner does. A shell that the machine does not have ends the step with `<shell>: command not found`. A step without `shell:` uses the `bash` of a directory that an earlier step added to `GITHUB_PATH`.
- In host mode, the directories of `GITHUB_PATH` stay in front of the search path when a step sets its own `PATH` in `env`. Earlier versions lost them in such a step. When the search path already starts with them, they are not added a second time.
- The files that a step writes to (`GITHUB_ENV`, `GITHUB_OUTPUT`, `GITHUB_STATE`, `GITHUB_PATH` and `GITHUB_STEP_SUMMARY`) can start with a byte order mark and can be UTF-16, as the official runner allows. A byte that is not valid UTF-8 no longer fails the step.
- In host mode, a job with `container:` or `services:` fails in the step "Initialize containers", as with the official runner. Earlier versions failed it in "Set up job", so steps with `if: always()` or `if: failure()` did not run. In a job with only `services:`, these steps run on the host.
- The annotation of a file whose name has a backslash shows the right file on Linux and macOS. On macOS, the path of an annotation can differ from the workspace in upper and lower case.
- `~` in a pattern of `hashFiles` works without the variable `HOME`: it is then the home directory that the system has for the user.
- An action finds an input whose name has letters outside `a`-`z`. The variable of the input `şehir` is now `INPUT_ŞEHIR`, as with the official runner. Earlier versions left such letters in lower case.
- The file of a problem matcher, `action.yml` and `.git/config` can start with a byte order mark and can be UTF-16, as the official runner allows. A problem matcher file without content no longer fails the step.
- The owners of two problem matchers are the same when they differ only in upper and lower case, also with letters outside `a`-`z`. The same holds for the address of the repository in `.git/config`, which decides whether an annotation gets its file.

## [1.4.0] - 2026-12-24

### Added
- `.deb` and `.rpm` packages for Linux `x64` and `arm64`. One command installs OpenRunner and starts the service. `openrunner update`, the web interface and `auto_update` install later versions as before. A removal keeps the registrations and the settings, and `apt purge` deletes them.
- Homebrew cask for Apple Silicon Macs. `brew install --cask KilimcininKorOglu/tap/openrunner` installs OpenRunner and starts the service. An upgrade lets the running jobs end first. A removal keeps the registrations and the settings, and `brew uninstall --zap openrunner` moves them to the Trash.
- Job images with the common build tools for `x64` and `arm64`: `ghcr.io/kilimcininkoroglu/openrunner-job` with the tags `full`, `go`, `rust`, `node`, `python`, `php`, `java` (also for Kotlin), `dotnet` and `swift`.
- `extra_env` under `[registrations.<name>]` gives the jobs of one registration environment variables of their own, as the `.env` file of the official runner does. A registration can also get a hook of its own this way. The web interface, MCP and `openrunner set` can change it, and no restart is needed.

### Changed
- When a newer version of a job image arrives, OpenRunner removes the old version after the job, so old versions no longer fill the disk. It removes only images that a job used, and never one that has a tag or that a container uses.
- A server without `default_image` uses the `full` job image and no longer `ubuntu:24.04`. It downloads about 700 MB when it needs the image for the first time. `default_image = "ubuntu:24.04"` brings the old image back. A server that sets `default_image` keeps its image.
- Problem matchers read a log line with its color codes, as the official runner does. A matcher whose pattern does not allow for color codes no longer finds an error in a colored line. Turn the colors of the tool off to get its annotations.

### Fixed
- In the pattern of a problem matcher, `\d`, `\w`, `\s` and `\b` follow the rules of the official runner and no longer accept digits, letters and spaces outside ASCII. `[` inside a set is a plain character, and `[a-z-[aeiou]]` takes the second set away from the first.
- A problem matcher drops a line or column number above 2147483647, as the official runner does.
- When a problem matcher finds a line but its message is empty or its severity is unknown, the next matcher gets the line.
- `actions/setup-dotnet` and other actions whose problem matcher looks ahead or behind in its pattern run. Earlier versions failed the step with "look-around, including look-ahead and look-behind, is not supported".

## [1.3.0] - 2026-12-24

### Added
- Local cache server. With `cache_server = true`, the jobs keep the caches of `actions/cache`, `setup-node`, Docker builds with `type=gha` and similar tools on the disk of the server and not at GitHub. No workflow change is needed. It is off by default. `cache_server_max_size` (default 20 GB) limits the caches of all repositories together, and a registration can have its own `cache_server` value. The first jobs after the change find no cache.
- `max_concurrent_jobs` limits the jobs that run at the same time on the whole server, over all registrations. The other jobs wait in the queue of GitHub. A registration that waits longer than 30 seconds shows as offline on GitHub until there is space.
- `min_free_disk` stops new jobs while the disk of the data directory or of Docker has less free space than this value.
- `openrunner settings` lists the settings, and `openrunner set` changes one. A running service uses the change at once.
- `openrunner list` shows the registrations on the machine, also while the service is stopped. `openrunner status` shows what the running service does.
- `openrunner doctor` looks for what keeps the machine from running jobs: the settings, the data directory, the service, Docker, SELinux, the connection to GitHub and each registration.
- With `auto_update = true` the service looks for a new version once a day and installs it. The running jobs end before the restart. It is off by default.
- With `log_format = "json"` each line of the service log is one JSON object. The lines about the start and the end of a job have the job and its result in their own fields.

### Changed
- When a job on the host ends, "Complete job" ends the programs that the job started and that still run. A program that must continue to run, for example one that starts with `nohup ... &`, has to start with `RUNNER_TRACKING_ID=""` in front of the command. On macOS, the programs of the system, such as `/bin/sleep`, are not found and continue to run.
- On macOS, the service and its jobs run without the processor and disk limits of a background process. An existing install gets this after one run of the new `deploy/install-macos.sh`.

### Fixed
- `actions/cache/save`, `actions/cache/restore` and other actions whose script or Dockerfile lies above the directory of the action run. Earlier versions refused them.
- A job on the host can open more files at the same time. Earlier versions kept the low limit of the service manager (256 on macOS, 1024 on Linux), so large builds and tests failed with "Too many open files".
- An error in `config.toml` no longer writes the wrong line to the service log, because that line can hold the hash of a password.
- A second run of `deploy/install-macos.sh` no longer fails with "Bootstrap failed: 5" and leaves the service stopped.
- A live log connection that GitHub closed and that the service opened again is a warning in the service log and no longer an error.

## [1.2.1] - 2026-12-23

### Added
- A workflow step or a composite action can use an action of its own repository without a checkout: `uses: $/path/to/action`.
- The job log marks the start and the end of each step inside a composite action, with its name, result and time, when GitHub asks for it. The web interface shows these steps as open parts of the log.
- When GitHub turns it on for a job, the steps of a nested composite action get the repository and the ref of that action in the `github` context.
- With step debug logging on, the job log shows how each expression is evaluated: the expression, the value of each part and the result. It also shows when the condition of each step inside a composite action is evaluated, and when that step starts and ends.
- A request that is sent again after a failure carries the `X-Is-Retry` header.

### Changed
- Every JavaScript action and every `.js` job hook runs on Node.js 24, also when the action asks for Node.js 12, 16 or 20. The variables that chose the version have no effect any more. The service deletes the Node.js 20 directories of earlier versions when it starts.
- A registration of github.com that GitHub moved to new settings no longer goes back to its old settings when it cannot connect. The service writes an error and tries again every minute.

### Fixed
- An action in a private repository can be downloaded. Earlier versions requested the archive of most actions without a token, so GitHub answered 404, and downloads of public actions counted against the rate limit of the IP address.
- A token that GitHub sends to download an action is hidden in the job log.
- A short GitHub outage (429, 502, 503 or 504) or network error no longer ends the attempt to connect, to wait for a job, to take or complete a job, or to look up an action. The request is sent again up to three times.
- When a job is cancelled while a composite action runs, the steps of that action with `always()` or `cancelled()` run to their end. `cancelled()` inside a composite action now asks for the status of the job.
- When the service stops while a composite action runs and that action has more steps, the job ends as cancelled and not as failed.
- The `defaults.run` settings of a job no longer change the directory or the shell of the steps inside a composite action.
- When a workflow step with a composite action reaches its `timeout-minutes`, the step inside it fails with a timeout error and no longer counts as cancelled.
- The pre scripts of actions inside a composite action run, and their post scripts get the inputs, the environment and the outputs of that action.
- The steps of a composite action see the variables that earlier steps changed, and get the correct `github.action_repository`, `github.action_ref` and `github.action_path`.
- A composite action continues with its `always()` and `failure()` steps after a step that could not start, and writes the error of a failed step only once.
- An output that the pre or post script of an action writes no longer changes the outputs of its main step.
- The web interface and the MCP server show the summaries of the steps inside composite actions.
- A `.js` job hook works on a new install. The service downloads Node.js for it.
- The environment variables that say if a registration belongs to github.com or to another server have an effect.

## [1.2.0] - 2026-12-22

### Added
- MCP server for AI clients such as Claude Code. Its 13 tools do what the web interface does: show registrations, jobs, logs and summaries, cancel a job, change settings, add and remove registrations, install a new version, and restart the service. It is off by default. To turn it on, set `web_listen` and `mcp_token_hash`.
- `openrunner mcp-token` makes the token for the MCP server and prints the line for the config file. The token is shown once, and the config file holds only its hash.
- The web interface can add and remove registrations. You type the GitHub token each time, and the service does not save it. A removal also deletes the values of that registration in the config file.
- The web interface can install a new version. While `web_listen` is set, the service looks for a new version once a day. It installs one only when you ask for it, and restarts after the running jobs.

### Changed
- The web interface, the MCP server and `/metrics` answer from the start of the service, while it still cleans up after an earlier run. The log names the clean-up, and each registration shows as starting. Jobs wait until the clean-up ends.
- `deploy/install.sh` now points `/usr/local/bin/openrunner` at a link in the data directory, so that the service can install a new version itself. An existing Linux install gets this after one run of the new script. `openrunner update` does not change it.
- `web_listen` needs a login, an MCP token, or both. The part without its secret is not served.
- The documentation site moved to https://openrunner.keremgok.tr/. The old address redirects to it.

### Fixed
- The service no longer ends when every registration has failed. It tries each failed registration again every minute, so you can still remove a broken one in the web interface.

## [1.1.0] - 2026-12-22

### Added
- Web interface in English and Turkish, with a light and a dark theme. It shows the state of each registration, the running and the ended jobs, and the log of a running step live. It is off by default. To turn it on, set `web_listen` to a loopback address, `web_admin_user`, and `web_admin_password_hash`. For access from another host, put an HTTPS reverse proxy in front of it and set `web_url`.
- The web interface can cancel a running job, change the settings of the config file, and restart the service after the running jobs.
- `openrunner web-password` makes the password hash for the web interface.
- Job history: while the web interface is on, the service keeps the step logs and the step summaries of each job. `history_max_days` (default 90) and `history_max_size` (default 5 GB) limit it, and the oldest jobs go first.
- A running service takes changed settings without a restart. `openrunner reload` applies a change at once and prints the result.
- A running service takes registrations that `openrunner configure` adds or replaces and lets go of those that `openrunner remove` deletes, without a restart.
- `log_level` now sets which lines the service writes to its log. Before this version, the setting had no effect.

### Changed
- `openrunner run` without a registration no longer fails. The process stays up and waits for the first registration.
- The systemd unit lets the service write `/etc/openrunner`, because the web interface saves the settings there. An existing Linux install gets this after one run of `deploy/install.sh` and `systemctl restart openrunner`. `openrunner update` does not change the unit.

### Fixed
- `openrunner configure` refuses a registration name that starts with `.`. Such a registration was added on GitHub, but it never took a job.
- After `openrunner configure --replace`, the old registration no longer deletes or overwrites the files of the new one when it ends.
