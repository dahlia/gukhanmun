# Gukhanmun: Tests dictionary collection without accounts or network access.
# Copyright (C) 2026–2027  Hong Minhee
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
# GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program.  If not, see <https://www.gnu.org/licenses/>.

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch
import urllib.error
import urllib.request
import zipfile

import collect as c


def button(kind, key="123", month="2026-10"):
    if kind == "stdict":
        return f'''<p>올린 날짜 : {month}</p><a href="javascript:fnDownloadFile('9');">XML 전체 내려받기</a><a href="javascript:fnDownloadFile('{key}');"><img alt="JSON">전체 내려받기</a>'''
    return f'''<div>{month}</div><button onclick="javascript:fnCmdDowndload('{key}');">JSON 전체 내려받기</button>'''


def record(kind, code=1, word="가"):
    value = {"target_code": code, "word_info" if kind == "stdict" else "wordinfo": {"word": word}}
    if kind == "opendict":
        value["senseinfo"] = {"type": "일반어"}
    return value


def archive(path, kind, shards, total=None, date="20261012"):
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as z:
        for endpoint, items in shards:
            stamp = date + (" 00:00:00" if kind == "stdict" else "000000")
            channel = {"item": items, "total": total or len(items), "lastBuildDate": stamp}
            z.writestr(f"123_{endpoint}.json", json.dumps({"channel": channel}, ensure_ascii=False))
    label = "표준국어대사전" if kind == "stdict" else "우리말샘"
    return f"전체 내려받기_{label}_JSON_20261012.zip"


