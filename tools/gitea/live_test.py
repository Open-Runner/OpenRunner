"""Runs jobs of real Gitea and Forgejo servers with OpenRunner and checks what they show.

Usage: live_test.py OPENRUNNER_BINARY [SERVER ...]

A server is a kind with a version, such as gitea-1.27.0. It needs Linux, Docker,
openssl and the network. Without a server it takes every one in SHA256SUMS,
and it runs no server whose checksum differs. All
files are in a new temporary directory, and both programs end with the test.
"""

from __future__ import annotations

import base64
import contextlib
import hashlib
import json
import os
import pathlib
import platform
import secrets
import shutil
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.request
from collections.abc import Callable, Iterator
from typing import Any

SUMS = pathlib.Path(__file__).with_name("SHA256SUMS")
MACHINES = {"x86_64": "amd64", "aarch64": "arm64"}
PORT = 3300
ROOT = f"https://localhost:{PORT}"
JOBS_LIMIT = 300
DOWNLOAD_TRIES = 5

CHECKOUT = "actions/checkout@v7.0.1"
# The words in capitals are for `workflow_of`.
WORKFLOW = f"""on: push
jobs:
  first:
    runs-on: live
    outputs:
      word: ${{{{ steps.one.outputs.word }}}}
    steps:
      - uses: {CHECKOUT}
      - run: test -f DIRECTORY/workflows/main.yml
      - run: ONLY_HERE
      - id: one
        run: echo "word=hello" >> "$GITHUB_OUTPUT"
      - run: echo "secret is ${{{{ secrets.PROBE }}}}"
      - run: echo kept > kept.txt
      - uses: UPLOAD
        with:
          name: kept
          path: kept.txt
      - uses: actions/cache/save@v6
        with:
          path: kept.txt
          key: kept
  second:
    runs-on: live
    needs: first
    steps:
      - uses: DOWNLOAD
        with:
          name: kept
      - run: echo "artifact $(cat kept.txt) output ${{{{ needs.first.outputs.word }}}}" && rm kept.txt
      - uses: actions/cache/restore@v6
        with:
          path: kept.txt
          key: kept
          fail-on-cache-miss: true
  boxed:
    runs-on: box
    steps:
      - run: test -f /etc/alpine-release && echo "in the container"
  broken:
    runs-on: live
    steps:
      - run: exit 3
      - run: echo never
      - if: always()
        run: echo "ran always"
"""
# The conclusion of each job and the texts that its log has.
EXPECTED = {
    "first": ("success", ["secret is ***"]),
    "second": ("success", ["artifact kept output hello"]),
    "boxed": ("success", ["in the container"]),
    "broken": ("failure", ["ran always"]),
}


class Failed(Exception):
    """What the server or a program did wrong."""


def run(*args: str, env: dict[str, str] | None = None) -> str:
    done = subprocess.run(args, capture_output=True, text=True, timeout=120, env=env, check=False)
    if done.returncode:
        raise Failed(f"{pathlib.Path(args[0]).name} ended with {done.returncode}: {done.stdout}{done.stderr}")
    return done.stdout


def until(what: str, seconds: float, ready: Callable[[], bool]) -> None:
    end = time.monotonic() + seconds
    while not ready():
        if time.monotonic() > end:
            raise Failed(f"{what} took more than {seconds:.0f} s")
        time.sleep(0.5)


def servers() -> list[str]:
    names = [line.split()[1] for line in SUMS.read_text().splitlines()]
    return sorted({name.partition("-linux-")[0] for name in names})


def fetched(address: str, file: pathlib.Path) -> None:
    """Downloads `address`; a server that is busy is asked again."""
    for left in reversed(range(DOWNLOAD_TRIES)):
        try:
            with urllib.request.urlopen(address, timeout=300) as answer, file.open("wb") as into:
                shutil.copyfileobj(answer, into)
            return
        except OSError:
            if left == 0:
                raise
            time.sleep(10)


def downloaded(kind: type[Server], server: str, into: pathlib.Path) -> pathlib.Path:
    """The server program, only with the checksum in SHA256SUMS."""
    name = f"{server}-linux-{MACHINES[platform.machine()]}"
    sums = {known: checksum for checksum, known in map(str.split, SUMS.read_text().splitlines())}
    program = into / name
    fetched(f"{kind.downloads}/v{server.partition('-')[2]}/{name}", program)
    found = hashlib.sha256(program.read_bytes()).hexdigest()
    if found != sums[name]:
        raise Failed(f"{name} has the checksum {found}, not {sums[name]}")
    program.chmod(0o755)
    return program


