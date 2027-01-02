/** The texts of the page in each language, and dates and durations. */

/** The kinds of servers and their names, which are the same in each language. */
export const SERVERS = { github: "GitHub", gitea: "Gitea", forgejo: "Forgejo" };

export const TEXTS = {
  en: {
    "settings.group.access": "Sign-in",
    "login.sso": "Sign in with SSO",
    "login.sso.tab": "Finish the sign-in in the new tab. This page then goes on where you were.",
    "login.or": "or",
    "access.word": "Current password of this page",
    "access.confirm": "Sign in with SSO again to confirm this change. You come back to this page then.",
    "access.confirm.go": "Sign in again",
    "access.change": "Change",
    "access.close": "Close",
    "access.password": "Username and password",
    "access.password.none": "Nobody can sign in with a password.",
    "access.password.new": "New password, at least {count} characters",
    "access.password.save": "Change the password",
    "access.mcp": "Token for AI clients (MCP)",
    "access.mcp.on": "AI clients with the token can use this server.",
    "access.mcp.off": "No AI client can use this server.",
    "access.mcp.make": "Make a new token",
    "access.mcp.replaces": "The token that is in use now stops working at once.",
    "access.mcp.address": "The address for the AI client:",
    "access.mcp.token": "The new token:",
    "access.mcp.once": "Copy it now. It is not shown again.",
    "access.mcp.remove": "Remove the token",
    "access.mcp.remove.about": "AI clients cannot use this server any more.",
    "access.sso.title": "Sign-in with SSO",
    "access.sso.on": "On, through {issuer}",
    "access.sso.off": "People sign in with the account of their organization. It works with each OpenID Connect provider, such as Google, Microsoft Entra ID, Okta and Keycloak.",
    "access.sso.no_url": "First give the public address of this page in the settings, under Addresses. It must begin with https.",
    "access.sso.broken": "The saved SSO settings cannot be read, so nobody can sign in with SSO. The service log has the reason.",
    "access.sso.set_up": "Set up SSO",
    "access.sso.save": "Save the SSO settings",
    "access.sso.redirect": "Redirect URI for the provider",
    "access.sso.logout_notice": "Back-channel logout URL for the provider (optional)",
    "access.sso.issuer": "Address of the provider (issuer)",
    "access.sso.client_id": "Client ID",
    "access.sso.client_secret": "Client secret",
    "access.sso.kept": "Leave empty to keep the saved one",
    "access.sso.allowed": "Who may sign in: an e-mail address or a domain on each line",
    "access.sso.remove": "Turn SSO off",
    "access.sso.remove.about": "Everyone who signed in with SSO is signed out at once. The settings of the provider are deleted.",
    "sso.not_allowed": "Your account may not open this page. Ask the admin to add your e-mail address.",
    "sso.no_email": "The provider did not confirm your e-mail address, so you were not signed in.",
    "sso.cancelled": "The sign-in was cancelled at the provider.",
    "sso.expired": "The sign-in took too long or came from another window. Try it again.",
    "sso.failed": "The sign-in with SSO failed. The service log has the reason.",
    "error.sso_off": "SSO is not turned on, or this page was not opened at its public address.",
    "error.no_web_url": "SSO needs the public address of this page. Give it in the settings, under Addresses.",
    "error.short_password": "The new password is too short.",
    "error.not_confirmed": "The confirmation is over. Close this window and start again.",
    "error.sso_provider": "The provider cannot be used. Check its address; the service log has the reason.",
    "update.about.far": "Version {version} is available. When it is installed, the server takes no new job, waits for its running jobs and starts again on the new version.",
    "restart.about.far": "The server takes no new job, waits for its running jobs and starts again.",
    "servers.show": "Open the Servers page",
    "menu.servers": "Servers",
    "servers.one": "Server",
    "servers.missing": "No answer from: {names}. Their jobs and registrations are not shown.",
    "servers.count": "{count} servers",
    "servers.seen": "Connected last",
    "servers.offline": "This server is not connected. Its jobs go on without this page.",
    "servers.jobs": "Jobs running: {count}",
    "servers.away": "Not connected, last seen {ago}",
    "servers.never": "Was not connected yet",
    "servers.new": "{version} is available",
    "servers.add": "Add a server",
    "servers.more": "More servers",
    "servers.more.about": "Manage other computers with OpenRunner from this page. They take the repositories of the GitHub accounts of this server.",
    "servers.center": "Center",
    "servers.joined": "This server belongs to the center {url} as {name} and is connected.",
    "servers.joined_offline": "This server belongs to the center {url} as {name}, but it is not connected.",
    "servers.broken": "The center cannot be used: {reason}",
    "servers.rule": "Repositories",
    "servers.rule.about": "Which repositories of the GitHub accounts this server takes.",
    "servers.rule.all": "All repositories",
    "servers.rule.private": "Only private repositories",
    "servers.rule.account": "Only repositories of {account}",
    "servers.rule.saved": "The rule is saved. The registrations change within a minute.",
    "servers.remove": "Remove the server",
    "servers.remove.title": "Remove",
    "servers.remove.about": "{name} leaves this page. It closes the registrations that it got from here after its running jobs. The program stays on it.",
    "servers.remove.question": "Remove the server {name}?",
    "servers.update": "Update all",
    "servers.update.question": "Update {names}? Each one restarts after its running jobs.",
    "servers.code.make": "Make the code",
    "servers.code.command": "Run this on the other server. On Linux, put sudo -u openrunner before it.",
    "servers.code.code": "It asks for this code:",
    "servers.code.about": "The code is good for one server and 10 minutes.",
    "servers.code.no_url": "Another server cannot reach this page yet. First give the https address of this page in the settings, under Addresses, then start again.",
    "jobs.server": "Server",
    "jobs.server.all": "All servers",
    "jobs.older_of_server": "Choose a server to see its older jobs.",
    "add.place": "On the server",
    "settings.only_there": "The environment variables can be changed only on the page of that server itself.",
    "error.wrong_password": "The password is wrong.",
    "error.unknown_server": "This server is not here any more.",
    "error.server_offline": "This server is not connected now.",
    "error.server_timeout": "This server took too long to answer.",
    "error.server_too_old": "This server has an older version that cannot do this. Update it first.",
    "error.bad_server": "This server gave an answer that cannot be used.",
    "error.is_member": "This server belongs to a center itself, so it cannot have servers.",
    "error.local_only": "This can be changed only on the page of that server itself.",
    "menu.now": "Now",
    "menu.jobs": "Jobs",
    "now.none": "No job is running",
    "now.one": "1 job is running",
    "now.many": "{count} jobs are running",
    "now.last": "{name}, {ago}",
    "now.look": "Needs a look",
    "now.ended": "Ended last",
    "now.stopped_at": "Stopped at the step {step}",
    "now.all_running": "All running jobs",
    "now.start": "Connect a repository",
    "steps.before": "{count} before",
    "steps.after": "{count} more",
    "search.label": "Find a registration, repository or setting",
    "search.none": "Nothing was found.",
    "search.registration": "Registration",
    "search.jobs": "Jobs",
    "search.setting": "Setting",
    "registrations.search": "Name or address",
    "registrations.show.all": "All ({count})",
    "registrations.show.busy": "Running a job ({count})",
    "registrations.show.problems": "With a problem ({count})",
    "registrations.no_match": "No registration matches.",
    "registrations.more": "Show more ({count})",
    "registration.open": "Open the address",
    "registration.settings": "Settings",
    "registration.all_jobs": "All jobs of this registration",
    "registration.remove": "Remove the registration",
    "settings.name.execution_mode": "Where jobs run",
    "settings.name.default_image": "Default container image",
    "settings.name.max_concurrent_jobs": "Jobs at the same time",
    "settings.name.min_free_disk": "Free disk space to keep",
    "settings.name.fork_pull_requests": "Pull requests from forks",
    "settings.name.keep_workspace": "Keep the files between jobs",
    "settings.name.keep_workspace_fork_pull_requests": "Keep the files for forks too",
    "settings.name.cache_server": "Cache server",
    "settings.name.cache_server_max_size": "Size limit of the cache server",
    "settings.name.cache_max_size": "Size limit of actions and tools",
    "settings.name.history_max_days": "Days of job history",
    "settings.name.history_max_size": "Size limit of the job history",
    "settings.name.github_app_sync": "Follow the choice of repositories on GitHub",
    "settings.name.label": "Label of new registrations",
    "settings.name.reported_version": "Version told to GitHub",
    "settings.name.auto_update": "Automatic updates",
    "settings.name.update_url": "Address of the updates",
    "settings.name.web_listen": "Address of this page on the server",
    "settings.name.web_url": "Public address of this page",
    "settings.name.metrics_listen": "Address of the metrics",
    "settings.name.log_level": "Detail of the service log",
    "settings.name.log_format": "Form of the service log",
    "settings.name.data_dir": "Data directory",
    "settings.name.bin_link": "Link to the program",
    "settings.name.cpus": "Processor limit",
    "settings.name.memory": "Memory limit",
    "settings.name.extra_env": "Environment variables",
    "menu.registrations": "Registrations",
    "menu.settings": "Settings",
    "menu.system": "System",
    "menu.label": "Main menu",
    "menu.docs": "Documentation",
    "menu.docs.address": "https://openrunner.keremgok.tr/web-interface/",
    "login.title": "Sign in to OpenRunner",
    "login.user": "Username",
    "login.password": "Password",
    "login.submit": "Sign in",
    "login.busy": "Signing in…",
    "login.cookie":
      "The browser did not keep the session. Safari does this when the address is not HTTPS. Use Chrome or Firefox, or open the HTTPS address.",
    "logout": "Sign out",
    "language.use": "Switch to English",
    "theme.change": "Change the theme",
    "error.offline": "The server cannot be reached.",
    "error.wrong_login": "The username or the password is wrong.",
    "error.timeout": "The server took too long to answer.",
    "error.not_found": "This page does not exist.",
    "error.not_running": "This job is not running any more.",
    "error.no_restart": "The service cannot restart itself.",
    "error.cannot_start":
      "Nothing was done, because the service could not start again with its config file. Its log has the reason.",
    "error.no_new_version": "No newer version is known any more.",
    "error.cannot_install":
      "The service cannot install a version itself. Run openrunner update on the server.",
    "error.bad_request": "The server did not understand the request. Load the page again.",
    "error.broken_file":
      "The config file has an error, so its settings cannot be shown. The log of the service has the reason.",
    "error.cannot_serve":
      "Nothing was saved, because the service could not start with this change. Its log has the reason.",
    "error.file_changed":
      "Nothing was saved, because the config file was changed in between. Load the settings again. What you typed is lost then.",
    "error.invalid_setting": "Nothing was saved, because a value cannot be used.",
    "error.locked": "Nothing was saved, because an environment variable sets this value.",
    "error.read_only":
      "The settings cannot be changed here, because the service cannot write to its config file.",
    "error.too_large": "Nothing was saved, because the change is too large.",
    "error.operation_runs": "Another operation still runs. Try again when it is done.",
    "error.restarting": "The service waits for its restart, so nothing was started.",
    "error.unknown_registration": "This registration is not on this machine any more.",
    "error.one_token": "A token is needed.",
    "error.long_label": "A label can have 256 characters at most.",
    "error.app_connected": "This account is connected already.",
    "error.wrong_state": "The answer of GitHub is not for a connection that this server started in the last hour. If your GitHub account shows the new App under Settings > Developer settings > GitHub Apps, delete it there. Then add the account again.",
    "error.setting": "Setting: {setting}.",
    "error.wrong_origin":
      "The server does not accept this address. Open the page at the https:// address that web_url names.",
    "error.other": "The server had an error ({code}). Its log has the details.",
    "status.machine": "Machine",
    "status.version": "Version",
    "status.system": "System",
    "status.started": "Running since",
    "status.none": "There is no registration, so no job runs here yet.",
    "status.connected": "All registrations are connected.",
    "status.problems": "Registrations with a problem: {count} of {total}",
    "status.recent": "Latest jobs",
    "status.all": "All jobs",
    "status.idle": "Idle",
    "hold.jobs":
      "No new job is taken: as many jobs run as this server may run at the same time ({limit}). The next jobs wait in the queue of GitHub, Gitea or Forgejo.",
    "hold.disk":
      "No new job is taken: the disk of {path} has {free} free, and at least {min} is needed. The next jobs wait in the queue of GitHub, Gitea or Forgejo.",
    "hold.unknown_disk":
      "No new job is taken: the free space of {path} cannot be read ({error}). The next jobs wait in the queue of GitHub, Gitea or Forgejo.",
    "status.job": "Runs a job",
    "link.starting": "Starting, the service cleans up first",
    "link.connected": "Connected",
    "link.waiting": "Waits, no new job is taken. GitHub, Gitea or Forgejo can show it as offline.",
    "link.disconnected": "Not connected",
    "link.reconnecting": "Reconnecting",
    "link.ended": "Ended",
    "link.failed": "Failed, tried again every minute",
    "jobs.none": "No job has run yet.",
    "jobs.no_match": "No job matches the filter.",
    "jobs.show_all": "Show all jobs",
    "jobs.state": "State",
    "jobs.state.all": "All states",
    "jobs.repository": "Repository",
    "jobs.repository.all": "All repositories",
    "jobs.registration": "Registration",
    "jobs.registration.all": "All registrations",
    "loading": "Loading…",
    "log.first_error": "Go to the first error",
    "jobs.pages": "Pages",
    "jobs.page": "Page {page} of {pages}",
    "jobs.newer": "Newer",
    "jobs.older": "Older",
    "job.missing": "This job is not in the history. Old jobs are removed.",
    "job.unreadable": "The record of this job cannot be read.",
    "job.open": "Open the run on {server}",
    "job.cancel": "Cancel job",
    "job.cancel.question": "Cancel this job?",
    "job.cancelling": "Cancelling…",
    "job.steps": "Steps",
    "job.errors": "Errors of the job",
    "job.registration": "Registration",
    "job.workflow": "Workflow",
    "job.event": "Event",
    "job.ref": "Branch or tag",
    "job.commit": "Commit",
    "job.started": "Started",
    "job.attempt": "Attempt",
    "state.running": "Running",
    "state.success": "Succeeded",
    "state.failure": "Failed",
    "state.cancelled": "Cancelled",
    "state.skipped": "Skipped",
    "state.abandoned": "Lost its connection to GitHub",
    "state.cut": "Interrupted",
    "state.unreadable": "Unreadable",
    "state.pending": "Waiting",
    "restart": "Restart",
    "restart.title": "Restart the service",
    "restart.about":
      "The service takes no new job, waits for the running jobs and then restarts. You must sign in again after that.",
    "restart.question": "Restart the service? The restart cannot be stopped once it waits.",
    "restart.busy": "It waits for the jobs of these registrations, with no time limit: {names}.",
    "restart.waiting":
      "The service restarts when no job runs any more. It takes no new job until then.",
    "restart.impossible":
      "The service was not started through its installed link, so it cannot restart itself. Restart it on the server.",
    "update": "Install the update",
    "update.title": "Update",
    "update.available": "Version {version} is available.",
    "update.available.for": "Version {version} is available for {names}.",
    "update.open": "Open the System page",
    "update.none": "No newer version is known. The service looks for one once a day.",
    "update.about":
      "Version {version} is available. After the installation the service takes no new job, waits for the running jobs and then restarts with the new version. You must sign in again after that.",
    "update.impossible":
      "Version {version} is available, but this service cannot install it itself. Run openrunner update on the server. On Linux, one run of the new install.sh there lets this page install later versions.",
    "update.question":
      "Install version {version}? The service restarts with it, and that cannot be stopped after the installation.",
    "settings.group.jobs": "Jobs",
    "settings.group.storage": "Caches and job history",
    "settings.group.github": "GitHub",
    "settings.group.updates": "Updates",
    "settings.group.network": "Addresses",
    "settings.group.log": "Service log",
    "settings.group.files": "Files on the server",
    "settings.group.other": "Other settings",
    "settings.running_jobs": "Running jobs go on with the settings that they started with.",
    "settings.restart": "These settings are used after a restart: {names}.",
    "settings.after_restart": "Used after a restart.",
    "settings.next_command": "Used by the next command.",
    "settings.default": "As in the general settings",
    "settings.on": "On",
    "settings.off": "Off",
    "settings.no_limit": "No limit",
    "settings.extra_env":
      "Environment variables of the jobs of this registration, one NAME=value on each line. Steps inside a container do not get them. Everyone who can open this page sees the values.",
    "settings.locked": "An environment variable sets this, so it cannot be changed here.",
    "settings.save": "Save changes",
    "settings.saved": "The changes were saved.",
    "settings.same": "There is no change to save.",
    "settings.reload": "Load the settings again",
    "settings.leave": "Leave the page",
    "settings.ask.leave": "There are unsaved changes. They are lost when you leave the page.",
    "settings.ask.web_url":
      "Change the public address of this page? The page then opens only at the new address and at the own address of the server (127.0.0.1).",
    "settings.ask.web_listen":
      "Turn the web interface off? This page does not open any more after the next restart. Only an edit of the config file on the server turns it on again.",
    "settings.about.default_image":
      "The image for a job that runs in a container and names no image of its own.",
    "settings.about.execution_mode":
      "host: on this machine. container: in a Docker container. auto: where the job asks for.",
    "settings.about.fork_pull_requests":
      "Runs the jobs of pull requests from forks. Off: these jobs are refused.",
    "settings.about.keep_workspace":
      "A job on this machine finds the files of the job before it, so the checkout is faster. Off: each job starts with an empty directory.",
    "settings.about.keep_workspace_fork_pull_requests":
      "Holds for the jobs of pull requests from forks too, while the files are kept between jobs. The files of a fork then stay for the next job.",
    "settings.about.cache_max_size":
      "The ones that were not used for the longest time go first. Example: 10GB.",
    "settings.about.cache_server":
      "Keeps the caches of actions/cache, setup-node, Docker builds and similar tools on this server. Off: the jobs of GitHub use the caches at GitHub, and the jobs of Gitea and Forgejo have no cache. The first jobs after a change find no cache.",
    "settings.unset.cache_server": "On only for Gitea and Forgejo (default)",
    "settings.about.cache_server_max_size":
      "For all repositories together. The caches that were not used for the longest time go first. Example: 20GB.",
    "settings.about.history_max_days": "Jobs older than this number of days leave the history.",
    "settings.about.history_max_size":
      "The oldest jobs leave it first. Example: 5GB.",
    "settings.about.max_concurrent_jobs":
      "How many jobs may run at the same time on this server. The jobs of all registrations count together, and the others wait in the queue of GitHub, Gitea or Forgejo. 0: no limit.",
    "settings.about.min_free_disk":
      "No new job is taken while a disk has less free space than this. Running jobs go on. Example: 10GB. 0: off.",
    "settings.about.log_level":
      "How much the service writes to its log: error the least, trace the most.",
    "settings.about.log_format":
      "The form of the service log: plain text, or one JSON object per line for a log collector.",
    "settings.about.web_url":
      "The https address of this page behind a reverse proxy. Empty: the page opens only at the own address of the server.",
    "settings.about.data_dir":
      "The directory of the registrations, the work and the caches. A change does not move the old directory.",
    "settings.about.bin_link": "The link to the installed version. An update changes it.",
    "settings.about.metrics_listen":
      "The address of the Prometheus metrics. Example: 127.0.0.1:9090. Empty: off.",
    "settings.about.web_listen":
      "The address of this page on the server. Example: 127.0.0.1:8090. Empty: the web interface is off.",
    "settings.about.reported_version": "The version that GitHub is told.",
    "settings.about.label": "The label that a new registration gets.",
    "settings.about.auto_update":
      "Installs a new version without asking you. The service looks for one once a day and restarts with it after the running jobs.",
    "settings.about.github_app_sync": "Adds a registration for each repository that you choose on GitHub for a connected account, and removes the registration from this server when you choose the repository no more. Registrations that you added yourself stay as they are.",
    "settings.about.update_url": "The address that has the new versions.",
    "registrations.none": "There is no registration yet.",
    "registrations.add": "Add a registration",
    "registrations.remove": "Remove",
    "registrations.options": "More options",
    "menu.accounts": "Accounts",
    "accounts.add": "Add an account",
    "accounts.about": "GitHub asks you to create an App for this server, and then to choose the repositories.",
    "accounts.own": "My GitHub account",
    "accounts.organization": "An organization",
    "accounts.organization.name": "Name of the organization",
    "accounts.go": "Continue on GitHub",
    "accounts.none": "No GitHub account is connected. Connect one, and the repositories that you choose on GitHub get their registrations by themselves.",
    "accounts.unknown": "Unknown account",
    "accounts.choose": "Choose repositories",
    "accounts.repositories": "Repositories: {count}",
    "accounts.read": "Last read: {at}",
    "accounts.unread": "Its repositories are not read yet",
    "accounts.nowhere": "One step is left: choose the repositories.",
    "accounts.failed": "Its repositories could not be read: {reason}",
    "accounts.broken": "The server cannot use the file of its App: {reason}",
    "accounts.member": "The center {url} chooses the repositories of this server.",
    "accounts.remove": "Remove",
    "accounts.remove.question": "Remove the account {name}? The registrations that the server added for it close after their running jobs. The ones that you added stay.",
    "accounts.removed": "The account {name} is removed. Its App is still on GitHub.",
    "accounts.removed.link": "Delete it on GitHub",
    "registrations.connect": "Connect a GitHub account",
    "error.too_many_accounts": "This server is connected with 50 accounts, and it cannot take more.",
    "error.unknown_account": "This account is not connected any more.",
    "error.invalid_organization": "The name of an organization holds only letters, digits and hyphens.",
    "operation.code.too_many_accounts": "This server is connected with 50 accounts, and it cannot take more.",
    "app.waiting": "The answer of GitHub waits until the running operation is done.",
    "app.left":
      "If your GitHub account shows the new App under Settings > Developer settings > GitHub Apps, delete it there before you start again.",
    "token": "Token",
    "token.kind": "Kind of token",
    "token.registration": "Registration token",
    "token.runner": "Runner token",
    "token.removal": "Removal token",
    "token.pat": "Personal access token (PAT)",
    "add.server": "Git server",
    "add.url": "Address",
    "add.about.url": "The address of a repository, an organization or an enterprise.",
    "add.about.url.own":
      "The https address of a repository or an organization, or of the whole server.",
    "add.about.token":
      "The registration token is in the command that GitHub shows under Settings > Actions > Runners > New self-hosted runner. It is valid for 1 hour. A classic PAT needs the repo scope for a repository and admin:org for an organization. The token is used only for this step and is not saved.",
    "add.name": "Runner name",
    "add.about.token.gitea":
      "Gitea shows the registration token under Settings > Actions > Runners > Create new Runner. A PAT needs the scope write:repository for a repository, write:organization for an organization and write:admin for the whole server. The token is used only for this step and is not saved.",
    "add.about.token.forgejo":
      "Forgejo shows the UUID and the token of a new runner under Settings > Actions > Runners > Create new runner. The token is saved, because the registration works with it. A PAT makes the runner for you and is not saved. It needs the scope write:repository for a repository, write:organization for an organization and write:admin for the whole server.",
    "add.uuid": "UUID",
    "add.about.uuid": "The UUID of the runner, which Forgejo shows beside its token.",
    "add.about.name": "The name that the server shows. Empty: the name of this machine.",
    "add.labels": "Labels",
    "add.about.labels": "Extra labels with a comma between them. Example: gpu,large.",
    "add.about.labels.own":
      "Where the jobs of each label run, with a comma between them. Example: linux:host,ubuntu-latest:docker://node:24. Empty: the ubuntu labels, in a container.",
    "add.runner_group": "Runner group",
    "add.about.runner_group": "Empty: the default group.",
    "add.registration": "Registration name",
    "add.about.registration":
      "The name on this machine. Empty: the runner name. Letters, digits, '-', '_' and '.' can be used, with no '.' at the start.",
    "add.work": "Work directory",
    "add.about.work":
      "The name that is saved in the registration. Empty: _work. It does not change where jobs run.",
    "add.replace": "Replace the runner of the same name",
    "add.about.replace": "GitHub may have a runner of this name already. This one takes its place.",
    "add.about.replace.own":
      "Replaces the registration of this name on this machine. {server} removes the old runner only when you give a PAT.",
    "add.no_default_labels": "Leave out the default labels",
    "add.about.no_default_labels":
      "The runner gets only the labels that you typed, so at least one is needed.",
    "add.ephemeral": "Run one job only",
    "add.about.ephemeral": "The registration runs one job and is removed after it.",
    "add.disable_update": "Tell GitHub that automatic updates are off",
    "add.about.disable_update": "It does not change how OpenRunner is updated.",
    "remove.label": "Remove {name}",
    "remove.question": "Remove the registration {name}?",
    "remove.about": "Its own values in the config file are removed too.",
    "remove.busy": "This registration runs a job. That job goes on to its end.",
    "remove.about.token":
      "The removal token is in the command that GitHub shows under Settings > Actions > Runners > the runner > Remove. It is valid for 1 hour and is not saved.",
    "remove.about.token.own":
      "The PAT needs the scope write:repository for a repository, write:organization for an organization and write:admin for the whole server. It is not saved.",
    "remove.local": "Delete only the files on this machine",
    "remove.about.local":
      "The server is not asked, so no token is needed. A runner that it still has stays in its list.",
    "operation.add.running": "The registration {name} is being added…",
    "operation.add.done": "The registration {name} was added.",
    "operation.add.failed": "The registration {name} was not added.",
    "operation.remove.running": "The registration {name} is being removed…",
    "operation.remove.done": "The registration {name} was removed.",
    "operation.remove.failed": "The registration {name} was not removed.",
    "operation.update.running": "Version {name} is being installed…",
    "operation.update.done":
      "Version {name} was installed. The service restarts with it when no job runs any more.",
    "operation.update.failed":
      "Version {name} was not installed. The service goes on with the version it has.",
    "operation.only_files":
      "If the server does not have this registration any more, choose to delete only the files.",
    "operation.on_server":
      "{server} has the runner {name} (id {id}) now. Remove it there before you try again.",
    "operation.on_own_server":
      "The server has the runner {name} (id {id}) now. Remove it there before you try again.",
    "operation.code.wrong_url":
      "The address is not that of a repository, an organization or an enterprise on https://github.com.",
    "operation.code.wrong_gitea_url":
      "There is no Gitea or Forgejo server at this address, or the address is not its final one. It must begin with https:// and hold no password.",
    "operation.code.gitea_unreachable":
      "The server could not be reached. A server without https or with a certificate of its own can be added only on this machine, with openrunner configure.",
    "operation.code.gitea_failed":
      "The server answered with an error. The log of the service has the details.",
    "operation.code.other_server":
      "The server at this address is not of the kind that you chose. Choose the other kind.",
    "operation.code.no_uuid":
      "A runner token needs the UUID of its runner. Forgejo shows both when you create the runner.",
    "operation.code.no_runner_token":
      "The UUID needs the token of its runner. Forgejo shows both when you create the runner.",
    "operation.code.not_ephemeral":
      "Forgejo made this runner for more than one job. Give a PAT to make one for one job, or do not choose one job only.",
    "operation.code.wrong_label":
      "A label cannot be used. Write name:host for jobs on this machine, or name:docker://image for jobs in a container. Only a Linux machine runs jobs in a container.",
    "operation.code.old_stays":
      "The old runner is still in the list of the server. Delete it there. The log of the service has the details.",
    "operation.code.token_refused":
      "The server did not accept the token. It may be wrong, expired or for another address, or the address does not exist.",
    "operation.code.github_unreachable": "GitHub could not be reached.",
    "operation.code.github_failed":
      "GitHub answered with an error. The log of the service has the details.",
    "operation.code.no_group": "GitHub has no runner group of this name for this address.",
    "operation.code.no_labels": "At least one label is needed.",
    "operation.code.wrong_name":
      "The registration name can have only letters, digits, '-', '_' and '.', with no '.' at the start.",
    "operation.code.name_taken":
      "This machine has a registration of this name already. Type another registration name.",
    "operation.code.leftover":
      "An interrupted change left a directory of this name. The log of the service names it. Delete it on the server.",
    "operation.code.taken_on_github":
      "GitHub has a runner of this name already. Type another runner name or choose to replace it.",
    "operation.code.not_saved": "It could not be saved on this machine.",
    "operation.code.broken_registration":
      "Its files cannot be used to ask the server. Choose to delete only the files.",
    "operation.code.files_left":
      "Not all of its files could be deleted. The log of the service has the details.",
    "operation.code.settings_kept":
      "Its values are still in the config file, because the service could not change that file. The log of the service has the reason.",
    "operation.code.release_unreachable": "The address that has the new versions could not be reached.",
    "operation.code.release_refused":
      "The address that has the new versions did not accept the request now. Try again later.",
    "operation.code.bad_release":
      "This version cannot be used. The log of the service has the reason.",
    "operation.code.not_trusted":
      "The downloaded file is not the signed one, so it was not used. The log of the service has the details.",
    "operation.code.not_installed":
      "The files could not be written on this machine. The log of the service has the reason.",
    "operation.code.internal": "The log of the service has the reason.",
    "operation.connect.running": "The account is being connected…",
    "operation.connect.done": "The account {name} is connected. Choose its repositories on GitHub now.",
    "operation.connect.failed": "The account was not connected.",
    "operation.code.code_refused": "GitHub did not accept the code. A code is good for one hour and for one use. Add the account again.",
    "operation.code.app_connected": "This account is connected already.",
    "ask.back": "Go back",
    "field.empty": "Fill in this field.",
    "field.address": "Enter the full address, for example https://example.com.",
    "field.short": "Enter at least {count} characters.",
    "field.wrong": "This value cannot be used.",
    "log.times": "Show times",
    "log.empty": "This step has no log.",
    "log.waiting": "Waiting for output…",
    "log.more": "Show more lines",
    "log.summary": "Summary",
    "time.h": "h",
    "time.m": "m",
    "time.s": "s",
    "time.ms": "ms",
  },
  tr: {
    "settings.group.access": "Giriş",
    "login.sso": "SSO ile giriş yap",
    "login.sso.tab": "Girişi yeni sekmede tamamlayın. Bu sayfa ardından kaldığınız yerden devam eder.",
    "login.or": "veya",
    "access.word": "Bu sayfanın şu anki şifresi",
    "access.confirm": "Bu değişikliği onaylamak için SSO ile yeniden giriş yapın. Ardından bu sayfaya dönersiniz.",
    "access.confirm.go": "Yeniden giriş yap",
    "access.change": "Değiştir",
    "access.close": "Kapat",
    "access.password": "Kullanıcı adı ve şifre",
    "access.password.none": "Şifreyle kimse giriş yapamaz.",
    "access.password.new": "Yeni şifre, en az {count} karakter",
    "access.password.save": "Şifreyi değiştir",
    "access.mcp": "Yapay zekâ istemcileri için token (MCP)",
    "access.mcp.on": "Token'ı olan yapay zekâ istemcileri bu sunucuyu kullanabilir.",
    "access.mcp.off": "Hiçbir yapay zekâ istemcisi bu sunucuyu kullanamaz.",
    "access.mcp.make": "Yeni token oluştur",
    "access.mcp.replaces": "Şu anda kullanılan token hemen geçersiz olur.",
    "access.mcp.address": "Yapay zekâ istemcisine yazılacak adres:",
    "access.mcp.token": "Yeni token:",
    "access.mcp.once": "Token'ı şimdi kopyalayın. Bir daha gösterilmez.",
    "access.mcp.remove": "Token'ı kaldır",
    "access.mcp.remove.about": "Yapay zekâ istemcileri bu sunucuyu artık kullanamaz.",
    "access.sso.title": "SSO ile giriş",
    "access.sso.on": "Açık, sağlayıcı: {issuer}",
    "access.sso.off": "Kişiler kurumlarının hesabıyla giriş yapar. Google, Microsoft Entra ID, Okta ve Keycloak gibi bütün OpenID Connect sağlayıcılarıyla çalışır.",
    "access.sso.no_url": "Önce Ayarlar'da, Adresler bölümünde bu sayfanın genel adresini yazın. Adres https ile başlamalıdır.",
    "access.sso.broken": "Kayıtlı SSO ayarları okunamıyor, bu yüzden SSO ile kimse giriş yapamaz. Nedeni servis log'unda yazar.",
    "access.sso.set_up": "SSO'yu ayarla",
    "access.sso.save": "SSO ayarlarını kaydet",
    "access.sso.redirect": "Sağlayıcıya yazılacak redirect URI",
    "access.sso.logout_notice": "Sağlayıcıya yazılacak back-channel logout URL (isteğe bağlı)",
    "access.sso.issuer": "Sağlayıcının adresi (issuer)",
    "access.sso.client_id": "Client ID",
    "access.sso.client_secret": "Client secret",
    "access.sso.kept": "Kayıtlı olan kalsın diye boş bırakın",
    "access.sso.allowed": "Kimler girebilir: her satıra bir e-posta adresi veya domain",
    "access.sso.remove": "SSO'yu kapat",
    "access.sso.remove.about": "SSO ile giriş yapmış herkesin oturumu hemen kapanır. Sağlayıcının ayarları silinir.",
    "sso.not_allowed": "Hesabınızın bu sayfayı açma izni yok. Yöneticiden e-posta adresinizi eklemesini isteyin.",
    "sso.no_email": "Sağlayıcı e-posta adresinizi doğrulamadı, bu yüzden giriş yapılmadı.",
    "sso.cancelled": "Giriş, sağlayıcının sayfasında iptal edildi.",
    "sso.expired": "Giriş çok uzun sürdü veya başka bir pencereden geldi. Yeniden deneyin.",
    "sso.failed": "SSO ile giriş yapılamadı. Nedeni servis log'unda yazar.",
    "error.sso_off": "SSO açık değil veya bu sayfa genel adresinden açılmadı.",
    "error.no_web_url": "SSO için bu sayfanın genel adresi gerekir. Adresi Ayarlar'da, Adresler bölümünde yazın.",
    "error.short_password": "Yeni şifre çok kısa.",
    "error.not_confirmed": "Onayın süresi doldu. Bu pencereyi kapatıp yeniden başlayın.",
    "error.sso_provider": "Sağlayıcı kullanılamıyor. Adresini denetleyin; nedeni servis log'unda yazar.",
    "update.about.far": "{version} sürümü yayınlandı. Yükleme bitince sunucu yeni iş almaz, çalışan işlerin bitmesini bekler ve ardından yeni sürümle yeniden başlar.",
    "restart.about.far": "Sunucu yeni iş almaz, çalışan işlerin bitmesini bekler ve ardından yeniden başlar.",
    "servers.show": "Sunucular sayfasını aç",
    "menu.servers": "Sunucular",
    "servers.one": "Sunucu",
    "servers.missing": "Cevap vermeyen sunucular: {names}. Bunların işleri ve kayıtları gösterilmiyor.",
    "servers.count": "{count} sunucu",
    "servers.seen": "Son bağlantı",
    "servers.offline": "Bu sunucu bağlı değil. İşleri bu sayfa olmadan da sürer.",
    "servers.jobs": "Çalışan iş: {count}",
    "servers.away": "Bağlı değil, son görülme {ago}",
    "servers.never": "Henüz hiç bağlanmadı",
    "servers.new": "{version} sürümü var",
    "servers.add": "Sunucu ekle",
    "servers.more": "Diğer sunucular",
    "servers.more.about": "OpenRunner kurulu diğer bilgisayarlarınızı bu sayfadan yönetin. Bu sunucunun GitHub hesaplarındaki repoları onlar da alır.",
    "servers.center": "Merkez",
    "servers.joined": "Bu sunucu {name} adıyla {url} merkezine bağlı.",
    "servers.joined_offline": "Bu sunucu {name} adıyla {url} merkezine ait, ancak şu an bağlı değil.",
    "servers.broken": "Merkez kullanılamıyor: {reason}",
    "servers.rule": "Repolar",
    "servers.rule.about": "Bu sunucunun GitHub hesaplarından hangi repoları alacağı.",
    "servers.rule.all": "Bütün repolar",
    "servers.rule.private": "Yalnızca private repolar",
    "servers.rule.account": "Yalnızca {account} hesabının repoları",
    "servers.rule.saved": "Kural kaydedildi. Kayıtlar bir dakika içinde değişir.",
    "servers.remove": "Sunucuyu çıkar",
    "servers.remove.title": "Çıkarma",
    "servers.remove.about": "{name} bu sayfadan çıkar. Buradan aldığı kayıtları, çalışan işleri bitince kapatır. Program o sunucuda kurulu kalır.",
    "servers.remove.question": "{name} sunucusu çıkarılsın mı?",
    "servers.update": "Hepsini güncelle",
    "servers.update.question": "Şu sunucular güncellensin mi: {names}? Her biri, çalışan işleri bitince yeniden başlar.",
    "servers.code.make": "Kod oluştur",
    "servers.code.command": "Diğer sunucuda bu komutu çalıştırın. Linux'ta başına sudo -u openrunner yazın.",
    "servers.code.code": "Komut şu kodu sorar:",
    "servers.code.about": "Kod tek bir sunucu için ve 10 dakika geçerlidir.",
    "servers.code.no_url": "Diğer sunucular bu sayfaya henüz ulaşamaz. Önce Ayarlar'da, Adresler bölümünde bu sayfanın https adresini yazın, sonra yeniden başlayın.",
    "jobs.server": "Sunucu",
    "jobs.server.all": "Bütün sunucular",
    "jobs.older_of_server": "Daha eski işler için bir sunucu seçin.",
    "add.place": "Eklenecek sunucu",
    "settings.only_there": "Environment variable'lar yalnızca o sunucunun kendi sayfasından değiştirilebilir.",
    "error.wrong_password": "Şifre yanlış.",
    "error.unknown_server": "Bu sunucu artık burada yok.",
    "error.server_offline": "Bu sunucu şu an bağlı değil.",
    "error.server_timeout": "Bu sunucu zamanında cevap vermedi.",
    "error.server_too_old": "Bu sunucunun sürümü eski, bu yüzden bunu yapamıyor. Önce onu güncelleyin.",
    "error.bad_server": "Bu sunucunun cevabı kullanılamıyor.",
    "error.is_member": "Bu sunucu bir merkeze ait olduğu için başka sunucu ekleyemez.",
    "error.local_only": "Bu yalnızca o sunucunun kendi sayfasından değiştirilebilir.",
    "menu.now": "Şu an",
    "menu.jobs": "İşler",
    "now.none": "Çalışan iş yok",
    "now.one": "1 iş çalışıyor",
    "now.many": "{count} iş çalışıyor",
    "now.last": "{name}, {ago}",
    "now.look": "Bakılması gerekenler",
    "now.ended": "Son bitenler",
    "now.stopped_at": "{step} adımında durdu",
    "now.all_running": "Çalışan bütün işler",
    "now.start": "Repo bağla",
    "steps.before": "Önceki {count} adım",
    "steps.after": "{count} adım daha",
    "search.label": "Kayıt, repo veya ayar ara",
    "search.none": "Sonuç bulunamadı.",
    "search.registration": "Kayıt",
    "search.jobs": "İşler",
    "search.setting": "Ayar",
    "registrations.search": "Ad veya adres ara",
    "registrations.show.all": "Hepsi ({count})",
    "registrations.show.busy": "İş çalıştıran ({count})",
    "registrations.show.problems": "Sorunlu ({count})",
    "registrations.no_match": "Aramaya uyan kayıt yok.",
    "registrations.more": "Daha fazla göster ({count})",
    "registration.open": "Adresi aç",
    "registration.settings": "Ayarlar",
    "registration.all_jobs": "Bu kaydın bütün işleri",
    "registration.remove": "Kaydı sil",
    "settings.name.execution_mode": "İşlerin çalıştığı yer",
    "settings.name.default_image": "Varsayılan container image'ı",
    "settings.name.max_concurrent_jobs": "Aynı anda çalışan iş sayısı",
    "settings.name.min_free_disk": "Diskte kalması gereken boş alan",
    "settings.name.fork_pull_requests": "Fork'lardan gelen pull request'ler",
    "settings.name.keep_workspace": "İşler arasında dosyaları sakla",
    "settings.name.keep_workspace_fork_pull_requests": "Dosyaları fork işlerinde de sakla",
    "settings.name.cache_server": "Cache sunucusu",
    "settings.name.cache_server_max_size": "Cache sunucusunun boyut sınırı",
    "settings.name.cache_max_size": "Action ve tool'ların boyut sınırı",
    "settings.name.history_max_days": "İş geçmişinin gün sayısı",
    "settings.name.history_max_size": "İş geçmişinin boyut sınırı",
    "settings.name.github_app_sync": "GitHub'daki repo seçimini izle",
    "settings.name.label": "Yeni kayıtların label'ı",
    "settings.name.reported_version": "GitHub'a bildirilen sürüm",
    "settings.name.auto_update": "Otomatik güncelleme",
    "settings.name.update_url": "Güncelleme adresi",
    "settings.name.web_listen": "Bu sayfanın sunucudaki adresi",
    "settings.name.web_url": "Bu sayfanın dış adresi",
    "settings.name.metrics_listen": "Metriklerin adresi",
    "settings.name.log_level": "Servis log'unun ayrıntısı",
    "settings.name.log_format": "Servis log'unun biçimi",
    "settings.name.data_dir": "Veri dizini",
    "settings.name.bin_link": "Program link'i",
    "settings.name.cpus": "İşlemci sınırı",
    "settings.name.memory": "Bellek sınırı",
    "settings.name.extra_env": "Environment variable'lar",
    "menu.registrations": "Kayıtlar",
    "menu.settings": "Ayarlar",
    "menu.system": "Sistem",
    "menu.label": "Ana menü",
    "menu.docs": "Belgeler",
    "menu.docs.address": "https://openrunner.keremgok.tr/tr/web-interface/",
    "login.title": "OpenRunner'a giriş yap",
    "login.user": "Kullanıcı adı",
    "login.password": "Şifre",
    "login.submit": "Giriş yap",
    "login.busy": "Giriş yapılıyor…",
    "login.cookie":
      "Tarayıcınız oturumu saklamadı. Safari, HTTPS olmayan adreslerde böyle davranır. Chrome veya Firefox kullanın ya da HTTPS adresini açın.",
    "logout": "Çıkış yap",
    "language.use": "Türkçeye geç",
    "theme.change": "Temayı değiştir",
    "error.offline": "Sunucuya ulaşılamıyor.",
    "error.wrong_login": "Kullanıcı adı veya şifre yanlış.",
    "error.timeout": "Sunucu zamanında cevap vermedi.",
    "error.not_found": "Bu sayfa bulunamadı.",
    "error.not_running": "Bu iş artık çalışmıyor.",
    "error.no_restart": "Servis kendini yeniden başlatamaz.",
    "error.cannot_start":
      "İşlem yapılmadı, çünkü servis config dosyasıyla yeniden başlayamaz. Nedeni servisin log'unda yazar.",
    "error.no_new_version": "Artık bilinen yeni bir sürüm yok.",
    "error.cannot_install":
      "Servis yeni sürümü kendisi yükleyemez. Sunucuda openrunner update komutunu çalıştırın.",
    "error.bad_request": "Sunucu isteği anlamadı. Sayfayı yenileyin.",
    "error.broken_file":
      "Config dosyasında hata olduğu için ayarlar gösterilemiyor. Nedeni servisin log'unda yazar.",
    "error.cannot_serve":
      "Hiçbir değişiklik kaydedilmedi, çünkü servis bu değişiklikle başlayamaz. Nedeni servisin log'unda yazar.",
    "error.file_changed":
      "Hiçbir değişiklik kaydedilmedi, çünkü config dosyası bu arada değişti. Ayarları yeniden yükleyin. Yükleyince yazdıklarınız silinir.",
    "error.invalid_setting": "Hiçbir değişiklik kaydedilmedi, çünkü bir değer kullanılamaz.",
    "error.locked":
      "Hiçbir değişiklik kaydedilmedi, çünkü bu değeri bir environment variable belirliyor.",
    "error.read_only":
      "Ayarlar buradan değiştirilemez, çünkü servis config dosyasına yazamıyor.",
    "error.too_large": "Hiçbir değişiklik kaydedilmedi, çünkü değişiklik çok büyük.",
    "error.operation_runs": "Başka bir işlem sürüyor. Bu işlem bitince yeniden deneyin.",
    "error.restarting": "Servis yeniden başlatılmayı beklediği için işlem başlatılmadı.",
    "error.unknown_registration": "Bu kayıt artık bu makinede yok.",
    "error.one_token": "Token girmeniz gerekir.",
    "error.long_label": "Bir label en çok 256 karakter olabilir.",
    "error.app_connected": "Bu hesap zaten bağlı.",
    "error.wrong_state": "GitHub'ın cevabı, bu sunucunun son bir saatte başlattığı bir bağlantıya ait değil. GitHub hesabınızda Settings > Developer settings > GitHub Apps altında yeni App görünüyorsa onu oradan silin. Ardından hesabı yeniden ekleyin.",
    "error.setting": "Ayar: {setting}.",
    "error.wrong_origin":
      "Sunucu bu adresi kabul etmiyor. Sayfayı, web_url ayarındaki https:// adresinden açın.",
    "error.other": "Sunucuda bir hata oluştu ({code}). Ayrıntılar servisin log'unda yazar.",
    "status.machine": "Makine",
    "status.version": "Sürüm",
    "status.system": "Sistem",
    "status.started": "Çalışmaya başladı",
    "status.none": "Hiç kayıt yok, bu yüzden burada henüz iş çalışmaz.",
    "status.connected": "Bütün kayıtlar bağlı.",
    "status.problems": "Sorunlu kayıt sayısı: {count} (toplam {total})",
    "status.recent": "Son işler",
    "status.all": "Bütün işler",
    "status.idle": "Boşta",
    "hold.jobs":
      "Yeni iş alınmıyor. Bu sunucuda aynı anda en çok {limit} iş çalışabilir ve bu sınır dolu. Sonraki işler GitHub, Gitea veya Forgejo kuyruğunda bekler.",
    "hold.disk":
      "Yeni iş alınmıyor. {path} dizininin diskinde {free} boş alan var, en az {min} gerekiyor. Sonraki işler GitHub, Gitea veya Forgejo kuyruğunda bekler.",
    "hold.unknown_disk":
      "Yeni iş alınmıyor. {path} dizininin diskindeki boş alan okunamadı ({error}). Sonraki işler GitHub, Gitea veya Forgejo kuyruğunda bekler.",
    "status.job": "İş çalıştırıyor",
    "link.starting": "Başlıyor, servis önce temizlik yapıyor",
    "link.connected": "Bağlı",
    "link.waiting": "Bekliyor, yeni iş alınmıyor. GitHub'da, Gitea'da veya Forgejo'da Offline görünebilir.",
    "link.disconnected": "Bağlı değil",
    "link.reconnecting": "Yeniden bağlanıyor",
    "link.ended": "Sona erdi",
    "link.failed": "Hata verdi, dakikada bir yeniden denenir",
    "jobs.none": "Henüz hiç iş çalışmadı.",
    "jobs.no_match": "Filtreye uyan iş yok.",
    "jobs.show_all": "Bütün işleri göster",
    "jobs.state": "Durum",
    "jobs.state.all": "Bütün durumlar",
    "jobs.repository": "Repository",
    "jobs.repository.all": "Bütün repolar",
    "jobs.registration": "Kayıt",
    "jobs.registration.all": "Bütün kayıtlar",
    "loading": "Yükleniyor…",
    "log.first_error": "İlk hataya git",
    "jobs.pages": "Sayfalar",
    "jobs.page": "Sayfa {page} / {pages}",
    "jobs.newer": "Daha yeni",
    "jobs.older": "Daha eski",
    "job.missing": "Bu iş geçmişte yok. Eski işler silinir.",
    "job.unreadable": "Bu işin kaydı okunamıyor.",
    "job.open": "{server}'da aç",
    "job.cancel": "İşi iptal et",
    "job.cancel.question": "Bu iş iptal edilsin mi?",
    "job.cancelling": "İptal ediliyor…",
    "job.steps": "Adımlar",
    "job.errors": "İşin hataları",
    "job.registration": "Kayıt",
    "job.workflow": "Workflow",
    "job.event": "Event",
    "job.ref": "Branch veya tag",
    "job.commit": "Commit",
    "job.started": "Başlangıç",
    "job.attempt": "Deneme",
    "state.running": "Çalışıyor",
    "state.success": "Başarılı",
    "state.failure": "Başarısız",
    "state.cancelled": "İptal edildi",
    "state.skipped": "Atlandı",
    "state.abandoned": "GitHub bağlantısı koptu",
    "state.cut": "Yarıda kesildi",
    "state.unreadable": "Okunamıyor",
    "state.pending": "Bekliyor",
    "restart": "Yeniden başlat",
    "restart.title": "Servisi yeniden başlat",
    "restart.about":
      "Servis yeni iş almaz, çalışan işlerin bitmesini bekler ve ardından yeniden başlar. Bundan sonra tekrar giriş yapmanız gerekir.",
    "restart.question":
      "Servis yeniden başlatılsın mı? Bekleme başladıktan sonra yeniden başlatma durdurulamaz.",
    "restart.busy": "Servis şu kayıtların işlerini süre sınırı olmadan bekler: {names}.",
    "restart.waiting":
      "Çalışan iş kalmayınca servis yeniden başlatılacak. Servis o zamana kadar yeni iş almaz.",
    "restart.impossible":
      "Servis kurulu link üzerinden başlatılmadığı için kendini yeniden başlatamaz. Servisi sunucuda yeniden başlatın.",
    "update": "Güncellemeyi yükle",
    "update.title": "Güncelleme",
    "update.available": "{version} sürümü yayınlandı.",
    "update.available.for": "{version} sürümü şu sunuculara kurulabilir: {names}.",
    "update.open": "Sistem sayfasını aç",
    "update.none": "Bilinen yeni bir sürüm yok. Servis günde bir kez yeni sürüm olup olmadığına bakar.",
    "update.about":
      "{version} sürümü yayınlandı. Yükleme bitince servis yeni iş almaz, çalışan işlerin bitmesini bekler ve ardından yeni sürümle yeniden başlar. Bundan sonra tekrar giriş yapmanız gerekir.",
    "update.impossible":
      "{version} sürümü yayınlandı, ancak bu servis onu kendisi yükleyemez. Sunucuda openrunner update komutunu çalıştırın. Linux'ta yeni install.sh sunucuda bir kez çalıştırılırsa sonraki sürümler bu sayfadan yüklenebilir.",
    "update.question":
      "{version} sürümü yüklensin mi? Servis bu sürümle yeniden başlatılır. Yükleme bittikten sonra yeniden başlatma durdurulamaz.",
    "settings.group.jobs": "İşler",
    "settings.group.storage": "Cache'ler ve iş geçmişi",
    "settings.group.github": "GitHub",
    "settings.group.updates": "Güncellemeler",
    "settings.group.network": "Adresler",
    "settings.group.log": "Servis log'u",
    "settings.group.files": "Sunucudaki dosyalar",
    "settings.group.other": "Diğer ayarlar",
    "settings.running_jobs": "Çalışan işler, başladıkları andaki ayarlarla devam eder.",
    "settings.restart": "Şu ayarlar servis yeniden başlatılınca uygulanır: {names}.",
    "settings.after_restart": "Servis yeniden başlatılınca uygulanır.",
    "settings.next_command": "Sonraki komutta uygulanır.",
    "settings.default": "Genel ayarla aynı",
    "settings.on": "Açık",
    "settings.off": "Kapalı",
    "settings.no_limit": "Sınır yok",
    "settings.extra_env":
      "Bu kaydın işlerine verilen environment variable'lar. Her satıra bir AD=değer yazılır. Container içindeki adımlar bunları almaz. Bu sayfayı açabilen herkes değerleri görür.",
    "settings.locked":
      "Bu değeri bir environment variable belirliyor. Bu yüzden değer buradan değiştirilemez.",
    "settings.save": "Değişiklikleri kaydet",
    "settings.saved": "Değişiklikler kaydedildi.",
    "settings.same": "Kaydedilecek değişiklik yok.",
    "settings.reload": "Ayarları yeniden yükle",
    "settings.leave": "Sayfadan çık",
    "settings.ask.leave": "Kaydedilmemiş değişiklikler var. Sayfadan çıkarsanız silinirler.",
    "settings.ask.web_url":
      "Bu sayfanın dış adresi değiştirilsin mi? Sayfa bundan sonra yalnızca yeni adresten ve sunucunun kendi adresinden (127.0.0.1) açılır.",
    "settings.ask.web_listen":
      "Web arayüzü kapatılsın mı? Servis yeniden başlatılınca bu sayfa artık açılmaz. Arayüz ancak sunucudaki config dosyası düzenlenerek yeniden açılabilir.",
    "settings.about.default_image":
      "Container içinde çalışan ve kendi image'ını belirtmeyen işlerin image'ı.",
    "settings.about.execution_mode":
      "host: bu makine. container: Docker container'ı. auto: işin istediği yer.",
    "settings.about.fork_pull_requests":
      "Fork'lardan gelen pull request'lerin işlerini çalıştırır. Kapalıyken bu işler reddedilir.",
    "settings.about.keep_workspace":
      "Bu makinede çalışan iş, önceki işin dosyalarını bulur ve checkout hızlanır. Kapalıyken her iş boş bir klasörle başlar.",
    "settings.about.keep_workspace_fork_pull_requests":
      "İşler arasında dosyalar saklanırken fork'lardan gelen pull request'lerin işlerini de kapsar. Bu durumda fork'un dosyaları sonraki işe kalır.",
    "settings.about.cache_max_size":
      "Önce en uzun süredir kullanılmayanlar silinir. Örnek: 10GB.",
    "settings.about.cache_server":
      "actions/cache, setup-node, Docker build ve benzeri araçların cache'leri bu sunucuda saklanır. Kapalıyken GitHub işleri GitHub'daki cache'i kullanır, Gitea ve Forgejo işlerinin cache'i olmaz. Ayar değişince ilk işler cache bulamaz.",
    "settings.unset.cache_server": "Yalnızca Gitea ve Forgejo'da açık (varsayılan)",
    "settings.about.cache_server_max_size":
      "Bütün repolar için toplam sınır. Önce en uzun süredir kullanılmayan cache'ler silinir. Örnek: 20GB.",
    "settings.about.history_max_days": "Bu gün sayısından eski işler geçmişten silinir.",
    "settings.about.history_max_size":
      "Önce en eski işler silinir. Örnek: 5GB.",
    "settings.about.max_concurrent_jobs":
      "Bu sunucuda aynı anda en fazla kaç işin çalışacağı. Bütün kayıtların işleri birlikte sayılır, diğer işler GitHub'da, Gitea'da veya Forgejo'da sırada bekler. 0: sınır yok.",
    "settings.about.min_free_disk":
      "Bir diskteki boş alan bu değerin altına inince yeni iş alınmaz. Çalışan işler devam eder. Örnek: 10GB. 0: kapalı.",
    "settings.about.log_level":
      "Servisin log'una yazılan satırların miktarı. error en az, trace en çok satırı yazar.",
    "settings.about.log_format":
      "Servis log'unun biçimi. text düz metin yazar, json her satırı log toplayıcılar için bir JSON nesnesi olarak yazar.",
    "settings.about.web_url":
      "Bu sayfanın reverse proxy arkasındaki https adresi. Boşsa sayfa yalnızca sunucunun kendi adresinden açılır.",
    "settings.about.data_dir":
      "Kayıtların, çalışma dizinlerinin ve cache'lerin bulunduğu dizin. Değişiklik, eski dizini taşımaz.",
    "settings.about.bin_link": "Kurulu sürümü gösteren link. Güncelleme bu link'i değiştirir.",
    "settings.about.metrics_listen":
      "Prometheus metriklerinin adresi. Örnek: 127.0.0.1:9090. Boşsa kapalıdır.",
    "settings.about.web_listen":
      "Bu sayfanın sunucudaki adresi. Örnek: 127.0.0.1:8090. Boşsa web arayüzü kapalıdır.",
    "settings.about.reported_version": "GitHub'a bildirilen sürüm.",
    "settings.about.label": "Yeni kayıtlara eklenen label.",
    "settings.about.auto_update":
      "Yeni sürümü size sormadan otomatik yükler. Servis günde bir kez yeni sürüm olup olmadığına bakar ve çalışan işler bitince yeni sürümle yeniden başlar.",
    "settings.about.github_app_sync": "Bağlı hesaplarda GitHub'da seçtiğiniz her repoya bir kayıt ekler. Bir repoyu seçimden çıkardığınızda o reponun kaydını bu sunucudan kaldırır. Kendi eklediğiniz kayıtlara dokunmaz.",
    "settings.about.update_url": "Yeni sürümlerin bulunduğu adres.",
    "registrations.none": "Henüz hiç kayıt yok.",
    "registrations.add": "Kayıt ekle",
    "registrations.remove": "Sil",
    "registrations.options": "Diğer seçenekler",
    "menu.accounts": "Hesaplar",
    "accounts.add": "Hesap ekle",
    "accounts.about": "GitHub sizden bu sunucu için bir App oluşturmanızı, ardından repoları seçmenizi ister.",
    "accounts.own": "GitHub hesabım",
    "accounts.organization": "Bir organization",
    "accounts.organization.name": "Organization adı",
    "accounts.go": "GitHub'da devam et",
    "accounts.none": "Bağlı GitHub hesabı yok. Bir hesap bağlayın. GitHub'da seçtiğiniz repoların kayıtları kendiliğinden eklenir.",
    "accounts.unknown": "Bilinmeyen hesap",
    "accounts.choose": "Repoları seç",
    "accounts.repositories": "{count} repo",
    "accounts.read": "Son okuma: {at}",
    "accounts.unread": "Repoları henüz okunmadı",
    "accounts.nowhere": "Bir adım kaldı: repoları seçin.",
    "accounts.failed": "Repoları okunamadı: {reason}",
    "accounts.broken": "Sunucu, App'in dosyasını kullanamıyor: {reason}",
    "accounts.member": "Bu sunucunun repolarını {url} merkezi seçer.",
    "accounts.remove": "Çıkar",
    "accounts.remove.question": "{name} hesabı çıkarılsın mı? Sunucunun bu hesap için eklediği kayıtlar, çalışan işleri bitince kapanır. Kendi eklediğiniz kayıtlar kalır.",
    "accounts.removed": "{name} hesabı çıkarıldı. App'i GitHub'da duruyor.",
    "accounts.removed.link": "GitHub'da sil",
    "registrations.connect": "GitHub hesabı bağla",
    "error.too_many_accounts": "Bu sunucuya 50 hesap bağlı, daha fazlası eklenemez.",
    "error.unknown_account": "Bu hesap artık bağlı değil.",
    "error.invalid_organization": "Organization adında yalnızca harf, rakam ve tire olabilir.",
    "operation.code.too_many_accounts": "Bu sunucuya 50 hesap bağlı, daha fazlası eklenemez.",
    "app.waiting": "GitHub'ın cevabı, süren işlem bitene kadar bekliyor.",
    "app.left":
      "GitHub hesabınızda Settings > Developer settings > GitHub Apps altında yeni App görünüyorsa, yeniden başlamadan önce onu oradan silin.",
    "token": "Token",
    "token.kind": "Token türü",
    "token.registration": "Registration token",
    "token.runner": "Runner token",
    "token.removal": "Removal token",
    "token.pat": "Personal access token (PAT)",
    "add.server": "Git sunucusu",
    "add.url": "Adres",
    "add.about.url": "Repository, organization veya enterprise adresi.",
    "add.about.url.own":
      "Repository'nin, organization'ın veya bütün sunucunun https adresi.",
    "add.about.token":
      "Registration token, GitHub'da Settings > Actions > Runners > New self-hosted runner sayfasındaki komutta yazar ve 1 saat geçerlidir. Classic PAT için repository'de repo, organization'da admin:org yetkisi gerekir. Token yalnızca bu işlemde kullanılır ve kaydedilmez.",
    "add.name": "Runner adı",
    "add.about.token.gitea":
      "Registration token, Gitea'da Settings > Actions > Runners > Create new Runner altında yazar. PAT için repository'de write:repository, organization'da write:organization, bütün sunucuda write:admin yetkisi gerekir. Token yalnızca bu işlemde kullanılır ve kaydedilmez.",
    "add.about.token.forgejo":
      "Forgejo'da Settings > Actions > Runners > Create new runner ile bir runner oluşturun. UUID'si ve token'ı açılan sayfada yazar. Bu token kaydedilir, çünkü kayıt onunla çalışır. PAT verirseniz runner sizin yerinize oluşturulur ve PAT kaydedilmez. PAT için repository'de write:repository, organization'da write:organization, bütün sunucuda write:admin yetkisi gerekir.",
    "add.uuid": "UUID",
    "add.about.uuid": "Runner'ın Forgejo'da token'ının yanında yazan UUID'si.",
    "add.about.name": "Sunucuda görünen ad. Boşsa bu makinenin adı kullanılır.",
    "add.labels": "Label'lar",
    "add.about.labels": "Eklenecek label'lar. Aralarına virgül koyun. Örnek: gpu,large.",
    "add.about.labels.own":
      "Her label'ın işlerinin çalıştığı yer. Aralarına virgül koyun. Örnek: linux:host,ubuntu-latest:docker://node:24. Boşsa ubuntu label'ları container içinde kullanılır.",
    "add.runner_group": "Runner group",
    "add.about.runner_group": "Boşsa varsayılan grup kullanılır.",
    "add.registration": "Kayıt adı",
    "add.about.registration":
      "Kaydın bu makinedeki adı. Boşsa runner adı kullanılır. Harf (a-z), rakam, '-', '_' ve '.' kullanılabilir. Ad '.' ile başlayamaz.",
    "add.work": "Çalışma dizini",
    "add.about.work":
      "Kayda yazılan dizin adı. Boşsa _work kullanılır. İşlerin çalıştığı dizin değişmez.",
    "add.replace": "Aynı adlı runner'ın yerine geç",
    "add.about.replace": "GitHub'da bu adda bir runner varsa yeni kayıt onun yerini alır.",
    "add.about.replace.own":
      "Bu makinede bu adda bir kayıt varsa yeni kayıt onun yerini alır. Eski runner'ın {server} üzerinden de silinmesi için PAT gerekir.",
    "add.no_default_labels": "Varsayılan label'lar eklenmesin",
    "add.about.no_default_labels":
      "Runner yalnızca yazdığınız label'ları alır. Bu yüzden en az bir label yazmanız gerekir.",
    "add.ephemeral": "Tek iş çalıştır",
    "add.about.ephemeral": "Kayıt tek bir iş çalıştırır ve ardından silinir.",
    "add.disable_update": "GitHub'a otomatik güncellemenin kapalı olduğunu bildir",
    "add.about.disable_update": "OpenRunner'ın güncellenme biçimi değişmez.",
    "remove.label": "{name} kaydını sil",
    "remove.question": "{name} kaydı silinsin mi?",
    "remove.about": "Kaydın config dosyasındaki kendi ayarları da silinir.",
    "remove.busy": "Bu kayıt şu anda bir iş çalıştırıyor. Bu iş sonuna kadar çalışır.",
    "remove.about.token":
      "Removal token, GitHub'da Settings > Actions > Runners > runner'ın adı > Remove sayfasındaki komutta yazar. 1 saat geçerlidir ve kaydedilmez.",
    "remove.about.token.own":
      "PAT için repository'de write:repository, organization'da write:organization, bütün sunucuda write:admin yetkisi gerekir. PAT kaydedilmez.",
    "remove.local": "Yalnızca bu makinedeki dosyaları sil",
    "remove.about.local":
      "Sunucuya istek gönderilmez, bu yüzden token gerekmez. Runner sunucuda duruyorsa listede kalır.",
    "operation.add.running": "{name} kaydı ekleniyor…",
    "operation.add.done": "{name} kaydı eklendi.",
    "operation.add.failed": "{name} kaydı eklenemedi.",
    "operation.remove.running": "{name} kaydı siliniyor…",
    "operation.remove.done": "{name} kaydı silindi.",
    "operation.remove.failed": "{name} kaydı silinemedi.",
    "operation.update.running": "{name} sürümü yükleniyor…",
    "operation.update.done":
      "{name} sürümü yüklendi. Çalışan iş kalmayınca servis bu sürümle yeniden başlatılacak.",
    "operation.update.failed": "{name} sürümü yüklenemedi. Servis şu anki sürümüyle çalışmayı sürdürüyor.",
    "operation.only_files":
      "Bu kayıt sunucuda artık yoksa yalnızca bu makinedeki dosyaları silmeyi seçin.",
    "operation.on_server":
      "{server} üzerinde {name} adlı runner (id {id}) oluştu. Yeniden denemeden önce onu oradan silin.",
    "operation.on_own_server":
      "Sunucuda {name} adlı runner (id {id}) oluştu. Yeniden denemeden önce onu oradan silin.",
    "operation.code.wrong_url":
      "Adres, https://github.com üzerindeki bir repository, organization veya enterprise adresi değil.",
    "operation.code.wrong_gitea_url":
      "Bu adreste bir Gitea veya Forgejo sunucusu yok veya sunucu başka bir adrese yönlendiriyor. Adres https:// ile başlamalı ve parola içermemeli.",
    "operation.code.gitea_unreachable":
      "Sunucuya ulaşılamadı. https kullanmayan veya kendi sertifikasını kullanan bir sunucu yalnızca bu makinede openrunner configure komutuyla eklenebilir.",
    "operation.code.gitea_failed":
      "Sunucu hata cevabı verdi. Ayrıntılar servisin log'unda yazar.",
    "operation.code.other_server":
      "Bu adresteki sunucu seçtiğiniz türde değil. Diğer türü seçin.",
    "operation.code.no_uuid":
      "Runner token için runner'ın UUID'si de gerekir. Forgejo, runner oluşturulunca ikisini de gösterir.",
    "operation.code.no_runner_token":
      "UUID için runner'ın token'ı da gerekir. Forgejo, runner oluşturulunca ikisini de gösterir.",
    "operation.code.not_ephemeral":
      "Bu runner Forgejo'da birden çok iş için oluşturulmuş. Tek işlik runner için PAT verin veya tek iş seçeneğini kaldırın.",
    "operation.code.wrong_label":
      "Bir label kullanılamıyor. Bu makinede çalışacak işler için ad:host, container içinde çalışacak işler için ad:docker://image yazın. Container yalnızca Linux makinede kullanılabilir.",
    "operation.code.old_stays":
      "Eski runner sunucunun listesinde kaldı. Onu oradan silin. Ayrıntılar servisin log'unda yazar.",
    "operation.code.token_refused":
      "Sunucu token'ı kabul etmedi. Token yanlış, süresi dolmuş veya başka bir adrese ait olabilir. Adres de yanlış olabilir.",
    "operation.code.github_unreachable": "GitHub'a ulaşılamadı.",
    "operation.code.github_failed":
      "GitHub hata cevabı verdi. Ayrıntılar servisin log'unda yazar.",
    "operation.code.no_group": "GitHub'da bu adres için bu adda bir runner group yok.",
    "operation.code.no_labels":
      "En az bir label yazmanız gerekir.",
    "operation.code.wrong_name":
      "Kayıt adında yalnızca harf (a-z), rakam, '-', '_' ve '.' kullanılabilir. Ad '.' ile başlayamaz.",
    "operation.code.name_taken": "Bu makinede bu adda bir kayıt var. Başka bir kayıt adı yazın.",
    "operation.code.leftover":
      "Yarıda kesilen bir işlemden bu adda bir dizin kaldı. Dizinin yolu servisin log'unda yazar. Dizini sunucuda silin.",
    "operation.code.taken_on_github":
      "GitHub'da bu adda bir runner var. Başka bir runner adı yazın veya onun yerine geçmeyi seçin.",
    "operation.code.not_saved": "Kayıt bu makineye kaydedilemedi.",
    "operation.code.broken_registration":
      "Kaydın dosyaları sunucuya istek göndermek için kullanılamıyor. Yalnızca bu makinedeki dosyaları silmeyi seçin.",
    "operation.code.files_left":
      "Kaydın bütün dosyaları silinemedi. Ayrıntılar servisin log'unda yazar.",
    "operation.code.settings_kept":
      "Kaydın ayarları config dosyasında kaldı, çünkü servis bu dosyayı değiştiremedi. Nedeni servisin log'unda yazar.",
    "operation.code.release_unreachable": "Yeni sürümlerin bulunduğu adrese ulaşılamadı.",
    "operation.code.release_refused":
      "Yeni sürümlerin bulunduğu adres şu anda isteği kabul etmedi. Daha sonra yeniden deneyin.",
    "operation.code.bad_release": "Bu sürüm kullanılamıyor. Nedeni servisin log'unda yazar.",
    "operation.code.not_trusted":
      "İndirilen dosya imzalı dosyayla aynı olmadığı için kullanılmadı. Ayrıntılar servisin log'unda yazar.",
    "operation.code.not_installed":
      "Dosyalar bu makineye yazılamadı. Nedeni servisin log'unda yazar.",
    "operation.code.internal": "Nedeni servisin log'unda yazar.",
    "operation.connect.running": "Hesap bağlanıyor…",
    "operation.connect.done": "{name} hesabı bağlandı. Şimdi repolarını GitHub'da seçin.",
    "operation.connect.failed": "Hesap bağlanamadı.",
    "operation.code.code_refused": "GitHub kodu kabul etmedi. Bir kod bir saat geçerlidir ve bir kez kullanılır. Hesabı yeniden ekleyin.",
    "operation.code.app_connected": "Bu hesap zaten bağlı.",
    "ask.back": "Vazgeç",
    "field.empty": "Bu alanı doldurun.",
    "field.address": "Adresin tamamını yazın, örneğin https://example.com.",
    "field.short": "En az {count} karakter yazın.",
    "field.wrong": "Bu değer kullanılamaz.",
    "log.times": "Saatleri göster",
    "log.empty": "Bu adımın log'u yok.",
    "log.waiting": "Çıktı bekleniyor…",
    "log.more": "Daha fazla satır göster",
    "log.summary": "Özet",
    "time.h": "sa",
    "time.m": "dk",
    "time.s": "sn",
    "time.ms": "ms",
  },
};

