"""tools/ci/doctest_crates.py: sorted workspace crates whose lib doctest is not false."""
import contextlib
import io
import json
import subprocess
import sys
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from tools.ci import doctest_crates  # noqa: E402


def package(name, targets, package_id=None):
    return {"name": name, "id": package_id or f"path+file:///{name}#1.0.0",
            "targets": targets}


def lib(doctest_marker="missing", **extra):
    target = {"name": "the_lib", "kind": ["lib"], "crate_types": ["lib"]}
    if doctest_marker != "missing":
        target["doctest"] = doctest_marker
    target.update(extra)
    return target


def metadata(*packages, members=None):
    return {"packages": list(packages),
            "workspace_members": [p["id"] for p in packages] if members is None else members}


# The five crates wave-2 W2-10 proved have zero doctests (`cargo test --doc
# -- --list` = 0); with doctest=false they must never be listed.
ZERO_DOCTEST = ("horizon-protocol", "horizon-core", "horizon-client-core",
                "horizon-items", "horizon-command")


class CratesWithDoctestsTests(unittest.TestCase):
    def test_lists_only_workspace_libs_whose_doctest_is_not_false_sorted(self):
        document = metadata(
            package("zeta", [lib(True)]),
            package("alpha", [lib(True)]),
            package("off", [lib(False)]),
            # An asset crate whose doctest would be enabled if it were a member:
            # outside the workspace, it must not appear.
            package("dependency", [lib(True)]),
            members=None,
        )
        # Restrict membership: "dependency" is a resolved dependency, not a member.
        document["workspace_members"] = [p["id"] for p in document["packages"] if p["name"] != "dependency"]
        self.assertEqual(doctest_crates.crates_with_doctests(document), ["alpha", "zeta"])

    def test_the_proven_zero_doctest_five_are_not_listed(self):
        document = metadata(*[package(name, [lib(False)]) for name in ZERO_DOCTEST],
                            package("with-doctests", [lib(True)]))
        self.assertEqual(doctest_crates.crates_with_doctests(document), ["with-doctests"])

    def test_a_missing_doctest_flag_counts_as_enabled_and_bin_only_crates_are_skipped(self):
        document = metadata(
            package("defaulted", [lib()]),  # no doctest key: != false
            package("proc", [{"name": "m", "kind": ["proc-macro"], "crate_types": ["proc-macro"]}]),
            package("bin-only", [{"name": "b", "kind": ["bin"], "crate_types": ["bin"], "doctest": True}]),
            package("no-targets", []),
        )
        self.assertEqual(doctest_crates.crates_with_doctests(document), ["defaulted", "proc"])

    def test_duplicate_names_collapse(self):
        one = package("same", [lib(True)])
        two = package("same", [lib(True)], package_id="path+file:///same#2.0.0")
        self.assertEqual(doctest_crates.crates_with_doctests(metadata(one, two)), ["same"])

    def test_malformed_metadata_is_rejected(self):
        for document in (None, [], {}, {"packages": []},
                         {"workspace_members": []},
                         {"packages": [], "workspace_members": ["missing-id"]},
                         metadata(package("", [lib(True)]))):
            with self.subTest(document=document):
                with self.assertRaises(ValueError):
                    doctest_crates.crates_with_doctests(document)


class LoadMetadataTests(unittest.TestCase):
    def test_runs_cargo_metadata_format_version_1(self):
        seen = {}

        def fake_run(command, **kwargs):
            seen["command"] = command
            seen["kwargs"] = kwargs
            return subprocess.CompletedProcess(command, 0, stdout='{"packages": [], "workspace_members": []}')

        with mock.patch.object(doctest_crates.subprocess, "run", fake_run):
            document = doctest_crates.load_metadata("/repo/Cargo.toml")
        self.assertEqual(seen["command"],
                         ["cargo", "metadata", "--format-version", "1",
                          "--manifest-path", "/repo/Cargo.toml"])
        self.assertTrue(seen["kwargs"]["check"])
        self.assertEqual(document, {"packages": [], "workspace_members": []})

    def test_cargo_failures_become_metadata_errors(self):
        def failing(command, **kwargs):
            raise subprocess.CalledProcessError(101, command, stderr="no manifest\n")

        with mock.patch.object(doctest_crates.subprocess, "run", failing):
            with self.assertRaises(doctest_crates.MetadataError):
                doctest_crates.load_metadata()
        with mock.patch.object(doctest_crates.subprocess, "run",
                               side_effect=FileNotFoundError()):
            with self.assertRaises(doctest_crates.MetadataError):
                doctest_crates.load_metadata()
        with mock.patch.object(doctest_crates.subprocess, "run",
                               return_value=subprocess.CompletedProcess([], 0, stdout="not json")):
            with self.assertRaises(doctest_crates.MetadataError):
                doctest_crates.load_metadata()


class MainTests(unittest.TestCase):
    def run_main(self, loader, argv=()):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = doctest_crates.main(list(argv), loader=loader)
        return status, out.getvalue(), err.getvalue()

    def test_main_prints_one_deterministic_json_line_and_passes_the_manifest_path(self):
        document = metadata(package("b", [lib(True)]), package("a", [lib(True)]),
                            package("off", [lib(False)]))
        seen = []

        def loader(manifest_path):
            seen.append(manifest_path)
            return document

        status, out, err = self.run_main(loader, ["--manifest-path", "some/Cargo.toml"])
        self.assertEqual((status, err), (0, ""))
        self.assertEqual(out, json.dumps(["a", "b"]) + "\n")
        self.assertEqual(seen, ["some/Cargo.toml"])

    def test_main_exits_1_without_json_when_metadata_cannot_be_loaded(self):
        def loader(_path):
            raise doctest_crates.MetadataError("cargo metadata failed (exit 101)")

        status, out, err = self.run_main(loader)
        self.assertEqual(status, 1)
        self.assertEqual(out, "")
        self.assertIn("cargo metadata failed", err)


if __name__ == "__main__":
    unittest.main()
