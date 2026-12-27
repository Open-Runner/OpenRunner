"""Runs jobs of a real Gitea server with OpenRunner and checks what the server shows.

Usage: live_test.py OPENRUNNER_BINARY [VERSION ...]

It needs Linux, Docker, openssl and the network. Without a version it takes
every one in SHA256SUMS, and it runs no server whose checksum differs. All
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
DOWNLOADS = "https://github.com/go-gitea/gitea/releases/download"
MACHINES = {"x86_64": "amd64", "aarch64": "arm64"}
PORT = 3300
ROOT = f"https://localhost:{PORT}"
JOBS_LIMIT = 300

CHECKOUT = "actions/checkout@v7.0.1"
WORKFLOW = f"""on: push
jobs:
  first:
    runs-on: live
    outputs:
      word: ${{{{ steps.one.outputs.word }}}}
    steps:
      - uses: {CHECKOUT}
      - run: test -f .gitea/workflows/main.yml
      - id: one
        run: echo "word=hello" >> "$GITHUB_OUTPUT"
      - run: echo "secret is ${{{{ secrets.PROBE }}}}"
      - run: echo kept > kept.txt
      - uses: actions/upload-artifact@v7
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
      - uses: actions/download-artifact@v8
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


def versions() -> list[str]:
    names = [line.split()[1] for line in SUMS.read_text().splitlines()]
    return sorted({name.split("-")[1] for name in names})


def downloaded(version: str, into: pathlib.Path) -> pathlib.Path:
    """The server program, only with the checksum in SHA256SUMS."""
    name = f"gitea-{version}-linux-{MACHINES[platform.machine()]}"
    sums = {known: checksum for checksum, known in map(str.split, SUMS.read_text().splitlines())}
    program = into / name
    with urllib.request.urlopen(f"{DOWNLOADS}/v{version}/{name}", timeout=300) as answer, program.open("wb") as file:
        shutil.copyfileobj(answer, file)
    found = hashlib.sha256(program.read_bytes()).hexdigest()
    if found != sums[name]:
        raise Failed(f"{name} has the checksum {found}, not {sums[name]}")
    program.chmod(0o755)
    return program


class Server:
    """A Gitea server with one admin and a certificate of its own authority."""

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
            self.api("GET", "/version")
        except OSError:
            return False
        return True

    def make_admin(self) -> None:
        run(*self.command, "admin", "user", "create", "--admin", "--username", "tester", "--password", self.password,
            "--email", "tester@example.com", "--must-change-password=false")  # fmt: skip

    def text(self, method: str, path: str, body: object = None) -> str:
        login = base64.b64encode(f"tester:{self.password}".encode()).decode()
        headers = {"Content-Type": "application/json"}
        if path != "/version":
            headers["Authorization"] = f"Basic {login}"
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(f"{ROOT}/api/v1{path}", data=data, method=method, headers=headers)
        with urllib.request.urlopen(request, timeout=20, context=self.context) as answer:
            return answer.read().decode()

    def api(self, method: str, path: str, body: object = None) -> Any:
        text = self.text(method, path, body)
        return json.loads(text) if text else {}

    def jobs(self) -> list[dict[str, Any]]:
        runs = self.api("GET", "/repos/tester/one/actions/runs")["workflow_runs"]
        return [
            job for one in runs for job in self.api("GET", f"/repos/tester/one/actions/runs/{one['id']}/jobs")["jobs"]
        ]

    def is_done(self) -> bool:
        jobs = self.jobs()
        return len(jobs) == len(EXPECTED) and all(job["status"] == "completed" for job in jobs)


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
    for job in server.jobs():
        conclusion, texts = EXPECTED[job["name"]]
        log = server.text("GET", f"/repos/tester/one/actions/jobs/{job['id']}/logs")
        missing = [text for text in texts if text not in log]
        if job["conclusion"] != conclusion or missing:
            found.append(f"{job['name']}: {job['conclusion']}, not in its log: {missing}\n{log[-3000:]}")
        if probe in log:
            found.append(f"{job['name']}: its log shows the secret")
        if "never" in log.replace("echo never", ""):
            found.append(f"{job['name']}: a step ran after the failed one")
    return found


def register(binary: str, server: Server, env: dict[str, str]) -> None:
    token = server.api("POST", "/admin/actions/runners/registration-token")["token"]
    run(binary, "configure", "--unattended", "--server-type", "gitea", "--url", ROOT, "--token", token,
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
        content = base64.b64encode(WORKFLOW.encode()).decode()
        server.api(
            "POST", "/repos/tester/one/contents/.gitea/workflows/main.yml", {"content": content, "message": "add"}
        )
        until("the jobs", JOBS_LIMIT, server.is_done)
        found = problems(server, probe)
        if found:
            raise Failed("\n".join(found))


def check(binary: str, version: str) -> None:
    base = pathlib.Path(tempfile.mkdtemp(prefix="openrunner-gitea-"))
    try:
        server = Server(downloaded(version, base), base)
        with running([*server.command, "web"], base / "gitea.log"):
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
    for version in sys.argv[2:] or versions():
        try:
            check(binary, version)
        except (Failed, OSError) as error:
            print(f"Gitea {version}: {error}", file=sys.stderr)
            return 1
        print(f"Gitea {version}: {len(EXPECTED)} jobs ended as expected")
    return 0


if __name__ == "__main__":
    sys.exit(main())
