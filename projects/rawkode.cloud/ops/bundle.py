"""Create or check a local OCI layout. No registry client or credentials."""
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile

project = Path(__file__).resolve().parents[1]
files = ("academy.yaml", "external-secrets.yaml", "kustomization.yaml")
source = "https://github.com/rawkode-academy/rawkode-academy"


def require(test, reason):
    if not test:
        raise SystemExit(reason)


def git(*args):
    return subprocess.check_output(
        ["git", "--no-replace-objects", *args], cwd=project,
        env={"PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1", "GIT_NO_LAZY_FETCH": "1",
             "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_TERMINAL_PROMPT": "0"},
        stderr=subprocess.DEVNULL,
    )


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def layout(commit):
    require(re.fullmatch("[0-9a-f]{40}", commit) and git("rev-parse", "HEAD").decode().strip() == commit,
            "Check out the exact reviewed 40-character commit.")
    folder = project / "gitops"
    require(not folder.is_symlink() and sorted(file.name for file in folder.iterdir()) == list(files),
            "Unexpected working-tree files in gitops.")
    prefix = "projects/rawkode.cloud/gitops"
    tree = git("ls-tree", "--full-tree", "-r", "--name-only", commit, "--", ":/" + prefix)
    require(tree.decode().splitlines() == [prefix + "/" + name for name in files],
            "Unexpected tracked platform files.")
    archive = io.BytesIO()
    with tarfile.open(fileobj=archive, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for name in files:
            path = folder / name
            content = git("cat-file", "blob", f"{commit}:{prefix}/{name}")
            require(not path.is_symlink() and path.is_file() and path.read_bytes() == content,
                    "Modified platform file: " + name)
            info = tarfile.TarInfo(name)
            info.size = len(content)
            info.mode = 0o644
            tar.addfile(info, io.BytesIO(content))

    # Fixed metadata and stored blocks keep the digest independent of the
    # operator's clock, file permissions and compressor heuristics.
    layer = io.BytesIO()
    with gzip.GzipFile(fileobj=layer, mode="wb", compresslevel=0, mtime=0) as stream:
        stream.write(archive.getvalue())
    contents = {"oci-layout": encode({"imageLayoutVersion": "1.0.0"})}

    def blob(kind, data):
        digest = hashlib.sha256(data).hexdigest()
        contents["blobs/sha256/" + digest] = data
        return {"mediaType": kind, "size": len(data), "digest": "sha256:" + digest}

    kind = "application/vnd.oci.image.manifest.v1+json"
    manifest = blob(kind, encode({
        "schemaVersion": 2, "mediaType": kind,
        "config": blob("application/vnd.cncf.flux.config.v1+json", b"{}"),
        "layers": [blob("application/vnd.cncf.flux.content.v1.tar+gzip", layer.getvalue())],
        "annotations": {"org.opencontainers.image.source": source,
                        "org.opencontainers.image.revision": commit},
    }))
    contents["index.json"] = encode({"schemaVersion": 2, "manifests": [manifest]})
    return contents, manifest["digest"].split(":")[1]


def check(folder, contents):
    require(folder.is_dir() and not folder.is_symlink(), "Invalid OCI directory.")
    actual = set()
    for path in folder.rglob("*"):
        name = path.relative_to(folder).as_posix()
        require(not path.is_symlink(), "Refusing symlink inside OCI layout.")
        if name in ("blobs", "blobs/sha256"):
            require(path.is_dir(), "Invalid blob directory.")
            continue
        require(name in contents and path.is_file() and path.read_bytes() == contents[name],
                "Unexpected or corrupt OCI file.")
        actual.add(name)
    require(actual == set(contents), "Missing OCI file.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("build", "check", "digest"):
        sub = commands.add_parser(command)
        sub.add_argument("commit")
        if command != "digest":
            sub.add_argument("directory", type=Path)
        if command == "check":
            sub.add_argument("approved_digest", help="64 lowercase hex characters, no prefix")
    args = parser.parse_args()
    contents, digest = layout(args.commit)
    if args.command == "check":
        require(digest == args.approved_digest, "Digest does not match the reviewed commit.")
    if args.command == "build":
        os.umask(0o077)
        args.directory.mkdir()
        (args.directory / "blobs/sha256").mkdir(parents=True)
        for name, data in contents.items():
            (args.directory / name).write_bytes(data)
    if args.command != "digest":
        check(args.directory, contents)
    print(digest)


if __name__ == "__main__":
    main()
