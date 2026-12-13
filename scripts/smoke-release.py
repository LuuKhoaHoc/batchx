#!/usr/bin/env python3
"""Exercise an extracted release binary, including guarded writes and MCP framing."""
import argparse
import hashlib
import json
import subprocess
import tarfile
from pathlib import Path
from tempfile import TemporaryDirectory


def smoke(archive: Path, version: str) -> None:
    expected, name = archive.with_suffix(archive.suffix + ".sha256").read_text().split()
    assert name == archive.name
    assert hashlib.sha256(archive.read_bytes()).hexdigest() == expected
    with TemporaryDirectory(prefix="batchx-release-smoke-") as temp:
        root = Path(temp).resolve()
        with tarfile.open(archive) as tar:
            # Build CI images ship Python >= 3.12. Validate members before extraction.
            tar.extractall(root, filter="data")
        bundle = root / archive.name.removesuffix(".tar.gz")
        binary = bundle / ("batchx.exe" if "-windows-" in archive.name else "batchx")
        assert subprocess.check_output([binary, "--version"], text=True).strip() == f"batchx {version}"
        work = root / "fixture"
        work.mkdir()
        (work / "a.toml").write_bytes(b"answer = 1 # keep\n")

        def call(*args: str, value: object = None) -> str:
            return subprocess.check_output([binary, *args], cwd=work, text=True,
                                           input=json.dumps(value) if value is not None else None,
                                           timeout=15)

        result = json.loads(call("probe", "--format", "json", value={"root": str(work), "reads": [{"file": "a.toml"}]}))
        token = result["output"].splitlines()[0].split("if_match=")[1]
        result = json.loads(call("apply", value={"root": str(work), "edits": [{
            "file": "a.toml", "if_match": token, "ops": [{"set": "/answer", "value": 2}]
        }]}))
        assert result["files_written"] == 1
        assert (work / "a.toml").read_bytes() == b"answer = 2 # keep\n"
        frames = [
            {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
        ]
        data = "".join(json.dumps(frame) + "\n" for frame in frames)
        responses = subprocess.check_output([binary, "mcp", "--root", work], input=data, text=True, timeout=15)
        init, listed = map(json.loads, responses.splitlines())
        assert init["result"]["protocolVersion"] == "2025-11-25"
        assert [t["name"] for t in listed["result"]["tools"]] == ["probe", "apply", "diff_safe"]
        print(f"Verified {archive.name}: checksum, version, probe/apply, MCP")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("version")
    args = parser.parse_args()
    smoke(args.archive, args.version)
