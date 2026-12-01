"""Unit tests never contact GitHub or execute an installer."""
import copy
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import urllib.request

from release import (ReleaseError, SafeRedirect, assemble, asset_name, check_package,
                     publish_bundle, record_asset, source_version, validate_bundle,
                     version_tuple, main)

VERSION = "0.2.2"
COMMIT = "a" * 40
NOTES = "# Ferrum Paint v0.2.2\n\nTest release.\n"


def create_source(root):
    (root / "Cargo.toml").write_text('[package]\nname="ferrum-paint"\nversion="0.2.2"\n', encoding="utf-8")
    (root / "Cargo.lock").write_text('version=4\n[[package]]\nname="ferrum-paint"\nversion="0.2.2"\n', encoding="utf-8")
    notes = root / "docs" / "releases"
    notes.mkdir(parents=True)
    (notes / "v0.2.2.md").write_text(NOTES, encoding="utf-8")


def create_bundle(root):
    artifacts = root / "artifacts"
    for platform, data in (("windows", b"MZfixture"), ("ubuntu", b"!<arch>\nfixture"),
                           ("macos", b"fixture" + b"koly" + bytes(508))):
        folder = artifacts / ("release-" + platform)
        folder.mkdir(parents=True)
        path = folder / asset_name(platform, VERSION)
        path.write_bytes(data)
        record = record_asset(platform, path, VERSION, COMMIT)
        (folder / (platform + "-manifest.json")).write_text(json.dumps(record), encoding="utf-8")
    output = root / "validated"
    assemble(artifacts, output, VERSION, COMMIT)
    return artifacts, output


class FakeGitHub:
    def __init__(self, directory):
        self.directory = directory
        self.release = None
        self.previous = {"id": 1, "tag_name": "v0.2.1"}
        self.events = []
        self.contents = {}
        self.tag_checks = 0
        self.move_tag = False
        self.corrupt_download = False
        self.fail_upload = False

    def assert_tag(self, tag, commit):
        self.tag_checks += 1
        if commit != COMMIT or (self.move_tag and self.tag_checks > 1):
            raise ReleaseError("tag moved")

    def latest(self):
        return copy.deepcopy(self.release if self.release and not self.release["draft"] else self.previous)

    def find_release(self, tag):
        return copy.deepcopy(self.release)

    def json(self, path, *, method="GET", data=None):
        self.events.append((method, path))
        if path == "/releases" and method == "POST":
            self.release = dict(data, id=2, assets=[], html_url="https://github.com/tlorne96/FerrumPaintDotNet/releases/tag/v0.2.2")
        elif method == "PATCH":
            self.release.update(data)
        return copy.deepcopy(self.release)

    def upload(self, release_id, path):
        if self.fail_upload:
            raise ReleaseError("upload failed")
        data = path.read_bytes()
        asset = {"id": len(self.contents) + 100, "name": path.name, "size": len(data),
                 "digest": "sha256:" + hashlib.sha256(data).hexdigest(), "state": "uploaded",
                 "browser_download_url": "https://github.com/tlorne96/FerrumPaintDotNet/releases/download/v0.2.2/" + path.name}
        self.contents[asset["id"]] = data
        self.release["assets"].append(asset)
        self.events.append(("UPLOAD", path.name))
        return copy.deepcopy(asset)

    def verify_download(self, asset, record):
        data = self.contents[asset["id"]]
        if self.corrupt_download:
            data += b"corrupt"
        if len(data) != record["size"] or hashlib.sha256(data).hexdigest() != record["sha256"]:
            raise ReleaseError("download mismatch")
        self.events.append(("DOWNLOAD", asset["name"]))


class SourceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        create_source(self.root)

    def tearDown(self):
        self.temp.cleanup()

    def test_source_and_tag_match(self):
        self.assertEqual(source_version(self.root, "v0.2.2"), VERSION)

    def test_rejects_mismatched_tag(self):
        with self.assertRaises(ReleaseError):
            source_version(self.root, "v0.2.3")

    def test_rejects_mismatched_lock_version(self):
        path = self.root / "Cargo.lock"
        path.write_text(path.read_text().replace(VERSION, "0.2.1"))
        with self.assertRaises(ReleaseError):
            source_version(self.root)

    def test_requires_notes(self):
        (self.root / "docs/releases/v0.2.2.md").unlink()
        with self.assertRaises(ReleaseError):
            source_version(self.root)

    def test_rejects_empty_notes(self):
        (self.root / "docs/releases/v0.2.2.md").write_text(" \n")
        with self.assertRaises(ReleaseError):
            source_version(self.root)

    def test_stable_version_syntax(self):
        for version in ("01.2.3", "1.2", "1.2.3-rc1", "1.2.3+build", "v1.2.3", "1.2.3\n"):
            with self.subTest(version=version), self.assertRaises(ReleaseError):
                version_tuple(version)
        self.assertGreater(version_tuple("0.2.10"), version_tuple("0.2.9"))


class ArtifactTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.artifacts, self.directory = create_bundle(self.root)

    def tearDown(self):
        self.temp.cleanup()

    def test_complete_bundle(self):
        self.assertEqual(len(validate_bundle(self.directory, VERSION, COMMIT)["assets"]), 3)

    def test_corrupt_package_is_rejected(self):
        with (self.directory / asset_name("windows", VERSION)).open("ab") as stream:
            stream.write(b"changed")
        with self.assertRaises(ReleaseError):
            validate_bundle(self.directory, VERSION, COMMIT)

    def test_stale_build_commit_is_rejected(self):
        with self.assertRaises(ReleaseError):
            validate_bundle(self.directory, VERSION, "b" * 40)

    def test_checksum_file_is_verified(self):
        (self.directory / "SHA256SUMS").write_text("not the checksums")
        with self.assertRaises(ReleaseError):
            validate_bundle(self.directory, VERSION, COMMIT)

    def test_extra_file_is_rejected(self):
        (self.directory / "unexpected.exe").write_bytes(b"MZextra")
        with self.assertRaises(ReleaseError):
            validate_bundle(self.directory, VERSION, COMMIT)

    def test_missing_build_manifest_is_rejected(self):
        next(self.artifacts.rglob("windows-manifest.json")).unlink()
        with self.assertRaises(ReleaseError):
            assemble(self.artifacts, self.root / "new-output", VERSION, COMMIT)

    def test_misnamed_build_manifest_is_rejected(self):
        path = next(self.artifacts.rglob("windows-manifest.json"))
        path.rename(path.with_name("wrong-manifest.json"))
        with self.assertRaises(ReleaseError):
            assemble(self.artifacts, self.root / "new-output", VERSION, COMMIT)

    def test_single_package_verification_command(self):
        manifest = next(self.artifacts.rglob("ubuntu-manifest.json"))
        argv = ["release.py", "verify-record", "--platform", "ubuntu", "--file",
                str(manifest.parent / asset_name("ubuntu", VERSION)), "--manifest", str(manifest),
                "--version", VERSION, "--commit", COMMIT]
        with patch("sys.argv", argv):
            main()
        argv[argv.index("--platform") + 1] = "windows"
        with patch("sys.argv", argv), self.assertRaises(ReleaseError):
            main()

    def test_bad_package_header_is_rejected(self):
        for suffix, data in ((".exe", b"bad"), (".deb", b"not-ar"), (".dmg", b"short")):
            path = self.root / ("bad" + suffix)
            path.write_bytes(data)
            with self.subTest(suffix=suffix), self.assertRaises(ReleaseError):
                check_package(path)


class PublicationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        _, self.directory = create_bundle(self.root)
        self.api = FakeGitHub(self.directory)

    def tearDown(self):
        self.temp.cleanup()

    def publish(self):
        return publish_bundle(self.api, self.directory, VERSION, COMMIT, NOTES)

    def test_uploads_and_downloads_before_stable_publication(self):
        result = self.publish()
        self.assertFalse(result["draft"])
        self.assertEqual(result["make_latest"], "true")
        patch = next(i for i, event in enumerate(self.api.events) if event[0] == "PATCH")
        downloads = [i for i, event in enumerate(self.api.events) if event[0] == "DOWNLOAD"]
        self.assertEqual(len(downloads), 4)
        self.assertLess(max(downloads), patch)
        self.assertEqual(self.api.tag_checks, 2)

    def test_download_corruption_keeps_draft(self):
        self.api.corrupt_download = True
        with self.assertRaises(ReleaseError):
            self.publish()
        self.assertTrue(self.api.release["draft"])
        self.assertFalse(any(event[0] == "PATCH" for event in self.api.events))

    def test_upload_failure_never_publishes(self):
        self.api.fail_upload = True
        with self.assertRaises(ReleaseError):
            self.publish()
        self.assertTrue(self.api.release["draft"])

    def test_tag_move_never_publishes(self):
        self.api.move_tag = True
        with self.assertRaises(ReleaseError):
            self.publish()
        self.assertTrue(self.api.release["draft"])

    def test_newer_latest_is_not_replaced(self):
        self.api.previous["tag_name"] = "v0.3.0"
        with self.assertRaises(ReleaseError):
            self.publish()
        self.assertIsNone(self.api.release)

    def test_matching_completed_release_is_idempotent(self):
        self.publish()
        self.api.events.clear()
        self.publish()
        self.assertFalse(any(e[0] in {"POST", "PATCH", "UPLOAD"} for e in self.api.events))

    def test_existing_changed_digest_is_never_overwritten(self):
        self.publish()
        self.api.release["draft"] = True
        self.api.release["assets"][0]["digest"] = "sha256:" + "0" * 64
        self.api.events.clear()
        with self.assertRaises(ReleaseError):
            self.publish()
        self.assertFalse(any(e[0] in {"PATCH", "UPLOAD"} for e in self.api.events))

    def test_unofficial_asset_url_keeps_draft(self):
        self.publish()
        self.api.release["draft"] = True
        self.api.release["assets"][0]["browser_download_url"] = "https://example.com/installer.exe"
        with self.assertRaises(ReleaseError):
            self.publish()
        self.assertTrue(self.api.release["draft"])

    def test_manual_dispatch_is_rejected_by_publisher(self):
        argv = ["release.py", "publish", "--directory", str(self.directory),
                "--version", VERSION, "--commit", COMMIT]
        env = {"GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "workflow_dispatch",
               "GITHUB_REF": "refs/tags/v0.2.2", "GITHUB_SHA": COMMIT,
               "GITHUB_REPOSITORY": "tlorne96/FerrumPaintDotNet"}
        with patch("sys.argv", argv), patch.dict("os.environ", env, clear=True):
            with self.assertRaisesRegex(ReleaseError, "intentional version-tag push"):
                main()

    def test_matching_partial_draft_resumes_without_replacing_asset(self):
        self.publish()
        self.api.release["draft"] = True
        kept = copy.deepcopy(self.api.release["assets"][0])
        self.api.release["assets"] = [kept]
        self.api.events.clear()
        self.publish()
        self.assertEqual(self.api.release["assets"][0]["id"], kept["id"])
        self.assertEqual(sum(e[0] == "UPLOAD" for e in self.api.events), 3)

    def test_extra_remote_asset_prevents_publication(self):
        self.publish()
        self.api.release["draft"] = True
        self.api.release["assets"].append({"name": "extra", "id": 999})
        with self.assertRaises(ReleaseError):
            self.publish()
        self.assertTrue(self.api.release["draft"])


class RedirectTests(unittest.TestCase):
    def test_signed_cross_host_redirect_drops_credentials(self):
        req = urllib.request.Request("https://api.github.com/repos/test/assets/1", headers={"Authorization": "Bearer secret"})
        redirected = SafeRedirect().redirect_request(req, io.BytesIO(), 302, "found", {},
                                                     "https://release-assets.githubusercontent.com/file?signature=ok")
        self.assertFalse(redirected.has_header("Authorization"))

    def test_untrusted_or_plain_http_redirect_is_rejected(self):
        req = urllib.request.Request("https://api.github.com/repos/test/assets/1")
        for url in ("https://example.com/file", "http://release-assets.githubusercontent.com/file",
                    "https://api.github.com:8443/file", "https://name:password@api.github.com/file"):
            with self.subTest(url=url), self.assertRaises(ReleaseError):
                SafeRedirect().redirect_request(req, io.BytesIO(), 302, "found", {}, url)


class WorkflowContractTests(unittest.TestCase):
    def test_ubuntu_app_version_is_not_os_release_version(self):
        root = Path(__file__).resolve().parents[2]
        text = (root / ".github/workflows/ubuntu-install-test.yml").read_text(encoding="utf-8")
        self.assertIn("APP_VERSION: ${{ inputs.version }}", text)
        self.assertNotIn("$VERSION", text)
        self.assertNotIn("${VERSION}", text)
        self.assertIn("${APP_VERSION}-1_amd64.deb", text)

    def test_windows_fixed_width_version_is_normalized(self):
        root = Path(__file__).resolve().parents[2]
        text = (root / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn(".VersionInfo.ProductVersion.Trim()", text)


if __name__ == "__main__":
    unittest.main()
