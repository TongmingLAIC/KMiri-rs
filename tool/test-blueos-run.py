"""Regression tests for the BlueOS runner's completion-status gate."""

from __future__ import annotations

import os
import subprocess
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
RUNNER = ROOT / "blueos" / "run.sh"
BASH = next(
    (
        candidate
        for candidate in (
            Path(r"C:\Program Files\Git\bin\bash.exe"),
            Path(r"C:\Program Files\Git\usr\bin\bash.exe"),
            Path("/bin/bash"),
        )
        if candidate.exists()
    ),
    Path("bash"),
)


def invoke(end: str, log: str) -> subprocess.CompletedProcess[str]:
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", delete=False) as fixture:
        fixture.write(log)
        fixture_path = fixture.name
    try:
        script = f'''\
source {RUNNER.as_posix()!r}
interpret() {{ cat "$FIXTURE" >"$2"; END="$END_VALUE"; }}
run_test
'''
        env = os.environ.copy()
        env["FIXTURE"] = fixture_path
        env["END_VALUE"] = end
        return subprocess.run(
            [str(BASH), "-c", script],
            cwd=ROOT,
            env=env,
            text=True,
            capture_output=True,
            check=False,
        )
    finally:
        Path(fixture_path).unlink()


def main() -> None:
    completed = invoke("done", "[       OK ] one\n---- Done kernel unittests\n")
    assert completed.returncode == 0, completed

    unsupported = invoke("124", "error: unsupported operation: inline assembly\n")
    assert unsupported.returncode != 0
    assert "unsupported operations: 1" in unsupported.stdout
    assert "end: 124" in unsupported.stdout

    incomplete = invoke("0", "[       OK ] one\n")
    assert incomplete.returncode != 0
    assert "normal completion marker" in incomplete.stderr

    undefined = invoke("panic", "error: Undefined Behavior: test\n")
    assert undefined.returncode != 0

    print("blueos runner completion checks: ok")


if __name__ == "__main__":
    main()
