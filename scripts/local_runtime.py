"""Isolated local workerd runner shared by both existing HTTP suites."""
import contextlib
import json
import os
import signal
import socket
import subprocess
import time
import urllib.error
import urllib.request
from pathlib import Path

# Only local requests: do not inherit proxies or follow a redirect out of localhost.
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


LOCAL_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())


def local_env(directory):
    directory = Path(directory)
    home = directory / 'home'
    home.mkdir(parents=True, exist_ok=True)
    # No credentials, provider API keys, GitHub tokens, proxy variables, dotenv
    # flags, Node preload flags, or user-level Wrangler config from the host.
    env = {key: os.environ[key] for key in ('PATH', 'LANG', 'LC_ALL', 'TZ', 'LD_LIBRARY_PATH', 'SYSTEMROOT') if key in os.environ}
    env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / '.config'), XDG_CACHE_HOME=str(home / '.cache'),
               CI='true', WRANGLER_SEND_METRICS='false', CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV='false')
    return env


def open_local(request, timeout):
    if request.host.split(':')[0] != '127.0.0.1' or request.type != 'http':
        raise ValueError('Only local HTTP requests permitted')
    try:
        return LOCAL_OPENER.open(request, timeout=timeout)
    except urllib.error.HTTPError as exc:
        return exc


def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def expected_health(body, stage, revision):
    return (isinstance(body, dict) and body.get('ok') is True
            and body.get('language') == 'rust' and body.get('stage') == stage
            and body.get('productionReady') is False
            and body.get('kind') == 'hotel-package-preview'
            and body.get('revision') == revision)


def stop_group(proc):
    # Wrangler can leave child processes behind even when its parent exits.
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        pass
    finally:
        # Kill any surviving children as well, even if Wrangler itself exited.
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    proc.wait(timeout=5)


@contextlib.contextmanager
def local_worker(root, config, state, env, port, log_path, timeout=120, *, client=False, admin=False):
    root, log_path = Path(root), Path(log_path)
    base = f'http://127.0.0.1:{port}'
    if admin and client:
        raise ValueError("Only one runtime is allowed at a time")
    probe = "/__kepler/health"
    expected = None
    if admin:
        probe, expected = "/__kepler/package-admin/health", {"scope": "package-admin", "ok": True}
    elif client:
        probe, expected = "/__kepler/customer/health", {"scope": "rust-client", "ok": True, "schema": True}
    stage = int((root / 'STAGE').read_text().strip())
    revision = os.environ.get('GITHUB_SHA', 'local')
    # Parallel local Worker tests must not contend for the default inspector.
    inspector = free_port()
    while inspector == port:
        inspector = free_port()
    with log_path.open('w') as log:
        proc = subprocess.Popen([
            'wrangler', 'dev', '--local', '--ip', '127.0.0.1', '--port', str(port),
            '--inspector-port', str(inspector), '--persist-to', str(state), '--config', str(config),
        ], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError(f'local workerd exited ({proc.returncode}) before ready')
                try:
                    with open_local(urllib.request.Request(base + probe), timeout=2) as response:
                        if response.status == 200:
                            data = json.load(response)
                            if not (data == expected if expected else expected_health(data, stage, revision)):
                                raise RuntimeError('Local server returned a different release identity')
                            break
                except (OSError, ValueError):
                    pass
                time.sleep(0.25)
            else:
                raise RuntimeError('local workerd did not return matching Rust release health')
            yield base
        except BaseException:
            log.flush()
            print(log_path.read_text(errors='replace')[-12000:])
            raise
        finally:
            stop_group(proc)
