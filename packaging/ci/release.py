#!/usr/bin/env python3
"""Fail-closed release gates. No third-party Python dependencies or local credentials."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tomllib
import urllib.error
import urllib.parse
import urllib.request

REPOSITORY = "tlorne96/FerrumPaintDotNet"
API = f"https://api.github.com/repos/{REPOSITORY}"
MAX_ASSET = 256 * 1024 * 1024
PLATFORMS = ("windows", "ubuntu", "macos")
ALLOWED_HOSTS = {"api.github.com", "uploads.github.com", "github.com",
                 "release-assets.githubusercontent.com", "objects.githubusercontent.com"}


class ReleaseError(ValueError):
    pass


def version_tuple(version: str) -> tuple[int, int, int]:
    if not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version):
        raise ReleaseError(f"Only stable MAJOR.MINOR.PATCH versions are accepted: {version!r}")
    return tuple(map(int, version.split(".")))


def asset_name(platform: str, version: str) -> str:
    version_tuple(version)
    return {"windows": f"FerrumPaint-{version}-Setup.exe",
            "ubuntu": f"ferrum-paint_{version}-1_amd64.deb",
            "macos": f"FerrumPaint-{version}-macOS.dmg"}[platform]


def validate_commit(commit: str) -> None:
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ReleaseError("Expected the exact 40-character source commit SHA")


def source_version(root: Path, tag: str | None = None) -> str:
    package = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["package"]
    version = package["version"]
    version_tuple(version)
    if package["name"] != "ferrum-paint" or (tag is not None and tag != "v" + version):
        raise ReleaseError("Release tag must match Ferrum Paint's Cargo.toml version")
    locked = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    entries = [p for p in locked["package"] if p["name"] == "ferrum-paint"]
    if len(entries) != 1 or entries[0]["version"] != version:
        raise ReleaseError("Cargo.lock root version must match Cargo.toml")
    notes = root / "docs" / "releases" / f"v{version}.md"
    if not notes.is_file() or notes.is_symlink():
        raise ReleaseError(f"Missing committed release notes: {notes}")
    text = notes.read_text(encoding="utf-8")
    if not text.strip() or "\x00" in text or len(text) > 125000:
        raise ReleaseError("Release notes are empty, invalid or too long")
    return version


def sha256(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_package(path: Path) -> None:
    if not path.is_file() or path.is_symlink() or not 0 < path.stat().st_size <= MAX_ASSET:
        raise ReleaseError(f"Invalid package file or size: {path}")
    with path.open("rb") as stream:
        start = stream.read(8)
        if path.suffix == ".exe" and start[:2] != b"MZ":
            raise ReleaseError("Invalid Windows executable header")
        if path.suffix == ".deb" and start != b"!<arch>\n":
            raise ReleaseError("Invalid Debian archive header")
        if path.suffix == ".dmg":
            if path.stat().st_size < 512:
                raise ReleaseError("Truncated DMG")
            stream.seek(-512, 2)
            if stream.read(4) != b"koly":
                raise ReleaseError("Invalid DMG trailer")


def record_asset(platform: str, path: Path, version: str, commit: str) -> dict:
    validate_commit(commit)
    if path.name != asset_name(platform, version):
        raise ReleaseError("Package filename does not match the source version/platform")
    check_package(path)
    return {"schema": 1, "platform": platform, "version": version, "commit": commit,
            "name": path.name, "size": path.stat().st_size, "sha256": sha256(path)}


def check_record(record: dict, path: Path, version: str, commit: str) -> None:
    if record.get("schema") != 1 or record.get("version") != version or record.get("commit") != commit:
        raise ReleaseError("Artifact provenance does not match the validated source")
    if record.get("platform") not in PLATFORMS:
        raise ReleaseError("Unsupported artifact platform")
    if record != record_asset(record["platform"], path, version, commit):
        raise ReleaseError("Artifact content differs from its build-job checksum/provenance")


def sums_text(records: list[dict]) -> str:
    return "".join(f"{r['sha256']}  {r['name']}\n" for r in sorted(records, key=lambda r: r["name"]))


def assemble(artifacts: Path, output: Path, version: str, commit: str) -> dict:
    version_tuple(version)
    validate_commit(commit)
    manifests = list(artifacts.rglob("*-manifest.json"))
    if len(manifests) != 3:
        raise ReleaseError("Expected exactly three build-job manifests")
    records = []
    for manifest in manifests:
        record = json.loads(manifest.read_text(encoding="utf-8"))
        name = asset_name(record.get("platform", ""), version) if record.get("platform") in PLATFORMS else ""
        if record.get("name") != name or manifest.name != record.get("platform", "") + "-manifest.json":
            raise ReleaseError("Unexpected artifact name or platform")
        check_record(record, manifest.parent / name, version, commit)
        records.append(record)
    if {r["platform"] for r in records} != set(PLATFORMS):
        raise ReleaseError("Missing or duplicate platform package")
    output.mkdir(parents=True, exist_ok=True)
    if any(output.iterdir()):
        raise ReleaseError("Validated output directory must start empty")
    for record in records:
        source = next(m.parent / record["name"] for m in manifests
                      if m.name == record["platform"] + "-manifest.json")
        shutil.copyfile(source, output / record["name"])
    bundle = {"schema": 1, "version": version, "commit": commit,
              "assets": sorted(records, key=lambda r: r["name"])}
    (output / "manifest.json").write_text(json.dumps(bundle, indent=2) + "\n", encoding="utf-8")
    (output / "SHA256SUMS").write_text(sums_text(records), encoding="utf-8", newline="\n")
    return bundle


def validate_bundle(directory: Path, version: str, commit: str) -> dict:
    version_tuple(version)
    validate_commit(commit)
    bundle = json.loads((directory / "manifest.json").read_text(encoding="utf-8"))
    if bundle.get("schema") != 1 or bundle.get("version") != version or bundle.get("commit") != commit:
        raise ReleaseError("Validated bundle does not match this release source")
    records = bundle.get("assets", [])
    if len(records) != 3 or {r.get("platform") for r in records} != set(PLATFORMS):
        raise ReleaseError("Bundle must contain all three platform installers exactly once")
    names = {asset_name(p, version) for p in PLATFORMS}
    if {p.name for p in directory.iterdir()} != names | {"manifest.json", "SHA256SUMS"}:
        raise ReleaseError("Unexpected or missing files in validated release bundle")
    for record in records:
        name = asset_name(record["platform"], version)
        if record.get("name") != name:
            raise ReleaseError("Invalid bundle filename")
        check_record(record, directory / name, version, commit)
    if (directory / "SHA256SUMS").read_text(encoding="utf-8") != sums_text(records):
        raise ReleaseError("Published checksum file does not match the installers")
    return bundle


class SafeRedirect(urllib.request.HTTPRedirectHandler):
    max_redirections = 5

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        parsed = urllib.parse.urlsplit(newurl)
        if parsed.scheme != "https" or parsed.hostname not in ALLOWED_HOSTS or parsed.port not in (None, 443) or parsed.username is not None or parsed.password is not None:
            raise ReleaseError("Untrusted release-asset redirect")
        redirected = super().redirect_request(req, fp, code, msg, headers, newurl)
        if redirected is not None and parsed.hostname != urllib.parse.urlsplit(req.full_url).hostname:
            redirected.remove_header("Authorization")
        return redirected


class GitHub:
    def __init__(self, token: str):
        if not token:
            raise ReleaseError("GITHUB_TOKEN is required in the publishing job")
        self.token = token
        self.opener = urllib.request.build_opener(SafeRedirect())

    def open(self, url: str, *, method="GET", data=None, accept="application/vnd.github+json", content_type=None):
        parsed = urllib.parse.urlsplit(url)
        if parsed.scheme != "https" or parsed.hostname not in {"api.github.com", "uploads.github.com"}:
            raise ReleaseError("Invalid GitHub API destination")
        headers = {"Authorization": "Bearer " + self.token, "Accept": accept,
                   "User-Agent": "FerrumPaint-release-CI", "X-GitHub-Api-Version": "2022-11-28",
                   "Cache-Control": "no-cache"}
        if content_type:
            headers["Content-Type"] = content_type
        return self.opener.open(urllib.request.Request(url, data=data, headers=headers, method=method), timeout=300)

    def json(self, path: str, *, method="GET", data=None):
        payload = None if data is None else json.dumps(data).encode("utf-8")
        with self.open(API + path, method=method, data=payload,
                       content_type="application/json" if payload is not None else None) as response:
            raw = response.read(2 * 1024 * 1024 + 1)
        if len(raw) > 2 * 1024 * 1024:
            raise ReleaseError("GitHub metadata exceeds the safety limit")
        return json.loads(raw)

    def latest(self):
        try:
            return self.json("/releases/latest")
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
            return None

    def find_release(self, tag: str):
        for page in range(1, 101):
            releases = self.json(f"/releases?per_page=100&page={page}")
            matches = [r for r in releases if r["tag_name"] == tag]
            if len(matches) > 1:
                raise ReleaseError("Duplicate release records")
            if matches:
                return self.json(f"/releases/{matches[0]['id']}")
            if len(releases) < 100:
                return None
        raise ReleaseError("Release lookup pagination limit exceeded")

    def assert_tag(self, tag: str, commit: str):
        obj = self.json("/git/ref/tags/" + tag)["object"]
        for _ in range(16):
            if obj["type"] == "commit":
                if obj["sha"] != commit:
                    raise ReleaseError("Source tag moved after the build")
                return
            if obj["type"] != "tag":
                break
            obj = self.json("/git/tags/" + obj["sha"])["object"]
        raise ReleaseError("Release tag does not resolve to the source commit")

    def upload(self, release_id: int, path: Path):
        url = f"https://uploads.github.com/repos/{REPOSITORY}/releases/{release_id}/assets?" + urllib.parse.urlencode({"name": path.name})
        with self.open(url, method="POST", data=path.read_bytes(), content_type="application/octet-stream") as response:
            return json.load(response)

    def verify_download(self, asset: dict, record: dict):
        digest = hashlib.sha256()
        total = 0
        with self.open(API + f"/releases/assets/{asset['id']}", accept="application/octet-stream") as response:
            while block := response.read(64 * 1024):
                total += len(block)
                if total > record["size"] or total > MAX_ASSET:
                    raise ReleaseError("Downloaded asset exceeds its verified size")
                digest.update(block)
        if total != record["size"] or digest.hexdigest() != record["sha256"]:
            raise ReleaseError("Downloaded release asset differs from the tested build")


def verify_remote(release: dict, records: list[dict], tag: str) -> dict[str, dict]:
    assets = release.get("assets", [])
    if len(assets) != len(records):
        raise ReleaseError("Unexpected or missing uploaded release assets")
    found = {}
    for record in records:
        matches = [a for a in assets if a["name"] == record["name"]]
        if len(matches) != 1:
            raise ReleaseError("Missing or duplicate uploaded asset")
        asset = matches[0]
        if asset["state"] != "uploaded" or asset["size"] != record["size"] or asset.get("digest") != "sha256:" + record["sha256"]:
            raise ReleaseError("GitHub asset digest/size/state differs from the tested build")
        expected_url = f"https://github.com/{REPOSITORY}/releases/download/{tag}/{record['name']}"
        if asset.get("browser_download_url") != expected_url:
            raise ReleaseError("Asset download URL is not the official updater-compatible release URL")
        found[record["name"]] = asset
    return found


def publish_bundle(api, directory: Path, version: str, commit: str, notes: str) -> dict:
    bundle = validate_bundle(directory, version, commit)
    tag = "v" + version
    records = bundle["assets"] + [{"name": "SHA256SUMS", "size": (directory / "SHA256SUMS").stat().st_size,
                                    "sha256": sha256(directory / "SHA256SUMS")}]
    api.assert_tag(tag, commit)
    latest = api.latest()
    if latest and latest["tag_name"] != tag and version_tuple(latest["tag_name"].removeprefix("v")) >= version_tuple(version):
        raise ReleaseError("Refusing to replace a newer latest stable release")
    release = api.find_release(tag)
    if release is None:
        # The tag is already verified; main is the default target, not a new tag destination.
        release = api.json("/releases", method="POST", data={"tag_name": tag, "target_commitish": "main",
                           "name": "Ferrum Paint " + tag, "body": notes, "draft": True, "prerelease": False})
    if release["tag_name"] != tag or release["prerelease"]:
        raise ReleaseError("Unexpected release identity or prerelease status")
    release_id = release["id"]
    if release["draft"]:
        for record in records:
            matches = [a for a in release.get("assets", []) if a["name"] == record["name"]]
            if not matches:
                api.upload(release_id, directory / record["name"])
            elif len(matches) != 1:
                raise ReleaseError("Duplicate existing draft asset")
            else:
                # Resume only unchanged assets. Never delete or overwrite a release asset.
                verify_remote({"assets": matches}, [record], tag)
        release = api.json(f"/releases/{release_id}")
    found = verify_remote(release, records, tag)
    for record in records:
        api.verify_download(found[record["name"]], record)
    api.assert_tag(tag, commit)
    latest = api.latest()
    if latest and latest["tag_name"] != tag and version_tuple(latest["tag_name"].removeprefix("v")) >= version_tuple(version):
        raise ReleaseError("Latest stable version advanced while verifying the draft")
    if release["draft"]:
        api.json(f"/releases/{release_id}", method="PATCH", data={"name": "Ferrum Paint " + tag,
                 "body": notes, "draft": False, "prerelease": False, "make_latest": "true"})
    elif release.get("body") != notes:
        raise ReleaseError("Published notes differ; refusing to modify an existing stable release")
    published = api.latest()
    if not published or published["id"] != release_id or published["tag_name"] != tag or published["draft"] or published["prerelease"] or published.get("body") != notes:
        raise ReleaseError("Publication could not be confirmed as latest stable")
    final = verify_remote(published, records, tag)
    if any(final[name]["id"] != found[name]["id"] for name in found):
        raise ReleaseError("Asset identity changed during publication")
    return published


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    preflight = commands.add_parser("preflight")
    preflight.add_argument("--root", type=Path, default=Path("."))
    preflight.add_argument("--tag")
    for command in ("record", "verify-record", "assemble", "publish"):
        sub = commands.add_parser(command)
        sub.add_argument("--version", required=True)
        sub.add_argument("--commit", required=True)
        if command in ("record", "verify-record"):
            sub.add_argument("--platform", choices=PLATFORMS, required=True)
            sub.add_argument("--file", type=Path, required=True)
            sub.add_argument("--output" if command == "record" else "--manifest", type=Path, required=True)
        elif command == "assemble":
            sub.add_argument("--artifacts", type=Path, required=True)
            sub.add_argument("--output", type=Path, required=True)
        else:
            sub.add_argument("--directory", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "preflight":
        ref = os.environ.get("GITHUB_REF", "")
        tag = args.tag or (ref.removeprefix("refs/tags/") if ref.startswith("refs/tags/") else None)
        version = source_version(args.root, tag)
        publish = os.environ.get("GITHUB_EVENT_NAME") == "push" and ref == "refs/tags/v" + version
        if output := os.environ.get("GITHUB_OUTPUT"):
            with open(output, "a", encoding="utf-8") as stream:
                stream.write(f"version={version}\ntag=v{version}\npublish={str(publish).lower()}\n")
        print(f"Validated v{version}; stable publication enabled: {publish}")
    elif args.command == "record":
        record = record_asset(args.platform, args.file, args.version, args.commit)
        args.output.write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
        print(f"Recorded {record['name']} SHA256 {record['sha256']}")
    elif args.command == "verify-record":
        record = json.loads(args.manifest.read_text(encoding="utf-8"))
        if record.get("platform") != args.platform:
            raise ReleaseError("Manifest platform does not match the installation test")
        check_record(record, args.file, args.version, args.commit)
        print(f"Verified package before installation: {record['name']}")
    elif args.command == "assemble":
        bundle = assemble(args.artifacts, args.output, args.version, args.commit)
        print(f"Verified {len(bundle['assets'])} build packages from {args.commit}")
    else:
        if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("GITHUB_EVENT_NAME") != "push" or os.environ.get("GITHUB_REF") != "refs/tags/v" + args.version:
            raise ReleaseError("Stable publication is restricted to an intentional version-tag push in GitHub Actions")
        if os.environ.get("GITHUB_REPOSITORY") != REPOSITORY or os.environ.get("GITHUB_SHA") != args.commit:
            raise ReleaseError("Publishing context does not match this repository/source")
        source_version(Path("."), "v" + args.version)
        notes = Path(f"docs/releases/v{args.version}.md").read_text(encoding="utf-8")
        published = publish_bundle(GitHub(os.environ.get("GITHUB_TOKEN", "")), args.directory, args.version, args.commit, notes)
        print("Published and verified latest stable: " + published["html_url"])
        if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(summary, "a", encoding="utf-8") as stream:
                stream.write(f"## Released v{args.version}\n\n{published['html_url']}\n\nAll installer digests and authenticated downloads matched the tested build; source: `{args.commit}`.\n")


if __name__ == "__main__":
    try:
        main()
    except (ReleaseError, OSError, KeyError, json.JSONDecodeError, tomllib.TOMLDecodeError) as error:
        print(f"Release gate failed: {error}", file=sys.stderr)
        sys.exit(1)
