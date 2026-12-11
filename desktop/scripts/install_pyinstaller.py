"""Install the pinned PyInstaller (desktop/requirements-build.txt) with its launcher compiled
here instead of the prebuilt one it ships with.

The launcher (PyInstaller's "bootloader") is the start of every program PyInstaller builds,
jetstream-server.exe included. The prebuilt one is in a great many programs, malware among
them, so virus scanners and browser download checks (Microsoft Defender above all) often
flag programs that carry it. One compiled from the same source has different bytes, and is
flagged far less often. Code signing is the full fix; this only removes the most common
false alarm.

Needs a C compiler: Visual Studio's C++ tools on Windows (GitHub's Windows runners have
them), gcc or clang elsewhere. Fails rather than falling back to the prebuilt launcher.

    python desktop/scripts/install_pyinstaller.py
"""

import hashlib
import os
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

DESKTOP = Path(__file__).resolve().parent.parent
REQUIREMENTS = DESKTOP / "requirements-build.txt"


def pip(*args: str, env: dict | None = None) -> None:
    cmd = [sys.executable, "-m", "pip", *args]
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, check=True, env=env)


def requirements() -> tuple[str, list[str]]:
    """The pinned PyInstaller requirement, and the file's other requirements."""
    pinned, others = None, []
    for line in REQUIREMENTS.read_text(encoding="utf-8").splitlines():
        req = line.split("#", 1)[0].strip()
        if not req:
            continue
        if req.lower().replace("_", "-").startswith("pyinstaller=="):
            pinned = req
        else:
            others.append(req)
    if not pinned:
        raise SystemExit(f"No pinned pyinstaller==<version> in {REQUIREMENTS}")
    return pinned, others


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def installed_launchers() -> tuple[str, list[Path]]:
    """PyInstaller's platform name and the launchers it will use (from the installed copy)."""
    code = (
        "import os, PyInstaller\n"
        "from PyInstaller import PLATFORM\n"
        "print(PLATFORM)\n"
        "print(os.path.join(os.path.dirname(PyInstaller.__file__), 'bootloader', PLATFORM))\n"
    )
    out = subprocess.check_output([sys.executable, "-c", code], text=True).split("\n")
    platform, folder = out[0].strip(), Path(out[1].strip())
    names = ["run.exe", "runw.exe"] if os.name == "nt" else ["run"]
    return platform, [folder / n for n in names]


def prebuilt(sdist: Path, platform: str, name: str) -> bytes | None:
    """The launcher the source package ships for this platform, if it has one."""
    with tarfile.open(sdist) as tar:
        for member in tar.getmembers():
            if member.name.endswith(f"/PyInstaller/bootloader/{platform}/{name}"):
                f = tar.extractfile(member)
                return f.read() if f else None
    return None


def main() -> int:
    pinned, others = requirements()
    if others:
        pip("install", *others)
    with tempfile.TemporaryDirectory() as tmp:
        pip("download", "--no-deps", "--no-binary", "pyinstaller", "--dest", tmp, pinned)
        sdists = list(Path(tmp).glob("pyinstaller-*.tar.gz"))
        if len(sdists) != 1:
            raise SystemExit(f"Expected one PyInstaller source package, found: {sdists}")
        sdist = sdists[0]
        # A prebuilt PyInstaller wheel would bring the stock launcher back.
        subprocess.run([sys.executable, "-m", "pip", "uninstall", "--yes", "pyinstaller"], check=False)
        env = {**os.environ, "PYINSTALLER_COMPILE_BOOTLOADER": "1"}
        # No cache: a wheel built earlier (perhaps without compiling) must not be reused.
        pip("install", "--no-cache-dir", str(sdist), env=env)

        platform, launchers = installed_launchers()
        for launcher in launchers:
            if not launcher.is_file():
                raise SystemExit(f"PyInstaller's launcher wasn't built: {launcher} is missing")
            built = launcher.read_bytes()
            stock = prebuilt(sdist, platform, launcher.name)
            if stock is not None and sha256(stock) == sha256(built):
                raise SystemExit(f"{launcher} is still the prebuilt launcher: compiling it didn't happen")
            note = f"prebuilt was {sha256(stock)[:16]}" if stock is not None else "no prebuilt one for this platform"
            print(f"Launcher compiled here: {launcher} sha256 {sha256(built)[:16]} ({note})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
