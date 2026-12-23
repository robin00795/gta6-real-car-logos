#!/usr/bin/env python3
"""Synthetic-only tests for the user-run benchmark report comparator."""

import copy
import hashlib
import json
import math
from pathlib import Path
import tempfile
import unittest

from compare_reports import ReportError, compare_reports


HOST = "9293224623de3e6800214d2cdaad20cc475cdb5d"
PATCH = "a" * 64
ROUTE = "b" * 64
HARDWARE = {
    "cpu": "Synthetic CPU",
    "gpu": "Synthetic GPU",
    "driver": "synthetic-driver-1",
    "kernel_release": "synthetic-kernel",
    "ram_bytes": 32 * 1024**3,
}
SETTINGS = {
    "render_extent_px": [1920, 1080],
    "output_extent_px": [1920, 1080],
    "upscaler": "off",
    "frame_generation": False,
}


class ComparatorTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def raw_report(self, path, fps, low1, low01, stutter, state="warm"):
        value = {
            "schema_version": 5,
            "evidence": {
                "run_id": hashlib.sha256(str(path).encode("utf-8")).hexdigest()[:32],
                "route_hash": ROUTE,
                "provenance": {
                    "pengvin_revision": HOST,
                    "title_build_id": "synthetic-game-1",
                    "cpu": HARDWARE["cpu"],
                    "gpu": HARDWARE["gpu"],
                    "driver": HARDWARE["driver"],
                    "kernel_release": HARDWARE["kernel_release"],
                    "cache": state,
                    **SETTINGS,
                },
            },
            "statistics": {
                "mean_fps": fps,
                "low_1_percent_fps": low1,
                "low_0_1_percent_fps": low01,
                "median_frame_ms": 1000.0 / fps,
                "p99_frame_ms": 2000.0 / fps,
                "p999_frame_ms": 3000.0 / fps,
                "sampled_peak_ram_bytes": 1000 + fps,
                "sampled_peak_vram_bytes": 2000 + fps,
            },
            "diagnosis": {
                "segments": [
                    {
                        "segment": "measured",
                        "stutter_count": stutter,
                        "observed_work": {
                            "draws": 100,
                            "urgent_compiles": 0,
                            "urgent_links": 0,
                            "hold_ns": 0,
                        },
                        "timing": {
                            "cpu_busy_ns": {"avg": fps * 1000},
                            "gpu_busy_ns": {"avg": fps * 2000},
                            "gfx_busy_ns": {"avg": fps * 1500},
                            "composition_gpu_span_ns": {"avg": 250000},
                        },
                    }
                ]
            },
        }
        self.write_json(path, value)

    def write_json(self, path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value), encoding="utf-8")

    def report(self, name, mod="optimized-a", fmt="v3", cache=128, scale=1.0):
        folder = self.root / name
        triples = [(60, 30, 15, 2), (62, 32, 17, 4), (64, 34, 19, 8)]
        raw_reports = []
        for index, (fps, low1, low01, stutter) in enumerate(triples):
            raw = folder / f"run-{index}.json"
            self.raw_report(
                raw,
                fps * scale,
                low1 * scale,
                low01 * scale,
                stutter,
            )
            raw_reports.append({"path": f"run-{index}.json", "cache_state": "warm"})
        warmup = folder / "warmup.json"
        self.raw_report(warmup, 50, 25, 10, 1)
        installations = []
        for index, (wall, cpu) in enumerate([(10, 8), (12, 10), (14, 12)]):
            time_path = folder / f"time-{index}.txt"
            time_path.parent.mkdir(parents=True, exist_ok=True)
            time_path.write_text(
                "  User time (seconds): 0.00\n"
                f"  System time (seconds): {cpu * scale:.6f}\n"
                f"  Elapsed (wall clock) time (h:mm:ss or m:ss): 0:{wall * scale:06.3f}\n"
                f"  Maximum resident set size (kbytes): {index + 1}\n",
                encoding="utf-8",
            )
            io_path = folder / f"io-{index}.json"
            self.write_json(
                io_path,
                {
                    "schema_version": 1,
                    "available": True,
                    "before": {"read_bytes": 0, "write_bytes": 0},
                    "after": {"read_bytes": 100 * (index + 1), "write_bytes": 100 * (index + 4)},
                    "patch_bytes": 900,
                    "filesystem_free_bytes_after": 5000 - 1000 * index,
                },
            )
            installations.append(
                {
                    "raw_time": f"time-{index}.txt",
                    "raw_io_json": f"io-{index}.json",
                    "wall_seconds": wall * scale,
                    "cpu_seconds": cpu * scale,
                    "peak_rss_bytes": 1024 * (index + 1),
                    "read_bytes": 100 * (index + 1),
                    "write_bytes": 100 * (index + 4),
                    "patch_bytes": 900,
                    "filesystem_free_bytes_after": 5000 - 1000 * index,
                }
            )
        value = {
            "schema_version": 1,
            "label": name,
            "host_revision": HOST,
            "host_patch_sha256": PATCH,
            "mod_revision": mod,
            "patch_format": fmt,
            "cache_mib": cache,
            "game_build": "synthetic-game-1",
            "route_hash": ROUTE,
            "diagnostic": True,
            "shareable": False,
            "cache_state": "warm",
            "hardware": copy.deepcopy(HARDWARE),
            "settings": copy.deepcopy(SETTINGS),
            "warmup_raw_json": "warmup.json",
            "raw_reports": raw_reports,
            "installation_runs": installations,
        }
        path = folder / "report.json"
        self.write_json(path, value)
        return path

    def compare(self, left, right):
        return compare_reports([left, right])

    def assert_rejected(self, left, right, text):
        with self.assertRaisesRegex(ReportError, text):
            self.compare(left, right)

    def test_computes_actual_benchmark_installation_disk_statistics_and_deltas(self):
        result = self.compare(self.report("baseline", "pr19", "v2", 0), self.report("tuned", scale=1.1))
        baseline = result["reports"][0]
        fps = baseline["benchmark"]["mean_fps"]
        self.assertEqual(fps, {"n": 3, "mean": 62.0, "median": 62.0, "min": 60.0, "max": 64.0, "spread": 4.0})
        self.assertEqual(baseline["benchmark"]["low_1_percent_fps"]["mean"], 32.0)
        self.assertEqual(baseline["benchmark"]["low_0_1_percent_fps"]["median"], 17.0)
        self.assertAlmostEqual(baseline["benchmark"]["stutter_count"]["mean"], 14 / 3)
        self.assertEqual(baseline["benchmark"]["stutter_count"]["spread"], 6)
        self.assertEqual(baseline["benchmark"]["median_frame_ms"]["n"], 3)
        self.assertEqual(baseline["benchmark"]["present_work_draws"]["max"], 100)
        installation = baseline["installation"]
        self.assertEqual(installation["wall_seconds"]["mean"], 12)
        self.assertEqual(installation["wall_seconds"]["median"], 12)
        self.assertEqual(installation["wall_seconds"]["spread"], 4)
        self.assertEqual(installation["cpu_seconds"]["mean"], 10)
        self.assertEqual(installation["write_bytes"]["mean"], 500)
        self.assertEqual(installation["patch_bytes"]["max"], 900)
        self.assertEqual(installation["patch_bytes"]["spread"], 0)
        self.assertEqual(installation["filesystem_free_bytes_after"]["median"], 4000)
        delta = result["deltas"][0]["metrics"]["mean_fps"]
        self.assertAlmostEqual(delta["absolute"], 6.2)
        self.assertAlmostEqual(delta["percent"], 10.0)
        self.assertIs(result["diagnostic"], True)
        self.assertIs(result["shareable"], False)
        self.assertEqual(result["gpu_interpretation"], "parity_only_no_added_render_work")

    def test_even_repetition_median_is_the_mean_of_the_middle_values(self):
        left = self.report("baseline", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        extra = left.parent / "run-3.json"
        self.raw_report(extra, 66, 36, 21, 10)
        data["raw_reports"].append({"path": "run-3.json", "cache_state": "warm"})
        self.write_json(left, data)
        result = self.compare(left, self.report("candidate"))
        self.assertEqual(result["reports"][0]["benchmark"]["mean_fps"]["mean"], 63)
        self.assertEqual(result["reports"][0]["benchmark"]["mean_fps"]["median"], 63)
        self.assertEqual(result["reports"][0]["benchmark"]["mean_fps"]["spread"], 6)

    def test_every_required_identity_field_is_rejected_when_missing(self):
        fields = [
            "label",
            "host_revision",
            "host_patch_sha256",
            "mod_revision",
            "patch_format",
            "cache_mib",
            "game_build",
            "route_hash",
            "diagnostic",
            "hardware",
            "settings",
            "raw_reports",
        ]
        for field in fields:
            with self.subTest(field=field):
                left = self.report(f"missing-{field}", "pr19", "v2", 0)
                data = json.loads(left.read_text(encoding="utf-8"))
                del data[field]
                self.write_json(left, data)
                self.assert_rejected(left, self.report(f"other-{field}"), field)

    def test_mismatched_comparability_metadata_is_rejected(self):
        cases = [
            ("host_revision", "other-host"),
            ("host_patch_sha256", "c" * 64),
            ("game_build", "other-game"),
            ("route_hash", "d" * 64),
        ]
        for field, value in cases:
            with self.subTest(field=field):
                left = self.report(f"left-{field}", "pr19", "v2", 0)
                right = self.report(f"right-{field}")
                data = json.loads(right.read_text(encoding="utf-8"))
                data[field] = value
                if field in ("host_revision", "game_build", "route_hash"):
                    # Keep raw reports internally inconsistent too: any mismatch must fail closed.
                    pass
                self.write_json(right, data)
                self.assert_rejected(left, right, field)
        for field in ["cpu", "gpu", "driver", "kernel_release", "ram_bytes"]:
            with self.subTest(hardware=field):
                left = self.report(f"left-hw-{field}", "pr19", "v2", 0)
                right = self.report(f"right-hw-{field}")
                data = json.loads(right.read_text(encoding="utf-8"))
                data["hardware"][field] = "different" if field != "ram_bytes" else 1
                self.write_json(right, data)
                self.assert_rejected(left, right, field)

    def test_same_candidate_label_with_different_mod_identity_is_rejected(self):
        left = self.report("same", "pr19", "v2", 0)
        right = self.report("same-copy", "different-mod")
        data = json.loads(right.read_text(encoding="utf-8"))
        data["label"] = "same"
        self.write_json(right, data)
        self.assert_rejected(left, right, "mod_revision")

    def test_non_diagnostic_or_shareable_lab_report_is_rejected(self):
        for field, value in [("diagnostic", False), ("shareable", True)]:
            with self.subTest(field=field):
                left = self.report(f"bad-{field}", "pr19", "v2", 0)
                data = json.loads(left.read_text(encoding="utf-8"))
                data[field] = value
                self.write_json(left, data)
                self.assert_rejected(left, self.report(f"ok-{field}"), field)

    def test_warm_and_cold_measurements_cannot_be_mixed(self):
        left = self.report("cold-mixed", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        data["raw_reports"][1]["cache_state"] = "cold"
        self.write_json(left, data)
        self.assert_rejected(left, self.report("warm"), "cache_state")
        left = self.report("cold", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        data["cache_state"] = "cold"
        for run in data["raw_reports"]:
            run["cache_state"] = "cold"
        self.write_json(left, data)
        for path in left.parent.glob("run-*.json"):
            raw = json.loads(path.read_text(encoding="utf-8"))
            raw["evidence"]["provenance"]["cache"] = "cold"
            self.write_json(path, raw)
        self.assert_rejected(left, self.report("warm-right"), "cache_state")

    def test_fewer_than_three_repetitions_is_rejected(self):
        left = self.report("short", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        data["raw_reports"] = data["raw_reports"][:2]
        self.write_json(left, data)
        self.assert_rejected(left, self.report("full"), "three")

    def test_raw_metadata_must_match_the_sidecar(self):
        changes = [
            (("evidence", "provenance", "pengvin_revision"), "wrong", "host_revision"),
            (("evidence", "route_hash"), "wrong", "route_hash"),
            (("evidence", "provenance", "title_build_id"), "wrong", "game_build"),
            (("evidence", "provenance", "cpu"), "wrong", "cpu"),
            (("evidence", "provenance", "render_extent_px"), [1, 1], "render_extent_px"),
        ]
        for keys, value, message in changes:
            with self.subTest(field=keys):
                left = self.report(f"raw-{'-'.join(keys)}", "pr19", "v2", 0)
                raw_path = left.parent / "run-0.json"
                raw = json.loads(raw_path.read_text(encoding="utf-8"))
                target = raw
                for key in keys[:-1]:
                    target = target[key]
                target[keys[-1]] = value
                self.write_json(raw_path, raw)
                self.assert_rejected(left, self.report(f"raw-other-{len(keys)}-{keys[-1]}"), message)

    def test_missing_raw_artifact_is_rejected(self):
        left = self.report("missing-raw", "pr19", "v2", 0)
        (left.parent / "run-1.json").unlink()
        self.assert_rejected(left, self.report("present"), "run-1.json")

    def test_missing_warmup_artifact_is_rejected(self):
        left = self.report("missing-warmup", "pr19", "v2", 0)
        (left.parent / "warmup.json").unlink()
        self.assert_rejected(left, self.report("has-warmup"), "warmup")

    def test_invalid_cache_budget_or_format_combination_is_rejected(self):
        for cache, fmt in [(16, "v3"), (32, "v2"), (0, "unknown")]:
            with self.subTest(cache=cache, fmt=fmt):
                left = self.report(f"cache-{cache}-{fmt}", "pr19", fmt, cache)
                self.assert_rejected(left, self.report(f"valid-{cache}-{fmt}"), "cache_mib|patch_format")

    def test_raw_statistics_and_measured_segment_are_required(self):
        left = self.report("missing-stats", "pr19", "v2", 0)
        raw_path = left.parent / "run-0.json"
        raw = json.loads(raw_path.read_text(encoding="utf-8"))
        raw["statistics"]["mean_fps"] = None
        self.write_json(raw_path, raw)
        self.assert_rejected(left, self.report("with-stats"), "mean_fps")
        raw["statistics"]["mean_fps"] = 60
        raw["diagnosis"]["segments"] = []
        self.write_json(raw_path, raw)
        self.assert_rejected(left, self.report("with-segment"), "measured")

    def test_non_finite_and_boolean_metric_values_are_rejected(self):
        for value in [True, float("nan")]:
            with self.subTest(value=value):
                left = self.report(f"bad-number-{value}", "pr19", "v2", 0)
                raw_path = left.parent / "run-0.json"
                raw = json.loads(raw_path.read_text(encoding="utf-8"))
                raw["statistics"]["mean_fps"] = value
                self.write_json(raw_path, raw)
                self.assert_rejected(left, self.report(f"number-other-{value}"), "mean_fps")

    def test_at_least_one_installation_run_is_required_for_modded_variants(self):
        left = self.report("no-install", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        data["installation_runs"] = []
        self.write_json(left, data)
        self.assert_rejected(left, self.report("install"), "installation_runs")

    def test_the_same_canonical_run_artifact_cannot_count_as_three_repetitions(self):
        left = self.report("same-artifact", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        data["raw_reports"] = [data["raw_reports"][0]] * 3
        self.write_json(left, data)
        self.assert_rejected(left, self.report("artifact-other"), "canonical|artifact")

    def test_copied_run_id_is_rejected_even_when_the_path_is_different(self):
        left = self.report("copied-run-id", "pr19", "v2", 0)
        source = left.parent / "run-0.json"
        copied = json.loads(source.read_text(encoding="utf-8"))
        self.write_json(left.parent / "run-1.json", copied)
        self.assert_rejected(left, self.report("run-id-other"), "run_id")

    def test_warmup_cannot_also_be_a_measured_repetition(self):
        left = self.report("warmup-measured", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        data["raw_reports"][0]["path"] = data["warmup_raw_json"]
        self.write_json(left, data)
        self.assert_rejected(left, self.report("warmup-other"), "warmup|canonical|artifact")

    def test_v3_cache_tuning_requires_one_common_mod_revision(self):
        baseline = self.report("series-baseline", "pr19", "v2", 0)
        cache_off = self.report("series-c0", "optimized-a", "v3", 0)
        cache_on = self.report("series-c128", "optimized-b", "v3", 128)
        with self.assertRaisesRegex(ReportError, "mod_revision.*V3|V3.*mod_revision"):
            compare_reports([baseline, cache_off, cache_on])

    def test_installation_sidecar_values_must_match_derived_raw_evidence(self):
        for field in [
            "wall_seconds",
            "cpu_seconds",
            "peak_rss_bytes",
            "read_bytes",
            "write_bytes",
            "patch_bytes",
            "filesystem_free_bytes_after",
        ]:
            with self.subTest(field=field):
                left = self.report(f"install-mismatch-{field}", "pr19", "v2", 0)
                data = json.loads(left.read_text(encoding="utf-8"))
                data["installation_runs"][0][field] += 1
                self.write_json(left, data)
                self.assert_rejected(left, self.report(f"install-match-{field}"), f"{field}.*mismatch|mismatch.*{field}")
        left = self.report("empty-time", "pr19", "v2", 0)
        (left.parent / "time-0.txt").write_text("", encoding="utf-8")
        self.assert_rejected(left, self.report("valid-time"), "Elapsed|wall")

    def test_unavailable_installation_metrics_are_omitted_and_require_a_reason(self):
        left = self.report("unavailable", "pr19", "v2", 0)
        data = json.loads(left.read_text(encoding="utf-8"))
        fields = [
            "wall_seconds",
            "cpu_seconds",
            "peak_rss_bytes",
            "read_bytes",
            "write_bytes",
            "patch_bytes",
            "filesystem_free_bytes_after",
        ]
        for index, installation in enumerate(data["installation_runs"]):
            (left.parent / installation["raw_time"]).write_text(
                json.dumps({"schema_version": 1, "available": False, "reason": "synthetic time permission denied"}),
                encoding="utf-8",
            )
            self.write_json(
                left.parent / installation["raw_io_json"],
                {"schema_version": 1, "available": False, "reason": "synthetic proc permission denied"},
            )
            for field in fields:
                del installation[field]
        self.write_json(left, data)
        right = self.report("unavailable-other")
        result = self.compare(left, right)
        for field in fields:
            self.assertIsNone(result["reports"][0]["installation"][field])

        data["installation_runs"][0]["read_bytes"] = 0
        self.write_json(left, data)
        self.assert_rejected(left, self.report("unavailable-zero-other"), "read_bytes.*omit|read_bytes.*unavailable")
        del data["installation_runs"][0]["read_bytes"]
        io_path = left.parent / data["installation_runs"][0]["raw_io_json"]
        self.write_json(io_path, {"schema_version": 1, "available": False})
        self.write_json(left, data)
        self.assert_rejected(left, self.report("unavailable-reason-other"), "reason")


if __name__ == "__main__":
    unittest.main()