class Server:
    """A server with one admin and a certificate of its own authority."""

    kind: str
    downloads: str
    # The actions for artifacts, and a command that needs what only this kind has.
    upload: str
    download: str
    own: str

    def __init__(self, program: pathlib.Path, base: pathlib.Path) -> None:
        self.base = base
        self.password = secrets.token_hex(16)
        self.command = [str(program), "--config", str(base / "app.ini")]
        self.authority = base / "ca.pem"
        self._certificates()
        (base / "app.ini").write_text(self._settings())
        self.context = ssl.create_default_context(cafile=str(self.authority))

    def _certificates(self) -> None:
        base = self.base
        new = ["openssl", "req", "-newkey", "rsa:2048", "-nodes"]
        run(*new, "-x509", "-days", "2", "-keyout", f"{base}/ca.key", "-out", str(self.authority),
            "-subj", "/CN=example test authority", "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign")  # fmt: skip
        run(*new, "-keyout", f"{base}/leaf.key", "-out", f"{base}/leaf.csr", "-subj", "/CN=localhost")
        (base / "names").write_text(
            "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\nauthorityKeyIdentifier=keyid\n"
        )
        run("openssl", "x509", "-req", "-in", f"{base}/leaf.csr", "-CA", str(self.authority), "-CAkey",
            f"{base}/ca.key", "-CAcreateserial", "-days", "2", "-extfile", f"{base}/names",
            "-out", f"{base}/leaf.pem")  # fmt: skip

    def _settings(self) -> str:
        base = self.base
        return f"""RUN_MODE = prod
WORK_PATH = {base}/gitea
[server]
PROTOCOL = https
HTTP_ADDR = 127.0.0.1
HTTP_PORT = {PORT}
ROOT_URL = {ROOT}/
CERT_FILE = {base}/leaf.pem
KEY_FILE = {base}/leaf.key
DISABLE_SSH = true
OFFLINE_MODE = true
[database]
DB_TYPE = sqlite3
PATH = {base}/gitea/db.sqlite
[security]
INSTALL_LOCK = true
[service]
DISABLE_REGISTRATION = true
[actions]
ENABLED = true
[log]
MODE = console
"""

    def answers(self) -> bool:
        try:
            self.text("GET", "/api/v1/version")
        except OSError:
            return False
        return True

    def make_admin(self) -> None:
        run(*self.command, "admin", "user", "create", "--admin", "--username", "tester", "--password", self.password,
            "--email", "tester@example.com", "--must-change-password=false")  # fmt: skip

    def text(self, method: str, path: str, body: object = None) -> str:
        login = base64.b64encode(f"tester:{self.password}".encode()).decode()
        headers = {"Content-Type": "application/json"}
        if not path.endswith("/version"):
            headers["Authorization"] = f"Basic {login}"
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(f"{ROOT}{path}", data=data, method=method, headers=headers)
        with urllib.request.urlopen(request, timeout=20, context=self.context) as answer:
            return answer.read().decode()

    def api(self, method: str, path: str, body: object = None) -> Any:
        text = self.text(method, f"/api/v1{path}", body)
        return json.loads(text) if text else {}

    def workflow(self) -> str:
        """The workflow with the words of this kind."""
        text = WORKFLOW.replace("DIRECTORY", f".{self.kind}").replace("ONLY_HERE", self.own)
        return text.replace("UPLOAD", self.upload).replace("DOWNLOAD", self.download)

    def credential(self) -> list[str]:
        """The options of `configure` that let it register."""
        raise NotImplementedError

    def conclusions(self) -> dict[str, str]:
        """The conclusion of each job that ended."""
        raise NotImplementedError

    def log(self, job: str) -> str:
        raise NotImplementedError

    def is_done(self) -> bool:
        return self.conclusions().keys() == EXPECTED.keys()


class Gitea(Server):
    kind = "gitea"
    downloads = "https://github.com/go-gitea/gitea/releases/download"
    upload = "actions/upload-artifact@v7"
    download = "actions/download-artifact@v8"
    own = 'test "${{ gitea.actor }}" = tester'

    def credential(self) -> list[str]:
        return ["--token", self.api("POST", "/admin/actions/runners/registration-token")["token"]]

    def _jobs(self) -> list[dict[str, Any]]:
        runs = self.api("GET", "/repos/tester/one/actions/runs")["workflow_runs"]
        return [
            job for one in runs for job in self.api("GET", f"/repos/tester/one/actions/runs/{one['id']}/jobs")["jobs"]
        ]

    def conclusions(self) -> dict[str, str]:
        return {job["name"]: job["conclusion"] for job in self._jobs() if job["status"] == "completed"}

    def log(self, job: str) -> str:
        [number] = [one["id"] for one in self._jobs() if one["name"] == job]
        return self.text("GET", f"/api/v1/repos/tester/one/actions/jobs/{number}/logs")


