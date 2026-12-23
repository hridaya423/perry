#!/usr/bin/env python3
"""Fetch only the compiled Parakeet EOU models needed by Perry's Mac speech recognizer."""
import argparse
import concurrent.futures
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

REPO = "FluidInference/parakeet-realtime-eou-120m-coreml"
REVISION = "40a23f4c0b333aa17ad8c0f2ea47ec2347f2f355"


def fetch(root, entry):
    name = entry["rfilename"]
    path = root / name
    if not path.resolve().is_relative_to(root.resolve()):
        raise ValueError(name)
    path.parent.mkdir(parents=True, exist_ok=True)

    def valid(file):
        if not file.is_file() or file.stat().st_size != entry["size"]:
            return False
        with file.open("rb") as source:
            if "lfs" in entry:
                digest = hashlib.sha256()
                for block in iter(lambda: source.read(1024 * 1024), b""):
                    digest.update(block)
                return digest.hexdigest() == entry["lfs"]["sha256"]
            return hashlib.sha1(f"blob {entry['size']}\0".encode() + source.read()).hexdigest() == entry["blobId"]

    if valid(path):
        return
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        part = Path(tmp) / "download"
        subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", str(part),
                        f"https://huggingface.co/{REPO}/resolve/{REVISION}/{name}"], check=True)
        if not valid(part):
            raise ValueError(f"Invalid file: {name}")
        part.replace(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=["160ms", "320ms"])
    parser.add_argument("--root", type=Path, default=Path("build/speech"))
    args = parser.parse_args()
    info = json.loads(subprocess.check_output(["curl", "-fsSL", "--retry", "3",
        f"https://huggingface.co/api/models/{REPO}/revision/{REVISION}?blobs=true"]))
    if info["sha"] != REVISION:
        raise ValueError("Unexpected model revision")
    prefixes = tuple(f"{args.variant}/{model}.mlmodelc/" for model in ("decoder", "joint_decision", "streaming_encoder"))
    files = [item for item in info["siblings"] if item["rfilename"].startswith(prefixes)
             or item["rfilename"] == f"{args.variant}/vocab.json"]
    if len(files) != 16:
        raise ValueError("Incomplete model manifest")
    vocab = next(item for item in files if item["rfilename"].endswith("/vocab.json"))
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        list(pool.map(lambda item: fetch(args.root, item), (item for item in files if item != vocab)))
    fetch(args.root, vocab)
    print((args.root / args.variant).resolve())
