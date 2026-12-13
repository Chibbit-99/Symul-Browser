#!/usr/bin/python3 -I
"""Synthetic tests: no GitHub, real installation, or system changes."""
from contextlib import nullcontext, contextmanager, redirect_stdout
from copy import deepcopy
from email.message import Message
from email.utils import formatdate
from hashlib import sha256
import fcntl
import io
import os
import json
from pathlib import Path
import re
import runpy
import stat
import subprocess
import sys
from types import SimpleNamespace as NS
import unittest
from unittest.mock import Mock, patch
from urllib.error import HTTPError
from urllib.request import Request

SOURCE = Path(sys.argv.pop(1)) if len(sys.argv) > 1 else Path(__file__).with_name("symul-first-use.py")
LOADED = runpy.run_path(str(SOURCE))
M = LOADED["stage"].__globals__
ORIGINAL_CONFIRM = M["confirm_preview"]
ORIGINAL_EXISTING = M["existing"]
ORIGINAL_LOCK = M["first_use_lock"]
STABLE = "v0.1.0-debian13-x64"
PREVIEW = "v0.2.0-debian13-x64"
COMMIT = "f3a5" * 10


class File:
    def __init__(self, v, store):
        self.v = v
        self.store = store

    def __truediv__(self, key):
        return File(f"{self.v}/{key}", self.store)

    def __str__(self):
        return self.v

    def __eq__(self, other):
        return isinstance(other, File) and self.v == other.v

    @property
    def name(self):
        return self.v.rsplit("/", 1)[-1]

    @property
    def parent(self):
        return File(self.v.rsplit("/", 1)[0], self.store)

    def read_bytes(self):
        return self.store[self.v]

    @contextmanager
    def open(self, mode):
        assert mode == "xb" and self.v not in self.store
        with io.BytesIO() as f:
            yield f
            self.store[self.v] = f.getvalue()

    def mkdir(self, **_):
        pass

    def lstat(self):
        return NS(st_mode=stat.S_IFDIR | 0o700, st_uid=2345)


def make_release(tag, release_id, prerelease):
    version = tag.split("-")[0][1:]
    archive = f"symul-{version}-linux-x86_64-{COMMIT[:12]}.tar.gz"
    files = {
        "build.json": json.dumps({"commit": COMMIT, "version": version, "platform": "debian-13",
                                 "architecture": "x86_64", "schema": 1, "mode": "manual"}).encode(),
        "install.sh": b"only a placeholder",
        M["NATIVE"]: b"stub executable",
        archive: b"stub large asset",
    }
    assets = [{"name": name, "state": "uploaded", "size": len(data),
               "digest": "sha256:" + sha256(data).hexdigest(),
               "browser_download_url": M["DOWNLOAD"] + tag + "/" + name}
              for name, data in files.items()]
    return {"id": release_id, "tag_name": tag, "published_at": "2026-12-11T02:00:00Z",
            "draft": False, "prerelease": prerelease, "assets": assets}, files