class CollectorTests(unittest.TestCase):
    def test_semantic_discovery_and_ambiguity(self):
        for kind in c.KINDS:
            self.assertEqual(c.discover(kind, button(kind)), {"link_key": "123", "month": "2026-10"})
            for invalid in ["<html>Login</html>", button(kind) + button(kind, "456"), button(kind).replace("JSON", "XML")]:
                with self.assertRaises(c.InvalidDump):
                    c.discover(kind, invalid)

    def test_rsa_padding_capacity_and_login_shapes(self):
        modulus = "f" * 256
        with patch.object(c.secrets, "token_bytes", return_value=b"\x01" * 128):
            encrypted = c.rsa_password("비밀", modulus, "10001")
            payload = "비밀".encode()
            padded = b"\x00\x02" + b"\x01" * (128 - len(payload) - 3) + b"\x00" + payload
            self.assertEqual(encrypted, format(pow(int.from_bytes(padded, "big"), 65537, int(modulus, 16)), "x").zfill(256))
        with self.assertRaises(c.InvalidDump):
            c.rsa_password("x" * 200, modulus, "10001")
        for kind in c.KINDS:
            calls = []
            class Fake:
                def page(self, url, data=None):
                    calls.append((url, data))
                    if "loginForm" in url:
                        return f'<input name="RSAModulus" value="{modulus}"><input name="RSAExponent" value="10001">'
                    return button(kind)
            self.assertEqual(c.login(kind, "synthetic-user", "synthetic-password", Fake())["link_key"], "123")
            posted = [data for _, data in calls if data is not None][0]
            self.assertNotIn("synthetic-password", posted.values())
            self.assertEqual(posted["j_username" if kind == "stdict" else "user_id"], "synthetic-user")

    def test_redirect_origins_and_error_redaction(self):
        session = c.Session("opendict")
        for url in ["http://opendict.korean.go.kr/main", "https://opendict.korean.go.kr.evil.test/", "https://user@opendict.korean.go.kr/", "https://opendict.korean.go.kr:444/"]:
            with self.assertRaises(c.InvalidDump):
                session.open(url)
        request = urllib.request.Request(c.ENDPOINTS["opendict"], data=b"password=private")
        redirect = c.Redirects(session.hosts)
        with self.assertRaises(c.InvalidDump):
            redirect.redirect_request(request, None, 302, "", {}, "https://kdict.korean.go.kr/main")
        error = urllib.error.HTTPError("https://private-secret.test/", 403, "private-secret", {}, None)
        with patch.object(session.opener, "open", side_effect=error):
            with self.assertRaises(c.InvalidDump) as raised:
                session.open(c.ENDPOINTS["opendict"])
        self.assertNotIn("private-secret", str(raised.exception))

    def test_opendict_login_redirect_upgrades_only_known_return_url(self):
        session = c.Session("opendict")
        redirect = c.Redirects(session.hosts)
        listing = c.LISTINGS["opendict"]
        insecure = listing.replace("https://", "http://", 1)
        query = [("loginReq", "new"), ("returnUrl", insecure), ("empty", "")]
        url = "https://kdict.korean.go.kr/login?" + c.urllib.parse.urlencode(query)
        request = urllib.request.Request(listing)
        result = redirect.redirect_request(request, None, 302, "", {}, url)
        self.assertEqual(c.urllib.parse.urlsplit(result.full_url)._replace(query="").geturl(), "https://kdict.korean.go.kr/login")
        self.assertEqual(c.urllib.parse.parse_qsl(c.urllib.parse.urlsplit(result.full_url).query, keep_blank_values=True), [("loginReq", "new"), ("returnUrl", listing), ("empty", "")])
        self.assertEqual(request.full_url, listing)
        # Other routes and return destinations retain their original meaning.
        for source, target in [
            ("https://opendict.korean.go.kr/", url),
            (listing, url.replace("/login?", "/other?")),
            (listing, "https://kdict.korean.go.kr/login?returnUrl=" + c.urllib.parse.quote(listing, safe="")),
            (listing, "https://kdict.korean.go.kr/login?returnUrl=http%3A%2F%2Fexample.test%2F"),
        ]:
            with self.subTest(source=source, target=target):
                result = redirect.redirect_request(urllib.request.Request(source), None, 302, "", {}, target)
                self.assertEqual(result.full_url, target)
        # Normalization must not bypass either redirect security boundary.
        with self.assertRaises(c.InvalidDump):
            redirect.redirect_request(urllib.request.Request(listing, data=b"secret"), None, 302, "", {}, url)
        with self.assertRaises(c.InvalidDump):
            redirect.redirect_request(request, None, 302, "", {}, url.replace("kdict.korean.go.kr", "example.test"))

    def test_connection_diagnostics_and_retry_boundaries(self):
        session = c.Session("opendict")
        url = c.LISTINGS["opendict"] + "?password=private-secret"
        cases = [
            (TimeoutError("private-secret"), "timeout"),
            (c.socket.gaierror("private-secret"), "DNS failure"),
            (c.ssl.SSLError("private-secret"), "TLS failure"),
            (ConnectionResetError("private-secret"), "connection reset"),
            (ConnectionRefusedError("private-secret"), "connection refused"),
            ("private-secret", "transport error"),
        ]
        for reason, category in cases:
            with self.subTest(category=category), patch.object(session.opener, "open", side_effect=urllib.error.URLError(reason)) as opened, patch.object(c.time, "sleep") as sleep:
                with self.assertRaises(c.InvalidDump) as raised:
                    session.open(url, retry=True)
                self.assertEqual(str(raised.exception), f"requesting opendict.korean.go.kr download listing: NIKL connection failed ({category}, attempt 3)")
                self.assertEqual(opened.call_count, 3)
                self.assertEqual(sleep.call_count, 2)
        with patch.object(session.opener, "open", side_effect=TimeoutError("private-secret")) as opened, patch.object(c.time, "sleep") as sleep:
            with self.assertRaisesRegex(c.InvalidDump, "attempt 1"):
                session.open("https://kdict.korean.go.kr/sign/loginProc", {"password": "private-secret"})
            self.assertEqual(opened.call_count, 1)
            sleep.assert_not_called()

    def test_http_diagnostics_keep_status_without_response_material(self):
        session = c.Session("stdict")
        response = Mock()
        error = urllib.error.HTTPError("https://private-secret.test/", 503, "private-secret", {}, response)
        with patch.object(session.opener, "open", side_effect=error) as opened, patch.object(c.time, "sleep"):
            with self.assertRaises(c.InvalidDump) as raised:
                session.open(c.LISTINGS["stdict"], retry=True)
        self.assertEqual(str(raised.exception), "requesting stdict.korean.go.kr download listing: NIKL HTTP request failed (HTTP 503)")
        self.assertEqual(opened.call_count, 3)
        response.read.assert_not_called()
        with patch.object(session.opener, "open", side_effect=urllib.error.URLError("private-secret")):
            with self.assertRaises(c.InvalidDump) as raised:
                session.open("https://stdict.korean.go.kr/private-secret?password=private-secret")
        self.assertNotIn("private-secret", str(raised.exception))

    @unittest.skipIf(c.os.name == "nt", "symlink creation requires elevated Windows privileges")
    def test_trusted_root_alias_and_untrusted_descendant_symlinks(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "root"
            root.mkdir()
            (root / "value.json").write_text("{}")
            alias = Path(temp) / "alias"
            alias.symlink_to(root, target_is_directory=True)
            self.assertEqual(c.read_json(alias / "value.json", root=alias), {})
            (root / "nested").symlink_to(root, target_is_directory=True)
            with self.assertRaises(c.InvalidDump):
                c.read_json(root / "nested/value.json", root=root)

    def test_raw_duplicate_totals_and_conflicting_records(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "source.zip"
            for kind in c.KINDS:
                a = record(kind)
                name = archive(path, kind, [(2, [a, dict(reversed(list(a.items())))])], total=2)
                source = c.validate_archive(path, kind, "123", name)
                self.assertEqual((source["record_count"], source["unique_record_count"], source["duplicate_record_count"]), (2, 1, 1))
                name = archive(path, kind, [(2, [a, record(kind, word="나")])], total=2)
                with self.assertRaisesRegex(c.InvalidDump, "conflicting duplicate"):
                    c.validate_archive(path, kind, "123", name)

    def test_opendict_endpoint_shortfall_and_missing_shards(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "source.zip"
            full = [record("opendict", n) for n in range(1, 50001)]
            # A partial filename endpoint need not equal the raw row count.
            name = archive(path, "opendict", [(50000, full), (50001, [record("opendict", n) for n in range(50001, 50061)])])
            source = c.validate_archive(path, "opendict", "123", name)
            self.assertEqual(source["record_count"] - source["terminal_endpoint"], 59)
            for shards in [[(50000, full)], [(50000, full), (100001, [record("opendict", 50001)])], [(100, [record("opendict")])]]:
                name = archive(path, "opendict", shards)
                with self.assertRaises(c.InvalidDump):
                    c.validate_archive(path, "opendict", "123", name)

    def test_dates_totals_schema_traversal_and_corruption(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "source.zip"
            for kind in c.KINDS:
                name = archive(path, kind, [(1, [record(kind)])], date="20260912")
                source = c.validate_archive(path, kind, "123", name.replace("전체 ", "전체"))
                self.assertEqual(source["archive_date"], "2026-09-12")
                self.assertEqual(source["archive_filename"], name.replace("전체 ", "전체"))
                for malformed in ("20261312", "2026112"):
                    name = archive(path, kind, [(1, [record(kind)])], date=malformed)
                    with self.assertRaisesRegex(c.InvalidDump, "invalid JSON build timestamp"):
                        c.validate_archive(path, kind, "123", name)
                name = archive(path, kind, [(1, [record(kind)])], total=2)
                with self.assertRaisesRegex(c.InvalidDump, "count mismatch"):
                    c.validate_archive(path, kind, "123", name)
                name = archive(path, kind, [(1, [record(kind)])])
                with zipfile.ZipFile(path, "a") as z:
                    z.writestr("../escape.json", "{}")
                with self.assertRaises(c.InvalidDump):
                    c.validate_archive(path, kind, "123", name)
                path.write_bytes(b"<html>Login required</html>")
                with self.assertRaises(zipfile.BadZipFile):
                    c.validate_archive(path, kind, "123", name)
            name = archive(path, "stdict", [(1, [record("stdict")])])
            with patch.object(c, "MAX_MEMBER", 1):
                with self.assertRaises(c.InvalidDump):
                    c.validate_archive(path, "stdict", "123", name)

    def test_reissued_download_identifier_and_mixed_archive_generations(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "source.zip"
            name = archive(path, "stdict", [(1, [record("stdict")])])
            source = c.validate_archive(path, "stdict", "456", name)
            self.assertEqual(source["link_key"], "456")
            self.assertEqual(source["archive_member_key"], "123")
            with zipfile.ZipFile(path, "a") as z:
                z.writestr("456_2.json", json.dumps({"channel": {"item": [record("stdict", 2)], "total": 2, "lastBuildDate": "20261012 00:00:00"}}))
            with self.assertRaisesRegex(c.InvalidDump, "mixed archive"):
                c.validate_archive(path, "stdict", "456", name)

    def test_collect_skips_committed_identity_and_removes_partial_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "collection"
            class Fake:
                def __init__(self, kind): self.kind = kind
                def page(self, url, data=None): return button(self.kind)
                def open(self, *args, **kwargs): raise AssertionError("unchanged source must not download")
            # An unchanged download can have a JSON build date in a different month.
            prior = {"dictionaries": {k: {"link_key": "123", "archive_date": "2026-09-30"} for k in c.KINDS}}
            with patch.dict(c.os.environ, NIKL_USERNAME="synthetic", NIKL_PASSWORD="synthetic"), patch.object(c, "login", side_effect=lambda kind, u, p, s: c.discover(kind, button(kind))):
                result = c.collect(path, prior, sessions=Fake)
                self.assertEqual([v["status"] for v in result["dictionaries"].values()], ["unchanged", "unchanged"])
            path2 = Path(temp) / "failure"
            with patch.dict(c.os.environ, NIKL_USERNAME="synthetic", NIKL_PASSWORD="synthetic"), patch.object(c, "login", side_effect=c.InvalidDump("login failed")):
                with self.assertRaises(c.InvalidDump): c.collect(path2, {}, sessions=Fake)
            self.assertFalse(path2.exists())

    def test_collect_takes_the_build_date_from_the_archive(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "collection"
            response = Mock()
            response.headers.get_filename.return_value = "public.zip"
            response.read.return_value = b""
            session = Mock()
            session.page.side_effect = [button(kind, month="2026-11") for kind in c.KINDS]
            session.open.return_value.__enter__ = Mock(return_value=response)
            session.open.return_value.__exit__ = Mock(return_value=False)
            with patch.dict(c.os.environ, NIKL_USERNAME="private-secret", NIKL_PASSWORD="private-secret"), patch.object(c, "login", return_value={"link_key": "123", "month": "2026-11"}), patch.object(c, "validate_archive", return_value={"archive_date": "2026-10-12"}):
                outcome = c.collect(path, {}, sessions=lambda kind: session)
            for item in outcome["dictionaries"].values():
                self.assertEqual(item["source"]["archive_date"], "2026-10-12")

    def test_prepare_browser_collection_uses_the_official_download_urls(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            downloads = {}
            for kind in c.KINDS:
                filename = archive(directory / f"{kind}.zip", kind, [(1, [record(kind)])])
                downloads[kind] = {
                    "filename": filename, "link_key": "123", "url": c.BROWSER_ENDPOINTS[kind],
                }
            c.prepare_browser_collection(directory, downloads)
            collection = json.loads((directory / "collection.json").read_bytes())
            for kind, item in collection["dictionaries"].items():
                self.assertEqual(item["source"]["source_url"], c.BROWSER_ENDPOINTS[kind])
            downloads["stdict"]["url"] = "https://example.com/download"
            with self.assertRaisesRegex(c.InvalidDump, "unexpected archive download URL"):
                c.prepare_browser_collection(directory, downloads)

    def test_coverage_decisions_are_part_of_the_input_fingerprint(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name in ["Cargo.lock", "Cargo.toml", "mise.toml", "scripts/dictionaries/interface.json"]:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("synthetic")
            coverage = root / "crates/gukhanmun-opendict/data/coverage.tsv"
            coverage.parent.mkdir(parents=True, exist_ok=True)
            coverage.write_text("first decision")
            first = c.input_fingerprint(root)
            coverage.write_text("changed decision")
            self.assertNotEqual(c.input_fingerprint(root), first)

    def test_skip_fingerprint_covers_editorial_and_output_drift(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name in ["Cargo.toml", "Cargo.lock", "mise.toml", "scripts/dictionaries/interface.json", "crates/gukhanmun-stdict/src/extract.rs", "crates/gukhanmun-stdict/data/defaults.tsv"]:
                path = root / name; path.parent.mkdir(parents=True, exist_ok=True); path.write_text("synthetic")
            base = root / "crates/gukhanmun-stdict/data"
            outputs = {}
            for name in c.FILES["stdict"]:
                (base / name).write_text("hanja\thangul\n甲\t갑\n")
                outputs[name] = {"sha256": c.sha_file(base / name)}
            source = {"version": 1, "dictionary": "stdict", "inputs_sha256": c.input_fingerprint(root), "outputs": outputs, "archive_sha256": "a" * 64, "link_key": "123", "archive_date": "2026-10-12"}
            (base / "source.json").write_bytes(c.json_bytes(source))
            (base / "metadata.json").write_bytes(c.json_bytes({"source": "stdict-json-20261012", "build_date": "2026-10-12T00:00:00Z"}))
            self.assertIn("stdict", c.state(root)["dictionaries"])
            (base / "stdict.tsv").write_text("modified by human")
            self.assertNotIn("stdict", c.state(root)["dictionaries"])
            (base / "stdict.tsv").write_text("hanja\thangul\n甲\t갑\n")
            (base / "defaults.tsv").write_text("changed decision")
            self.assertNotIn("stdict", c.state(root)["dictionaries"])


if __name__ == "__main__":
    unittest.main()
