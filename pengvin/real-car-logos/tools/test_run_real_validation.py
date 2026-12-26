#!/usr/bin/env python3
"""Synthetic-only dry-run tests for run_real_validation.sh."""

import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("run_real_validation.sh")
LANGUAGES = [
    "english",
    "french",
    "italian",
    "german",
    "spanish",
    "mexican_spanish",
    "brazilian_portuguese",
    "polish",
    "russian",
    "japanese",
    "korean",
    "simplified_chinese",
    "traditional_chinese",
]


class ValidationScriptTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.game = self.root / "synthetic-game"
        self.data = self.root / "isolated-data"
        self.game.mkdir()
        self.data.mkdir()
        self.pak = self.root / "synthetic-logos.pak"
        self.pack = self.make_pack(self.pak)
        (self.game / "game_scarlett_master.exe").write_text("not executed", encoding="utf-8")
        self.fake_bin = self.root / "fake-bin"
        self.fake_bin.mkdir()
        self.cargo_log = self.root / "cargo-invocations"
        self.fake_cargo = self.fake_bin / "cargo"
        self.fake_cargo.write_text(
            "#!/bin/sh\n"
            "printf '%s\\n' \"$*\" >>\"$FAKE_CARGO_LOG\"\n"
            "case \"$*\" in\n"
            "  *'--ignored build'*) python3 -c 'import json,pathlib,sys; p=pathlib.Path(sys.argv[1]); p.parent.mkdir(parents=True,exist_ok=True); p.write_text(json.dumps({\"patches\":[{\"bytes\":1} for _ in range(39)]}))' \"$REAL_CAR_LOGOS_DATA/patches/list.json\"; printf 'synthetic build\\n' ;;\n"
            "  *'--ignored every'*) printf '1057 entries, 4321 zlib reads, 559 pictures\\n' ;;\n"
            "  *) printf 'unexpected synthetic cargo invocation\\n' >&2; exit 9 ;;\n"
            "esac\n",
            encoding="utf-8",
        )
        self.fake_cargo.chmod(0o755)
        self.counter = 0

    def tearDown(self):
        self.temp.cleanup()

    def make_pack(self, path, plans=39, entries=1057, pictures=559, languages=None):
        patches = [
            {"out": f"patch-{index}.carpatch", "archive": f"archive-{index}.rpf", "entries": [], "places": None}
            for index in range(plans)
        ]
        if patches:
            patches[0]["entries"] = [{"name": f"entry-{index}"} for index in range(entries)]
            patches[-1]["places"] = [[index, 1] for index in range(pictures)]
        value = {"patches": patches, "languages": LANGUAGES if languages is None else languages}
        encoded = json.dumps(value).encode("utf-8")
        path.write_bytes(b"LOGOPAK1" + struct.pack("<Q", len(encoded)) + encoded)
        return value

    def output(self):
        self.counter += 1
        return self.root / f"output-{self.counter}"

    def environment(self):
        return {
            "PATH": f"{self.fake_bin}{os.pathsep}{os.environ['PATH']}",
            "HOME": str(self.root),
            "LC_ALL": "C",
            "REAL_CAR_LOGOS_GAME": str(self.game),
            "REAL_CAR_LOGOS_PAK": str(self.pak),
            "REAL_CAR_LOGOS_DATA": str(self.data),
            "FAKE_CARGO_LOG": str(self.cargo_log),
        }

    def invoke(self, output=None, extra=(), env=None):
        command = ["bash", str(SCRIPT)]
        if output is not None:
            command += ["--output", str(output)]
        command += list(extra)
        return subprocess.run(command, env=self.environment() if env is None else env, text=True, capture_output=True)

    def test_dry_run_needs_all_paths_and_explicit_output_but_never_runs_cargo(self):
        result = self.invoke(self.output(), ["--dry-run"])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.cargo_log.exists(), "dry-run invoked cargo")
        self.assertIn("DRY RUN", result.stdout)
        commands = (self.root / "output-1" / "commands.txt").read_text(encoding="utf-8")
        self.assertIn(f"cd {SCRIPT.parent.parent}\n", commands)

    def test_output_option_is_required(self):
        result = self.invoke(extra=["--dry-run"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("--output", result.stderr)

    def test_unset_required_environment_is_rejected_before_any_test(self):
        for name in ["REAL_CAR_LOGOS_GAME", "REAL_CAR_LOGOS_PAK", "REAL_CAR_LOGOS_DATA"]:
            with self.subTest(name=name):
                env = self.environment()
                del env[name]
                result = self.invoke(self.output(), ["--dry-run"], env)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(name, result.stderr)
                self.assertFalse(self.cargo_log.exists())

    def test_missing_input_paths_are_rejected(self):
        cases = ["REAL_CAR_LOGOS_GAME", "REAL_CAR_LOGOS_PAK", "REAL_CAR_LOGOS_DATA"]
        for name in cases:
            with self.subTest(name=name):
                env = self.environment()
                env[name] = str(self.root / f"missing-{name}")
                result = self.invoke(self.output(), ["--dry-run"], env)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(name, result.stderr)

    def test_active_mod_deployment_data_and_output_paths_are_rejected(self):
        active = self.root / "active" / "mods" / ".pengvin" / "data" / "real-car-logos"
        active.mkdir(parents=True)
        env = self.environment()
        env["REAL_CAR_LOGOS_DATA"] = str(active)
        result = self.invoke(self.output(), ["--dry-run"], env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("active deployment", result.stderr)
        active_output = self.root / "active" / "mods" / "real-car-logos-output"
        result = self.invoke(active_output, ["--dry-run"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("active deployment", result.stderr)
        self.assertFalse(active_output.exists())

    def test_build_data_cannot_be_inside_the_read_only_game(self):
        inside = self.game / "generated-data"
        inside.mkdir()
        env = self.environment()
        env["REAL_CAR_LOGOS_DATA"] = str(inside)
        result = self.invoke(self.output(), ["--dry-run"], env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("game folder", result.stderr)

    def test_build_data_cannot_contain_the_read_only_game(self):
        container = self.root / "data-parent"
        game = container / "game"
        game.mkdir(parents=True)
        (game / "game_scarlett_master.exe").write_text("not executed", encoding="utf-8")
        env = self.environment()
        env["REAL_CAR_LOGOS_GAME"] = str(game)
        env["REAL_CAR_LOGOS_DATA"] = str(container)
        result = self.invoke(self.output(), ["--dry-run"], env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("game folder", result.stderr)

    def test_root_build_data_is_rejected_before_any_output_or_cargo(self):
        output = self.output()
        env = self.environment()
        env["REAL_CAR_LOGOS_DATA"] = "/"
        result = self.invoke(output, ["--dry-run"], env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("game folder", result.stderr)
        self.assertFalse(output.exists(), "root data rejection happened after an output write")
        self.assertFalse(self.cargo_log.exists(), "root data dry-run invoked cargo")

    def test_nonempty_output_is_never_reused(self):
        output = self.output()
        output.mkdir()
        (output / "keep").write_text("user data", encoding="utf-8")
        result = self.invoke(output, ["--dry-run"])
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((output / "keep").read_text(encoding="utf-8"), "user data")

    def test_content_counts_are_checked_before_real_tests_can_run(self):
        cases = [
            ({"plans": 38}, "39"),
            ({"entries": 1056}, "1057"),
            ({"pictures": 558}, "559"),
            ({"languages": LANGUAGES[:-1]}, "13"),
        ]
        for changes, message in cases:
            with self.subTest(changes=changes):
                kwargs = {key: changes[key] for key in changes if key in ("plans", "entries", "pictures")}
                if "languages" in changes:
                    kwargs["languages"] = changes["languages"]
                pak = self.root / f"bad-{self.counter}.pak"
                self.make_pack(pak, **kwargs)
                env = self.environment()
                env["REAL_CAR_LOGOS_PAK"] = str(pak)
                result = self.invoke(self.output(), ["--dry-run"], env)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
                self.assertFalse(self.cargo_log.exists())

    def test_pack_header_is_streamed_without_loading_the_whole_pak(self):
        (self.root / "sitecustomize.py").write_text(
            "import os, pathlib\n"
            "if os.environ.get('RCL_TEST_REJECT_FULL_PACK_READ') == '1':\n"
            "    def guarded_read_bytes(path, *args, **kwargs):\n"
            "        if str(path).endswith('.pak'):\n"
            "            raise AssertionError('whole PAK read is forbidden by synthetic test')\n"
            "        return original_read_bytes(path, *args, **kwargs)\n"
            "    original_read_bytes = pathlib.Path.read_bytes\n"
            "    pathlib.Path.read_bytes = guarded_read_bytes\n",
            encoding="utf-8",
        )
        env = self.environment()
        env["PYTHONPATH"] = str(self.root)
        env["RCL_TEST_REJECT_FULL_PACK_READ"] = "1"
        result = self.invoke(self.output(), ["--dry-run"], env)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_declared_pack_header_length_cannot_exceed_the_actual_file(self):
        damaged = self.root / "truncated-header.pak"
        contents = bytearray(self.pak.read_bytes())
        declared = struct.unpack_from("<Q", contents, 8)[0]
        struct.pack_into("<Q", contents, 8, declared + 1)
        damaged.write_bytes(contents)
        env = self.environment()
        env["REAL_CAR_LOGOS_PAK"] = str(damaged)
        result = self.invoke(self.output(), ["--dry-run"], env)
        self.assertNotEqual(result.returncode, 0)
        self.assertRegex(result.stderr, "header length|truncated")

    def test_raw_patch_metadata_entries_are_not_additional_game_entries(self):
        value = self.make_pack(self.pak)
        value["patches"][-1]["entries"] = [
            {"at": 0, "len": 1},
            {"at": 1, "len": 1},
            {"at": 2, "len": 1},
        ]
        encoded = json.dumps(value).encode("utf-8")
        self.pak.write_bytes(b"LOGOPAK1" + struct.pack("<Q", len(encoded)) + encoded)
        output = self.output()

        result = self.invoke(output, ["--dry-run"])

        self.assertEqual(result.returncode, 0, result.stderr)
        summary = json.loads((output / "pack-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(summary["entries"], 1057)
        self.assertEqual(summary["pictures"], 559)

    def test_release_language_patch_names_prove_all_languages_without_header_list(self):
        value = self.make_pack(self.pak)
        del value["languages"]
        names = [
            "american", "brazilian", "chinesesimp", "chinesetrad", "french",
            "german", "italian", "japanese", "korean", "mexican", "polish", "russian", "spanish",
        ]
        for patch, name in zip(value["patches"], names):
            patch["out"] = f"noms_{name}.carpatch"
        encoded = json.dumps(value).encode("utf-8")
        self.pak.write_bytes(b"LOGOPAK1" + struct.pack("<Q", len(encoded)) + encoded)
        output = self.output()

        result = self.invoke(output, ["--dry-run"])

        self.assertEqual(result.returncode, 0, result.stderr)
        summary = json.loads((output / "pack-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(summary["languages"], 13)
        self.assertTrue(summary["languages_verified"])

    def test_real_mode_fails_closed_when_language_evidence_is_missing(self):
        value = self.make_pack(self.pak)
        del value["languages"]
        encoded = json.dumps(value).encode("utf-8")
        self.pak.write_bytes(b"LOGOPAK1" + struct.pack("<Q", len(encoded)) + encoded)
        output = self.output()

        result = self.invoke(output, ["--run-real-tests"])

        self.assertNotEqual(result.returncode, 0)
        self.assertRegex(result.stderr, "13 languages|additional evidence")
        self.assertNotIn("validation passed", result.stdout)
        self.assertFalse(self.cargo_log.exists(), "content tests ran without language evidence")

    def test_explicit_real_mode_runs_only_ignored_build_and_every_and_keeps_raw_outputs(self):
        output = self.output()
        result = self.invoke(output, ["--run-real-tests"])
        self.assertEqual(result.returncode, 0, result.stderr)
        invocations = self.cargo_log.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(invocations), 2)
        self.assertIn("--release", invocations[0])
        self.assertIn("--ignored build", invocations[0])
        self.assertIn("--ignored every", invocations[1])
        self.assertTrue(all("--nocapture" in invocation for invocation in invocations))
        self.assertEqual((output / "build.stdout.txt").read_text(encoding="utf-8"), "synthetic build\n")
        self.assertIn("1057 entries", (output / "every.stdout.txt").read_text(encoding="utf-8"))
        self.assertTrue((output / "build.time.txt").is_file())
        self.assertTrue((output / "every.time.txt").is_file())
        summary = json.loads((output / "content-summary.json").read_text(encoding="utf-8"))
        self.assertEqual(summary["plans"], 39)
        self.assertEqual(summary["entries"], 1057)
        self.assertEqual(summary["pictures"], 559)
        self.assertEqual(summary["languages"], 13)
        self.assertTrue(summary["languages_verified"])
        self.assertIn("Real-data validation passed", result.stdout)
        self.assertEqual(summary["generated_plans"], 39)
        self.assertEqual(summary["patch_bytes"], 39)

    def test_every_entry_count_mismatch_fails_but_retains_artifacts(self):
        self.fake_cargo.write_text(
            "#!/bin/sh\n"
            "case \"$*\" in\n"
            "  *'--ignored build'*) python3 -c 'import json,pathlib; p=pathlib.Path(\"'$REAL_CAR_LOGOS_DATA'/patches/list.json\"); p.parent.mkdir(parents=True,exist_ok=True); p.write_text(json.dumps({\"patches\":[{\"bytes\":1} for _ in range(39)]}))'; printf 'build raw\\n' ;;\n"
            "  *'--ignored every'*) printf '1 entries, 1 zlib reads, 1 pictures\\n' ;;\n"
            "esac\n",
            encoding="utf-8",
        )
        self.fake_cargo.chmod(0o755)
        output = self.output()
        result = self.invoke(output, ["--run-real-tests"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("1057", result.stderr)
        self.assertIn("1 entries", (output / "every.stdout.txt").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
