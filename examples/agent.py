"""A dependency-free NowDAW client using local, newline-delimited JSON-RPC.

Run after cargo build --release. Each invocation gets its own output directory.
"""

import argparse
import itertools
import json
from pathlib import Path
import subprocess
import tempfile


def demonstrate(executable, workspace):
    with subprocess.Popen(
        [str(executable.resolve()), "agent", "--dir", str(workspace)],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8"
    ) as server:
        ids = itertools.count(1)

        def call(method, **params):
            identifier = next(ids)
            request = dict(jsonrpc="2.0", id=identifier, method=method, params=params)
            print(json.dumps(request), file=server.stdin, flush=True)
            line = server.stdout.readline()
            if not line:
                raise RuntimeError("NowDAW closed its output")
            response = json.loads(line)
            if response["id"] != identifier or "error" in response:
                raise RuntimeError(response)
            return response["result"]

        try:
            state = call("inspect", notes=False)
            notes = [
                dict(key=60, beat=i, length=0.45, velocity=v)
                for i, v in enumerate([45, 70, 90, 112])
            ]
            edit = dict(
                label="Create a velocity exercise",
                if_revision=state["revision"],
                ops=[
                    dict(op="project", name="Velocity", bpm=100),
                    dict(op="add_track", voice="keys", name="Piano"),
                    dict(op="midi", name="Dynamics", beat=0, length=4, notes=notes,
                         track={"created_by": 1}),
                ],
            )
            preview = call("apply", dry_run=True, **edit)
            audition = call("analyze", if_revision=state["revision"], preview_ops=edit["ops"])
            if preview["created"] != audition["preview_created"]:
                raise RuntimeError("The proposed objects changed during preview")
            if max(audition["peak"]) < 0.001 or audition["over_range_frames"]:
                raise RuntimeError("Check levels before applying the edit")
            result = call("apply", **edit)
            if preview["created"] != result["created"]:
                raise RuntimeError("Preview does not match the committed transaction")
            guard = dict(if_revision=result["revision"])
            clip = call("inspect", clip=result["created"][2], notes=False, **guard)
            if clip["project"]["tracks"][0]["clips"][0]["note_count"] != len(notes):
                raise RuntimeError("The clip has an unexpected note count")
            levels = call("analyze", **guard)
            print("Levels", json.dumps(levels))
            if levels["peak"] != audition["peak"] or levels["frames"] != audition["frames"]:
                raise RuntimeError("The recorded edit differs from the preview")
            call("save", file="Velocity.now", **guard)
            call("export_midi", file="Velocity.mid", **guard)
            call("render", file="Velocity.wav", format="pcm24", **guard)
        finally:
            server.stdin.close()
        if server.wait(timeout=10) != 0:
            raise RuntimeError("NowDAW failed")


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=root / "target/release/nowdaw")
    parser.add_argument("--output", type=Path, default=root / "target")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(dir=args.output, prefix="agent-example-"))
    demonstrate(args.binary, directory)
    print("Saved project, MIDI and WAV in", directory)
