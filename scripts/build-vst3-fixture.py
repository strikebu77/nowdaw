"""Build the gain example from the pinned Rust bindings as a local test module."""
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
os.chdir(root)
rustc = subprocess.check_output(["rustc", "-vV"], text=True)
target = next(line[6:] for line in rustc.splitlines() if line.startswith("host: "))
metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target
]))
bindings = next(p for p in metadata["packages"] if p["name"] == "vst3")
source = Path(bindings["manifest_path"]).parent / "examples" / "gain.rs"
build = root / "target" / "vst3-fixture"
build.mkdir(parents=True, exist_ok=True)
if sys.platform == "darwin":
    # The 0.3.0 example uppercases the entry points. Match the macOS VST3 ABI
    # in the generated test copy, without modifying Cargo's source cache.
    gain = source.read_text().replace("fn BundleEntry(", "fn bundleEntry(")
    gain = gain.replace("fn BundleExit(", "fn bundleExit(")
    source = build / "gain.rs"
    source.write_text(gain)
manifest = build / "Cargo.toml"
manifest.write_text(f"""[workspace]
[package]
name = "nowdaw-vst3-fixture"
version = "0.0.0"
edition = "2021"
[lib]
crate-type = ["cdylib"]
path = {json.dumps(str(source))}
[dependencies]
vst3 = "={bindings['version']}"
""")
subprocess.run(["cargo", "build", "--offline", "--manifest-path", str(manifest),
                "--target-dir", str(build)], check=True)
dest = build.parent / "NowDAWGain.vst3"
if sys.platform == "darwin":
    lib = "libnowdaw_vst3_fixture.dylib"
    contents = dest / "Contents"
    dest = contents / "MacOS" / "NowDAWGain"
    dest.parent.mkdir(parents=True, exist_ok=True)
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleIdentifier": "org.nowdaw.fixture.gain",
        "CFBundleExecutable": dest.name,
        "CFBundleName": dest.name,
        "CFBundleVersion": "1",
        "CFBundlePackageType": "BNDL",
    }))
elif sys.platform == "win32":
    lib = "nowdaw_vst3_fixture.dll"
else:
    lib = "libnowdaw_vst3_fixture.so"
shutil.copy2(build / "debug" / lib, dest)
