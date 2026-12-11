"""Entry point for the JetStream server bundled inside the desktop app (PyInstaller sidecar)."""

import multiprocessing
import os
import sys
import threading
import time


def _exit_when_parent_exits(parent_pid: int) -> None:
    """Stop the server if the desktop app goes away (crash, kill, or quit)."""
    import psutil

    while True:
        time.sleep(2)
        if not psutil.pid_exists(parent_pid):
            os._exit(0)


CRASH_PREFIX = "JetStream server couldn't start:"


def _report_crash(exc: BaseException) -> None:
    """Say why the server stopped, last, where the app's startup screen shows it, and keep a copy.

    Without this, a crash ends with PyInstaller's "Failed to execute script ... due to unhandled
    exception", which names no cause.
    """
    import traceback

    text = "".join(traceback.format_exception(type(exc), exc, exc.__traceback__))
    headline = f"{CRASH_PREFIX} {type(exc).__name__}: {exc}"
    detail = (
        f"{text}\n"
        f"Program: {sys.executable}\n"
        f"Started in: {os.getcwd()}\n"
        f"Python {sys.version.split()[0]} on {sys.platform}\n"
    )
    for place in _crash_log_places():
        try:
            place.mkdir(parents=True, exist_ok=True)
            (place / "server-crash.log").write_text(f"{time.strftime('%Y-%m-%d %H:%M:%S')}\n{detail}\n{headline}\n", encoding="utf-8")
            detail += f"Saved to: {place / 'server-crash.log'}\n"
            break
        except OSError:
            continue
    try:
        print(detail, file=sys.stderr, flush=True)
        print(headline, file=sys.stderr, flush=True)
    except Exception:
        pass


def _crash_log_places():
    """The data folder if it can be found without JetStream's settings, else the temp folder."""
    import tempfile
    from pathlib import Path

    override = os.environ.get("JETSTREAM_DATA_DIR")
    if override:
        yield Path(override).expanduser()
    elif sys.platform == "win32":
        yield Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData" / "Local") / "JetStream"
    yield Path(tempfile.gettempdir()) / "JetStream"


def main() -> int:
    try:
        return _run()
    except (SystemExit, KeyboardInterrupt):
        raise
    except BaseException as exc:
        _report_crash(exc)
        return 1


def _run() -> int:
    multiprocessing.freeze_support()

    # The desktop app reads this process's output through a pipe; on Windows that would use
    # the ANSI code page and crash on the first emoji. (jetstream.cli does this too.)
    for stream in (sys.stdout, sys.stderr):
        if stream is not None and hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except (ValueError, OSError):
                pass

    parent_pid = os.environ.get("JETSTREAM_DESKTOP_PARENT_PID")
    if parent_pid and parent_pid.isdigit():
        threading.Thread(target=_exit_when_parent_exits, args=(int(parent_pid),), daemon=True).start()

    # The app may be installed in a read-only folder; run (and write job logs) from the user data dir.
    from jetstream.config import user_data_dir

    data_dir = user_data_dir()
    data_dir.mkdir(parents=True, exist_ok=True)
    os.chdir(data_dir)
    os.environ.setdefault("AUTO_OPEN_BROWSER", "false")
    os.environ["BROWSER_OPENED"] = "true"

    from jetstream.cli import main as cli_main

    return cli_main()


if __name__ == "__main__":
    sys.exit(main())