export function language() {
  return document.documentElement.lang === "tr" ? "tr" : "en";
}

/** The text `key`; each `{name}` in it becomes the value of that name. */
export function t(key, values = {}) {
  const text = TEXTS[language()][key];
  return Object.entries(values).reduce(
    (filled, [name, value]) => filled.replace(`{${name}}`, () => String(value)),
    text,
  );
}

/** What the setting `key` is called; its key when it has no name. */
export function settingName(key) {
  return t(`settings.name.${key}`) ?? key;
}

/** The text for the failure `code` of a call, which may be about `setting`. */
export function errorText(code, setting) {
  const key = `error.${code}`;
  const text = key in TEXTS.en ? t(key) : t("error.other", { code });
  return setting ? `${text} ${t("error.setting", { setting })}` : text;
}

/** The local date and time of `text`; a text that is no time stays as it is. */
export function dateTime(text) {
  const time = new Date(text);
  const format = new Intl.DateTimeFormat(language(), { dateStyle: "medium", timeStyle: "medium" });
  return Number.isNaN(time.getTime()) ? text : format.format(time);
}

/**
 * How long ago `text` was, for less than a day, and the local date and time
 * without seconds before that. A text that is no time stays as it is.
 */
export function ago(text, now = Date.now()) {
  const time = new Date(text).getTime();
  if (Number.isNaN(time)) {
    return text;
  }
  const minutes = Math.round((time - now) / 60000);
  if (Math.abs(minutes) >= 24 * 60) {
    const format = { dateStyle: "medium", timeStyle: "short" };
    return new Intl.DateTimeFormat(language(), format).format(time);
  }
  const relative = new Intl.RelativeTimeFormat(language(), { numeric: "auto" });
  return Math.abs(minutes) < 60
    ? relative.format(minutes, "minute")
    : relative.format(Math.round(minutes / 60), "hour");
}

/** The time of day of `text` in the time zone of the browser. */
export function clock(text) {
  const time = new Date(text);
  return Number.isNaN(time.getTime()) ? text : time.toTimeString().slice(0, 8);
}

/** A count of a unit of time, such as `7ms`. */
function amount(count, unit) {
  return `${count}${language() === "tr" ? " " : ""}${t(unit)}`;
}

/** A time that can be shorter than a second. */
export function elapsed(milliseconds) {
  return milliseconds < 1000 ? amount(milliseconds, "time.ms") : duration(0, milliseconds);
}

/** The whole seconds from `start` to `end`, as hours, minutes and seconds. */
export function duration(start, end) {
  const seconds = Math.max(0, Math.round((new Date(end) - new Date(start)) / 1000));
  const parts = [
    [Math.floor(seconds / 3600), "time.h"],
    [Math.floor(seconds / 60) % 60, "time.m"],
    [seconds % 60, "time.s"],
  ];
  const first = parts.findIndex(([count]) => count > 0);
  const shown = first < 0 ? parts.slice(-1) : parts.slice(first);
  return shown.map(([count, unit]) => amount(count, unit)).join(" ");
}