class Forgejo(Server):
    kind = "forgejo"
    downloads = "https://codeberg.org/forgejo/forgejo/releases/download"
    upload = "forgejo/upload-artifact@v4"
    download = "forgejo/download-artifact@v4"
    own = 'test -n "$FORGEJO_TOKEN" && test "$FORGEJO_TOKEN" = "${{ forgejo.token }}"'

    def credential(self) -> list[str]:
        made = self.api("POST", "/users/tester/tokens", {"name": "runner", "scopes": ["write:admin"]})
        return ["--pat", made["sha1"]]

    def conclusions(self) -> dict[str, str]:
        tasks = self.api("GET", "/repos/tester/one/actions/tasks")["workflow_runs"]
        return {task["name"]: task["status"] for task in tasks or [] if task["status"] not in ("waiting", "running")}

    def log(self, job: str) -> str:
        # The oldest version has no call for a log, so this is the one of the page.
        number = list(EXPECTED).index(job)
        return self.text("GET", f"/tester/one/actions/runs/1/jobs/{number}/attempt/1/logs")


KINDS: dict[str, type[Server]] = {kind.kind: kind for kind in (Gitea, Forgejo)}


@contextlib.contextmanager
def running(command: list[str], log: pathlib.Path, env: dict[str, str] | None = None) -> Iterator[None]:
    """Runs a program until the block ends, and shows its log when that fails."""
    with log.open("wb") as file:
        process = subprocess.Popen(command, stdout=file, stderr=file, env=env)
    try:
        yield
    except BaseException:
        print(f"######## {log.name}\n{log.read_text(errors='replace')[-6000:]}", file=sys.stderr)
        raise
    finally:
        process.terminate()
        process.wait(timeout=60)


def problems(server: Server, probe: str) -> list[str]:
    """What differs from EXPECTED."""
    found = []
    for job, conclusion in server.conclusions().items():
        expected, texts = EXPECTED[job]
        log = server.log(job)
        missing = [text for text in [f"Complete job name: {job}", *texts] if text not in log]
        if conclusion != expected or missing:
            found.append(f"{job}: {conclusion}, not in its log: {missing}\n{log[-3000:]}")
        if probe in log:
            found.append(f"{job}: its log shows the secret")
        if "never" in log.replace("echo never", ""):
            found.append(f"{job}: a step ran after the failed one")
    return found


def register(binary: str, server: Server, env: dict[str, str]) -> None:
    run(binary, "configure", "--unattended", "--server-type", server.kind, "--url", ROOT, *server.credential(),
        "--name", "live", "--labels", "live:host,box:docker://alpine:3.22", "--ca-file", str(server.authority),
        env=env)  # fmt: skip


def check_jobs(binary: str, server: Server) -> None:
    base = server.base
    config = base / "config.toml"
    config.write_text(f'data_dir = "{base}/data"\n')
    config.chmod(0o600)
    env = {**os.environ, "OPENRUNNER_CONFIG": str(config), "RUNNER_TOOL_CACHE": f"{base}/tools"}
    probe = secrets.token_hex(16)
    server.api("POST", "/user/repos", {"name": "one", "auto_init": True, "default_branch": "main"})
    server.api("PUT", "/repos/tester/one/actions/secrets/PROBE", {"data": probe})
    register(binary, server, env)
    with running([binary, "run"], base / "openrunner.log", env):
        content = base64.b64encode(server.workflow().encode()).decode()
        flow = f"/repos/tester/one/contents/.{server.kind}/workflows/main.yml"
        server.api("POST", flow, {"content": content, "message": "add"})
        until("the jobs", JOBS_LIMIT, server.is_done)
        found = problems(server, probe)
        if found:
            raise Failed("\n".join(found))


def check(binary: str, name: str) -> None:
    base = pathlib.Path(tempfile.mkdtemp(prefix="openrunner-gitea-"))
    try:
        kind = KINDS[name.partition("-")[0]]
        server = kind(downloaded(kind, name, base), base)
        with running([*server.command, "web"], base / "server.log"):
            until("the start of the server", 60, server.answers)
            server.make_admin()
            check_jobs(binary, server)
    finally:
        # A container can leave files of another user, which only it can delete.
        shutil.rmtree(base, ignore_errors=True)


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    binary = str(pathlib.Path(sys.argv[1]).resolve())
    for name in sys.argv[2:] or servers():
        try:
            check(binary, name)
        except (Failed, OSError) as error:
            print(f"{name}: {error}", file=sys.stderr)
            return 1
        print(f"{name}: {len(EXPECTED)} jobs ended as expected")
    return 0


if __name__ == "__main__":
    sys.exit(main())