class Delivery(unittest.TestCase):
    def setUp(self):
        self.files = {}
        self.base = File("/owned/symul", self.files)
        self.home = File("/owned/home", self.files)
        self.deskt = File("/owned/applications/symul.desktop", self.files)
        self.scratch = File("/scratch", self.files)
        self.source = self.base / M["BOOTSTRAP"]
        self.launcher = self.base / M["NATIVE"]
        self.pending = str(self.base / M["PENDING"])
        self.stock = False
        self.calls = []
        self.api_calls = []
        self.requests = []
        self.remote = {}
        self.records = {}
        self.tags = {}
        for tag, rid, pre in ((STABLE, 1, False), (PREVIEW, 2, True)):
            record, data = make_release(tag, rid, pre)
            self.remote.update((M["DOWNLOAD"] + tag + "/" + n, v) for n, v in data.items())
            self.records[tag] = record
            self.tags[tag] = {"ref": f"refs/tags/{tag}",
                              "object": {"type": "commit", "sha": COMMIT}}
        self.feed = deepcopy(list(self.records.values()))
        self.patch = patch.dict(M, {
            "get": self.get, "api": self.api, "read_small": self.read_small,
            "write_new": self.write_new, "existing": self.existing, "Path": self.path,
            "confirm_preview": self.confirm_preview,
            "tempfile": NS(TemporaryDirectory=lambda **_: self.temporary()),
            "subprocess": NS(run=self.run_command, DEVNULL=subprocess.DEVNULL),
            "os": NS(path=NS(lexists=lambda p: str(p) in self.files), getuid=lambda: 2345),
            "paths": lambda: (self.home, self.base, self.deskt),
            "first_use_lock": lambda _: nullcontext(),
            "regular": lambda p: str(p) in self.files or None,
        })
        self.patch.start()
        self.addCleanup(self.patch.stop)
        self.printing = redirect_stdout(io.StringIO())
        self.printing.__enter__()
        self.addCleanup(self.printing.__exit__, None, None, None)

    def path(self, value):
        return File(value, self.files)

    def api(self, suffix):
        self.api_calls.append(suffix)
        if suffix == "/releases?per_page=100&page=1":
            return self.feed
        if suffix.startswith("/releases/tags/"):
            return self.records[suffix.rsplit("/", 1)[-1]]
        if suffix.startswith("/git/ref/tags/"):
            return self.tags[suffix.rsplit("/", 1)[-1]]
        raise AssertionError(suffix)

    def get(self, url):
        self.requests.append(url)
        return io.BytesIO(self.remote[url])

    def read_small(self, p):
        return self.files.get(str(p))

    def write_new(self, p, data):
        self.assertNotIn(str(p), self.files)
        self.files[str(p)] = data

    def confirm_preview(self, tag):
        self.assertEqual(tag, PREVIEW)
        self.assertFalse(self.requests)

    def existing(self, _):
        return self.launcher if self.stock else None

    @contextmanager
    def temporary(self):
        try:
            yield "/scratch"
        finally:
            for p in list(self.files):
                if p.startswith("/scratch/"):
                    del self.files[p]

    def run_command(self, args, **kwargs):
        self.calls.append(args)
        self.assertTrue(kwargs["check"])
        if args[0] == "/bin/sh":
            self.assertEqual(args[1:3], ["/scratch/install.sh", "install"])
            self.assertIn(self.pending, self.files)
            self.assertEqual(args[args.index("--source-commit")+1], COMMIT)
            self.assertTrue(re.fullmatch(r"[0-9a-f]{64}", args[args.index("--sha256")+1]))
            self.assertEqual(len([x for x in self.files if x.startswith("/scratch/")]), 4)
            self.stock = True
        else:
            self.assertEqual(args, [str(self.launcher), "--installed"])

    def stage(self, preview=False):
        self.assertEqual(M["stage"](self.home, self.base, preview), self.launcher)

    def test_setup_writes_launcher_and_shortcut_without_metadata_assets_or_subprocess(self):
        incoming = self.path("/downloaded.py")
        self.files[str(incoming)] = b"reviewed helper"
        M["setup"](incoming)
        M["setup"](incoming)
        self.assertEqual(self.files[str(self.source)], b"reviewed helper")
        self.assertIn(b"Terminal=true", self.files[str(self.deskt)])
        self.assertIn(b"Name=Install prerelease (unstable)", self.files[str(self.deskt)])
        self.assertNotIn(self.pending, self.files)
        self.assertEqual(self.requests + self.api_calls + self.calls, [])

    def test_existing_foreign_shortcut_is_not_replaced_even_before_writing_frontend(self):
        incoming = self.path("/downloaded.py")
        self.files.update({str(incoming): b"reviewed helper", str(self.deskt): b"other app"})
        with self.assertRaisesRegex(ValueError, "different contents"):
            M["setup"](incoming)
        self.assertNotIn(str(self.source), self.files)
        self.assertEqual(self.requests + self.api_calls + self.calls, [])

    def test_existing_selection_setup_does_not_touch_stock_shortcut_or_network(self):
        self.stock = True
        self.files[str(self.deskt)] = b"native launcher shortcut"
        M["setup"](self.path("/downloaded.py"))
        self.assertEqual(self.files, {str(self.deskt): b"native launcher shortcut"})
        self.assertEqual(self.requests + self.api_calls, [])

    def test_default_chooses_stable_not_higher_prerelease(self):
        self.files[str(self.source)] = b"small helper"
        with patch.object(sys, "stdin", NS(isatty=lambda: True)), patch("builtins.input", return_value=""):
            M["open_browser"](False, self.source)
        self.assertEqual(len(self.requests), 4)
        self.assertTrue(all(STABLE in url for url in self.requests))
        self.assertEqual(len(self.calls), 2)

    def test_numeric_version_ordering_selects_0_10_over_0_9(self):
        for v in ("0.9.0", "0.10.0"):
            item, _ = make_release(f"v{v}-debian13-x64", 3, False)
            self.feed.insert(0, item)
        self.assertEqual(M["latest_release"](False)[0], "v0.10.0-debian13-x64")
        self.assertFalse(self.requests)

    def test_visible_channel_cancel_writes_no_receipt_and_fetches_no_metadata_or_assets(self):
        self.files[str(self.source)] = b"small helper"
        with patch.object(sys, "stdin", NS(isatty=lambda: True)), patch("builtins.input", return_value="Q"):
            with self.assertRaisesRegex(ValueError, "cancelled"):
                M["open_browser"](False, self.source)
        self.assertEqual(self.requests + self.api_calls + self.calls, [])
        self.assertNotIn(self.pending, self.files)

    def test_prerelease_menu_then_separate_warning_confirmation(self):
        self.files[str(self.source)] = b"small helper"
        original_confirm = ORIGINAL_CONFIRM
        with patch.dict(M, {"confirm_preview": original_confirm}), patch("builtins.input", side_effect=["2", "PRERELEASE"]), patch.object(sys, "stdin", NS(isatty=lambda: True)):
            M["open_browser"](False, self.source)
        self.assertEqual(len(self.requests), 4)
        self.assertTrue(all(PREVIEW in url for url in self.requests))

    def test_declining_warning_does_not_fetch_even_the_build_receipt(self):
        self.files[str(self.source)] = b"small helper"
        original_confirm = ORIGINAL_CONFIRM
        with patch.dict(M, {"confirm_preview": original_confirm}), patch("builtins.input", side_effect=["2", "no"]), patch.object(sys, "stdin", NS(isatty=lambda: True)):
            with self.assertRaisesRegex(ValueError, "Prerelease installation was cancelled"):
                M["open_browser"](False, self.source)
        self.assertEqual(self.requests + self.calls, [])
        self.assertNotIn(self.pending, self.files)

    def test_already_initialized_stays_offline_without_prompt_and_preview_cannot_replace(self):
        self.stock = True
        self.files[str(self.source)] = b"small helper"
        with patch.dict(M, {"choose_channel": Mock(side_effect=AssertionError("prompt"))}):
            M["open_browser"](False, self.source)
            with self.assertRaisesRegex(ValueError, "already has a browser selection"):
                M["open_browser"](True, self.source)
        self.assertEqual(self.requests + self.api_calls, [])
        self.assertEqual(self.calls, [[str(self.launcher), "--installed"]])

    def test_failed_first_native_start_retries_offline_without_replacing_selection(self):
        self.files[str(self.source)] = b"small helper"
        bootstrap = b"verified native Desktop Entry"
        first_build = str(self.base / "first-build")
        def first_start(args, **kwargs):
            self.run_command(args, **kwargs)
            if args[0] == "/bin/sh":
                # Model the stock installer writing its first-build receipt and
                # replacing the same desktop ID before any browser launch.
                self.files[first_build] = COMMIT.encode()
                self.files[str(self.deskt)] = bootstrap
            else:
                raise subprocess.CalledProcessError(12, "native first start")
        with patch.dict(M, {"subprocess": NS(run=first_start, DEVNULL=subprocess.DEVNULL),
                            "choose_channel": lambda: False}):
            with self.assertRaises(subprocess.CalledProcessError):
                M["open_browser"](False, self.source)
        self.assertEqual(self.files[first_build], COMMIT.encode())
        self.assertNotIn(str(self.base / "installed-selection"), self.files)
        self.assertEqual(self.files[str(self.deskt)], bootstrap)
        requests, lookups = self.requests.copy(), self.api_calls.copy()
        no_retry = Mock(side_effect=AssertionError("native retry must not stage"))
        with patch.dict(M, {"stage": no_retry, "choose_channel": no_retry}):
            M["open_browser"](False, self.source)
        self.assertEqual(self.requests, requests)
        self.assertEqual(self.api_calls, lookups)
        self.assertEqual(self.files[first_build], COMMIT.encode())
        self.assertEqual(self.files[str(self.deskt)], bootstrap)
        self.assertEqual(self.calls[-1], [str(self.launcher), "--installed"])

    def test_newer_release_does_not_reopen_channel_after_stock_shortcut_takes_over(self):
        self.stock = True
        self.files[str(self.source)] = b"small helper"
        self.feed.insert(0, make_release("v1.2.3-debian13-x64", 3, False)[0])
        with patch.dict(M, {"choose_channel": Mock(side_effect=AssertionError("unexpected menu"))}):
            M["open_browser"](False, self.source)
        self.assertEqual(self.requests + self.api_calls, [])
        self.assertEqual(self.calls, [[str(self.launcher), "--installed"]])

    def test_draft_or_absent_release_downloads_nothing(self):
        self.feed[0]["draft"] = True
        with self.assertRaisesRegex(ValueError, "No published"):
            self.stage()
        self.assertFalse(self.requests)
        self.assertNotIn(self.pending, self.files)

    def test_selected_feed_entry_must_match_current_published_detail(self):
        self.records[STABLE]["id"] = 999
        with self.assertRaisesRegex(ValueError, "identity changed"):
            self.stage()
        self.assertFalse(self.requests)

    def test_invalid_build_tag_linkage_stops_before_any_executable_or_archive(self):
        self.tags[STABLE]["object"]["sha"] = "0" * 40
        with self.assertRaisesRegex(ValueError, "tag does not identify"):
            self.stage()
        self.assertEqual([u.rsplit("/", 1)[-1] for u in self.requests], ["build.json"])
        self.assertFalse(self.calls)

    def test_same_name_branch_or_wrong_git_object_type_cannot_authenticate_release(self):
        old = deepcopy(self.tags[STABLE])
        for bad in ({"ref": f"refs/heads/{STABLE}", "object": old["object"]},
                    {"ref": old["ref"], "object": {"type": "tag", "sha": COMMIT}}):
            with self.subTest(ref=bad):
                self.tags[STABLE] = bad
                with self.assertRaisesRegex(ValueError, "exact GitHub release tag"):
                    self.stage()
        self.assertEqual(self.api_calls.count(f"/git/ref/tags/{STABLE}"), 2)
        self.assertTrue(all(not url.startswith("/commits/") for url in self.api_calls))
        self.assertEqual([u.rsplit("/", 1)[-1] for u in self.requests], ["build.json", "build.json"])
        self.assertFalse(self.calls)
        self.assertNotIn(self.pending, self.files)

    def test_digest_mismatch_never_runs_or_records_an_install(self):
        archive_url = self.records[STABLE]["assets"][-1]["browser_download_url"]
        self.remote[archive_url] = b"x" * len(self.remote[archive_url])
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            self.stage()
        self.assertFalse(self.calls)
        self.assertNotIn(self.pending, self.files)

    def test_asset_duplicate_or_wrong_host_is_not_downloaded(self):
        item = self.records[STABLE]["assets"][1]
        for corrupt in ("duplicate", "host"):
            with self.subTest(corrupt=corrupt):
                if corrupt == "duplicate":
                    self.records[STABLE]["assets"].append(item)
                else:
                    self.records[STABLE]["assets"].pop()
                    item["browser_download_url"] = "https://unknown.test/install.sh"
                with self.assertRaises(ValueError):
                    self.stage()
        self.assertTrue(all(url.endswith("/build.json") for url in self.requests))
        self.assertFalse(self.calls)

    def test_interruption_retries_only_exact_same_release_and_bytes(self):
        def fail(*_, **__):
            raise subprocess.CalledProcessError(17, "stock installer")
        with patch.dict(M, {"subprocess": NS(run=fail, DEVNULL=subprocess.DEVNULL)}):
            with self.assertRaises(subprocess.CalledProcessError):
                self.stage()
        pinned = self.files[self.pending]
        self.feed.clear()
        asset = self.records[STABLE]["assets"][1]
        saved = asset["digest"]
        asset["digest"] = "sha256:" + "f"*64
        with self.assertRaisesRegex(ValueError, "pinned installation assets changed"):
            self.stage()
        self.assertEqual(self.files[self.pending], pinned)
        asset["digest"] = saved
        self.stage()
        self.assertEqual(self.files[self.pending], pinned)

    def test_unexplained_partial_install_or_wrong_retry_channel_cannot_touch_network(self):
        self.files[str(self.base / M["NATIVE"])] = b"unexplained launcher"
        with self.assertRaisesRegex(ValueError, "without a first-use receipt"):
            self.stage()
        self.files[self.pending] = json.dumps({"tag": PREVIEW, "prerelease": True, "release_id": 2}).encode()
        with self.assertRaisesRegex(ValueError, "original release channel"):
            self.stage()
        self.assertEqual(self.requests + self.api_calls + self.calls, [])

    def test_real_existing_guard_rejects_missing_launcher_without_falling_through(self):
        self.files[str(self.base / "installed-selection")] = b"existing user selection"
        with patch.dict(M, {"existing": ORIGINAL_EXISTING}):
            with self.assertRaisesRegex(ValueError, "no usable native launcher"):
                M["existing"](self.base)
        self.assertEqual(self.requests + self.api_calls + self.calls, [])

    def test_protected_first_use_lock_rejects_contention_before_the_install_body(self):
        params = []
        def opened(path, flags, mode):
            params.append((str(path), flags, mode))
            return 17
        def refuse_lock(handle, flags):
            self.assertEqual(handle, temp)
            self.assertEqual(flags, fcntl.LOCK_EX | fcntl.LOCK_NB)
            raise BlockingIOError()
        temp = NS(fileno=lambda: 17)
        fake_os = NS(**{key: getattr(os, key) for key in
                       ("O_CREAT", "O_RDWR", "O_NOFOLLOW", "O_NONBLOCK", "O_CLOEXEC")})
        fake_os.open = opened
        fake_os.fdopen = lambda fd, mode: nullcontext(temp)
        fake_os.fstat = lambda fd: NS(st_mode=stat.S_IFREG | 0o600, st_uid=2345, st_nlink=1)
        fake_os.getuid = lambda: 2345
        with patch.dict(M, {"os": fake_os, "fcntl": NS(flock=refuse_lock,
                        LOCK_EX=fcntl.LOCK_EX, LOCK_NB=fcntl.LOCK_NB)}):
            with self.assertRaisesRegex(ValueError, "Another Symul launcher"):
                with ORIGINAL_LOCK(self.base):
                    self.fail("Contended first-use lock reached the install body")
        self.assertEqual(params, [(str(self.base / ".first-use.lock"),
                                  os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
                                  0o600)])

    def test_official_cdn_only_and_never_a_redirect_for_release_metadata(self):
        handler = M["AssetRedirect"]()
        target = "https://release-assets.githubusercontent.com/test"
        request = Request(M["DOWNLOAD"] + STABLE + "/build.json")
        self.assertEqual(handler.redirect_request(request, None, 302, "", {}, target).full_url, target)
        for bad in ("https://outside.example.test/file", target.replace("https:", "http:"),
                    target + "#foo", "https://release-assets.githubusercontent.com@outside.test/"):
            with self.assertRaisesRegex(ValueError, "redirect"):
                handler.redirect_request(request, None, 302, "", {}, bad)
        with self.assertRaisesRegex(ValueError, "redirect"):
            handler.redirect_request(Request(M["API"]), None, 302, "", {}, target)


class ReleaseHttpDiagnostics(unittest.TestCase):
    def response(self, status, **headers):
        h = Message()
        for name, value in headers.items():
            h[name.replace("_", "-")] = value
        return HTTPError("https://example.invalid/private-redirect?secret=never", status,
                         "arbitrary origin reason", h, io.BytesIO(b"Do not read or show this error body."))

    def diagnostic(self, stage, status, **headers):
        response = self.response(status, **headers)
        error = M["release_http_error"](stage, response, now=1000)
        self.assertEqual(response.fp.tell(), 0)
        self.assertNotRegex(str(error), r"example\.invalid|secret|arbitrary|error body")
        return str(error)

    def test_known_rate_limit_and_bounded_reset(self):
        self.assertEqual(self.diagnostic("release-list-api", 403, X_RateLimit_Remaining="0", X_RateLimit_Reset="1065"),
                         "HTTP Error 403: release-list-api (rate-limit-primary). Wait 65 seconds before trying again.")
        self.assertEqual(self.diagnostic("release-tag-ref-api", 403, X_RateLimit_Remaining="0", X_RateLimit_Reset="9999999999"),
                         "HTTP Error 403: release-tag-ref-api (rate-limit-primary). Try again later.")

    def test_plain_forbidden_does_not_claim_rate_limit(self):
        for message in (
                self.diagnostic("release-tag-api", 403),
                self.diagnostic("release-tag-api", 403, X_RateLimit_Remaining="9", Retry_After="not a date?secret!")):
            self.assertEqual(message, "HTTP Error 403: release-tag-api (forbidden-unclassified).")
        self.assertEqual(self.diagnostic("release-manifest-asset", 403, X_RateLimit_Remaining="0"),
                         "HTTP Error 403: release-manifest-asset (forbidden-unclassified).")

    def test_retry_after_signal_from_throttling_or_maintenance(self):
        self.assertEqual(self.diagnostic("release-list-api", 403, Retry_After="12"),
                         "HTTP Error 403: release-list-api (retry-after-requested). Wait 12 seconds before trying again.")
        self.assertEqual(self.diagnostic("release-tag-api", 429),
                         "HTTP Error 429: release-tag-api (rate-limited). Try again later.")
        self.assertEqual(self.diagnostic("release-manifest-asset", 503, Retry_After=formatdate(1013, usegmt=True)),
                         "HTTP Error 503: release-manifest-asset (retry-after-requested). Wait 13 seconds before trying again.")
        self.assertEqual(self.diagnostic("release-package-asset", 403, Retry_After="9999999999"),
                         "HTTP Error 403: release-package-asset (forbidden-unclassified).")

    def test_error_stops_after_original_request_and_reports_only_fixed_stages(self):
        for path, category in (
                ("/releases?per_page=100&page=1", "release-list-api"),
                ("/releases/tags/v0.0.2-linux-universal", "release-tag-api"),
                ("/git/ref/tags/v0.0.2-linux-universal", "release-tag-ref-api")):
            get = Mock(side_effect=self.response(403))
            with self.subTest(path=path), patch.dict(M, {"get": get}), self.assertRaisesRegex(ValueError, category):
                M["api"](path)
            get.assert_called_once_with(M["API"] + path)
        for name, category in (
                ("linux-universal.json", "release-manifest-asset"),
                ("ubuntu-26.04-producer.json", "release-producer-asset"),
                ("ubuntu-26.04-acceptance.json", "release-acceptance-asset"),
                ("symul-0.0.2-ubuntu-26.04-amd64.deb", "release-package-asset")):
            get = Mock(side_effect=self.response(403))
            target = File("/opaque/" + name, {})
            with (self.subTest(asset=name), patch.dict(M, {"get": get}), redirect_stdout(io.StringIO()),
                  self.assertRaisesRegex(ValueError, category)):
                M["download"](("https://example.invalid/private", 1, "sha256:" + "a" * 64), target)
            get.assert_called_once_with("https://example.invalid/private")
            self.assertFalse(target.store)


if __name__ == "__main__":
    unittest.main()
