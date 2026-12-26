#!/usr/bin/env python3
"""Validate and compare diagnostic Real Car Logos benchmark sidecars.

The sidecars point to real PengVIn benchmark JSON exports.  All reported
numbers come from those exports and the installation measurement sidecars;
there are no estimated performance values in this tool.
"""

import argparse
import json
import math
from pathlib import Path, PurePath
import re
import statistics
import sys


ALLOWED_CACHE_MIB = {0, 32, 64, 128}
REQUIRED_IDENTITY = (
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
)
COMPARABLE_FIELDS = (
    "host_revision",
    "host_patch_sha256",
    "game_build",
    "route_hash",
    "cache_state",
    "hardware",
    "settings",
)
BENCHMARK_FIELDS = {
    "mean_fps": ("statistics", "mean_fps"),
    "low_1_percent_fps": ("statistics", "low_1_percent_fps"),
    "low_0_1_percent_fps": ("statistics", "low_0_1_percent_fps"),
    "median_frame_ms": ("statistics", "median_frame_ms"),
    "p99_frame_ms": ("statistics", "p99_frame_ms"),
    "p999_frame_ms": ("statistics", "p999_frame_ms"),
    "sampled_peak_ram_bytes": ("statistics", "sampled_peak_ram_bytes"),
    "sampled_peak_vram_bytes": ("statistics", "sampled_peak_vram_bytes"),
}
INSTALLATION_FIELDS = (
    "wall_seconds",
    "cpu_seconds",
    "peak_rss_bytes",
    "read_bytes",
    "write_bytes",
    "patch_bytes",
    "filesystem_free_bytes_after",
)


class ReportError(ValueError):
    """A report or its raw evidence is not safe to compare."""


def fail(context, message):
    raise ReportError(f"{context}: {message}")


def mapping(value, context):
    if not isinstance(value, dict):
        fail(context, "expected an object")
    return value


def sequence(value, context):
    if not isinstance(value, list):
        fail(context, "expected an array")
    return value


def text(value, context):
    if not isinstance(value, str) or not value.strip():
        fail(context, "expected a non-empty string")
    return value


def number(value, context, optional=False):
    if value is None and optional:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        fail(context, "expected a finite number")
    result = float(value)
    if not math.isfinite(result):
        fail(context, "expected a finite number")
    return result


def nested(value, keys, context, optional=False):
    current = value
    for key in keys:
        if not isinstance(current, dict) or key not in current:
            if optional:
                return None
            fail(context, f"missing {'.'.join(keys)}")
        current = current[key]
    return current


def load_json(path, context):
    try:
        with path.open("r", encoding="utf-8") as source:
            return mapping(json.load(source), context)
    except ReportError:
        raise
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        fail(context, f"cannot read JSON: {error}")


def artifact_path(report_path, value, context):
    relative = text(value, context)
    pure = PurePath(relative)
    if pure.is_absolute() or ".." in pure.parts:
        fail(context, "raw artifact paths must be relative and stay beside the report")
    path = report_path.parent / pure
    if not path.is_file():
        fail(context, f"missing raw artifact {relative}")
    return path


def summarize(values):
    if not values:
        return None
    return {
        "n": len(values),
        "mean": math.fsum(values) / len(values),
        "median": statistics.median(values),
        "min": min(values),
        "max": max(values),
        "spread": max(values) - min(values),
    }


def register_benchmark_run(raw, path, context, seen):
    evidence = mapping(raw.get("evidence"), f"{context}.evidence")
    run_id = text(evidence.get("run_id"), f"{context}.evidence.run_id")
    if len(run_id) != 32 or any(character not in "0123456789abcdef" for character in run_id):
        fail(context, "evidence.run_id must be a 32-digit lowercase hexadecimal ID")
    canonical = str(path.resolve(strict=True))
    if canonical in seen["artifacts"]:
        fail(context, f"duplicate canonical benchmark artifact; already used by {seen['artifacts'][canonical]}")
    if run_id in seen["run_ids"]:
        fail(context, f"duplicate evidence.run_id; already used by {seen['run_ids'][run_id]}")
    seen["artifacts"][canonical] = context
    seen["run_ids"][run_id] = context


def raw_metrics(raw, wrapper, run_path):
    context = str(run_path)
    evidence = mapping(raw.get("evidence"), f"{context}.evidence")
    provenance = mapping(evidence.get("provenance"), f"{context}.evidence.provenance")
    checks = [
        (provenance.get("pengvin_revision"), wrapper["host_revision"], "host_revision"),
        (evidence.get("route_hash"), wrapper["route_hash"], "route_hash"),
        (provenance.get("title_build_id"), wrapper["game_build"], "game_build"),
    ]
    for field in ("cpu", "gpu", "driver", "kernel_release"):
        checks.append((provenance.get(field), wrapper["hardware"].get(field), field))
    for field in ("render_extent_px", "output_extent_px", "upscaler", "frame_generation"):
        checks.append((provenance.get(field), wrapper["settings"].get(field), field))
    checks.append((provenance.get("cache"), wrapper["cache_state"], "cache_state"))
    for actual, expected, field in checks:
        if actual != expected:
            fail(context, f"{field} mismatch between raw JSON and report sidecar")

    values = {}
    for metric, keys in BENCHMARK_FIELDS.items():
        optional = metric in {
            "p99_frame_ms",
            "p999_frame_ms",
            "sampled_peak_ram_bytes",
            "sampled_peak_vram_bytes",
        }
        raw_value = nested(raw, keys, context, optional=optional)
        value = number(raw_value, f"{context}.{'.'.join(keys)}", optional=optional)
        if value is not None:
            values[metric] = value

    diagnosis = mapping(raw.get("diagnosis"), f"{context}.diagnosis")
    segments = sequence(diagnosis.get("segments"), f"{context}.diagnosis.segments")
    measured = [segment for segment in segments if isinstance(segment, dict) and segment.get("segment") == "measured"]
    if len(measured) != 1:
        fail(context, "expected exactly one measured diagnosis segment")
    measured = measured[0]
    values["stutter_count"] = number(measured.get("stutter_count"), f"{context}.measured.stutter_count")

    for metric, key in (
        ("cpu_busy_ms", "cpu_busy_ns"),
        ("gpu_busy_ms", "gpu_busy_ns"),
        ("gfx_busy_ms", "gfx_busy_ns"),
        ("composition_gpu_ms", "composition_gpu_span_ns"),
    ):
        value = nested(measured, ("timing", key, "avg"), context, optional=True)
        value = number(value, f"{context}.measured.timing.{key}.avg", optional=True)
        if value is not None:
            values[metric] = value / 1_000_000.0
    work = measured.get("observed_work")
    if work is not None:
        work = mapping(work, f"{context}.measured.observed_work")
        for key in ("draws", "urgent_compiles", "urgent_links", "hold_ns"):
            values[f"present_work_{key}"] = number(work.get(key), f"{context}.measured.observed_work.{key}")
    return values


def artifact_availability(value, context):
    if value.get("schema_version") != 1:
        fail(context, "schema_version must be 1")
    available = value.get("available")
    if not isinstance(available, bool):
        fail(context, "available must be a boolean")
    if not available:
        text(value.get("reason"), f"{context}.reason")
    return available


def wall_seconds(value, context):
    try:
        parts = [float(part) for part in value.replace(",", ".").split(":")]
    except ValueError:
        fail(context, "invalid Elapsed wall-clock value")
    if len(parts) > 3 or any(not math.isfinite(part) or part < 0 for part in parts):
        fail(context, "invalid Elapsed wall-clock value")
    return sum(part * 60**index for index, part in enumerate(reversed(parts)))


def time_evidence(path, context):
    try:
        contents = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        fail(context, f"cannot read time evidence: {error}")
    if contents.lstrip().startswith("{"):
        value = load_json(path, context)
        if artifact_availability(value, context):
            fail(context, "available time evidence must be original /usr/bin/time -v text")
        return {}

    def capture(label, expression):
        found = re.findall(expression, contents, flags=re.MULTILINE)
        if len(found) != 1:
            fail(context, f"missing or ambiguous GNU time {label} evidence")
        return found[0]

    elapsed = capture(
        "wall_seconds/Elapsed",
        r"^[ \t]*Elapsed \(wall clock\) time \(h:mm:ss or m:ss\):[ \t]*([^\s]+)[ \t]*$",
    )
    user = capture("user CPU", r"^[ \t]*User time \(seconds\):[ \t]*([^\s]+)[ \t]*$")
    system = capture("system CPU", r"^[ \t]*System time \(seconds\):[ \t]*([^\s]+)[ \t]*$")
    peak_kib = capture("peak RSS", r"^[ \t]*Maximum resident set size \(kbytes\):[ \t]*([^\s]+)[ \t]*$")
    try:
        cpu = float(user) + float(system)
        peak_bytes = int(peak_kib) * 1024
    except ValueError:
        fail(context, "invalid CPU or peak RSS number in GNU time evidence")
    if not math.isfinite(cpu) or cpu < 0 or peak_bytes < 0:
        fail(context, "invalid CPU or peak RSS number in GNU time evidence")
    return {
        "wall_seconds": wall_seconds(elapsed, context),
        "cpu_seconds": cpu,
        "peak_rss_bytes": peak_bytes,
    }


def io_evidence(path, context):
    value = load_json(path, context)
    if not artifact_availability(value, context):
        return {}

    def counter(container, field):
        result = number(container.get(field), f"{context}.{field}")
        if result < 0:
            fail(context, f"{field} must be nonnegative")
        return result

    before = mapping(value.get("before"), f"{context}.before")
    after = mapping(value.get("after"), f"{context}.after")
    derived = {}
    for field in ("read_bytes", "write_bytes"):
        delta = counter(after, field) - counter(before, field)
        if delta < 0:
            fail(context, f"{field} decreases between before and after")
        derived[field] = delta
    for field in ("patch_bytes", "filesystem_free_bytes_after"):
        derived[field] = counter(value, field)
    return derived


def load_report(path, seen=None):
    if seen is None:
        seen = {"run_ids": {}, "artifacts": {}}
    context = str(path)
    wrapper = load_json(path, context)
    for field in REQUIRED_IDENTITY:
        if field not in wrapper:
            fail(context, f"missing {field}")
    if wrapper.get("schema_version") != 1:
        fail(context, "schema_version must be 1")
    for field in (
        "label",
        "host_revision",
        "host_patch_sha256",
        "mod_revision",
        "patch_format",
        "game_build",
        "route_hash",
        "cache_state",
    ):
        text(wrapper.get(field), f"{context}.{field}")
    patch_sha = wrapper["host_patch_sha256"]
    if len(patch_sha) != 64 or any(character not in "0123456789abcdefABCDEF" for character in patch_sha):
        fail(context, "host_patch_sha256 must be a SHA-256 hexadecimal digest")
    if wrapper["diagnostic"] is not True:
        fail(context, "diagnostic must be true for laboratory results")
    if wrapper.get("shareable") is not False:
        fail(context, "shareable must be false for laboratory results")
    if wrapper["cache_state"] not in ("warm", "cold"):
        fail(context, "cache_state must be warm or cold")

    cache = wrapper["cache_mib"]
    if isinstance(cache, bool) or not isinstance(cache, int) or cache not in ALLOWED_CACHE_MIB:
        fail(context, "cache_mib must be one of 0, 32, 64, 128")
    fmt = wrapper["patch_format"]
    if fmt not in ("v2", "v3", "none"):
        fail(context, "patch_format must be v2, v3, or none")
    if (fmt == "v2" and cache != 0) or (fmt == "none" and cache != 0):
        fail(context, "cache_mib/patch_format combination is not a supported experiment")
    if (fmt == "none") != (wrapper["mod_revision"] == "none"):
        fail(context, "patch_format none and mod_revision none must be used together")

    hardware = mapping(wrapper["hardware"], f"{context}.hardware")
    for field in ("cpu", "gpu", "driver", "kernel_release"):
        text(hardware.get(field), f"{context}.hardware.{field}")
    number(hardware.get("ram_bytes"), f"{context}.hardware.ram_bytes")
    settings = mapping(wrapper["settings"], f"{context}.settings")
    for field in ("render_extent_px", "output_extent_px", "upscaler", "frame_generation"):
        if field not in settings:
            fail(context, f"missing settings.{field}")

    warmup_path = artifact_path(path, wrapper.get("warmup_raw_json"), f"{context}.warmup_raw_json")
    warmup = load_json(warmup_path, f"{context}.warmup_raw_json")
    register_benchmark_run(warmup, warmup_path, f"{context}.warmup_raw_json", seen)
    raw_reports = sequence(wrapper["raw_reports"], f"{context}.raw_reports")
    if len(raw_reports) < 3:
        fail(context, "at least three measured repetitions are required")
    per_run = []
    for index, run in enumerate(raw_reports):
        run_context = f"{context}.raw_reports[{index}]"
        run = mapping(run, run_context)
        if run.get("cache_state") != wrapper["cache_state"]:
            fail(run_context, "cache_state cannot mix warm and cold measurements")
        raw_path = artifact_path(path, run.get("path"), f"{run_context}.path")
        raw = load_json(raw_path, str(raw_path))
        register_benchmark_run(raw, raw_path, run_context, seen)
        per_run.append(raw_metrics(raw, wrapper, raw_path))
    metric_names = set().union(*(values.keys() for values in per_run))
    benchmark = {
        name: summary
        for name in sorted(metric_names)
        if (summary := summarize([values[name] for values in per_run if name in values])) is not None
    }

    installations = sequence(wrapper.get("installation_runs"), f"{context}.installation_runs")
    if fmt != "none" and not installations:
        fail(context, "installation_runs must contain a measurement for modded variants")
    install_values = {name: [] for name in INSTALLATION_FIELDS}
    for index, installation in enumerate(installations):
        run_context = f"{context}.installation_runs[{index}]"
        installation = mapping(installation, run_context)
        time_path = artifact_path(path, installation.get("raw_time"), f"{run_context}.raw_time")
        io_path = artifact_path(path, installation.get("raw_io_json"), f"{run_context}.raw_io_json")
        derived = time_evidence(time_path, f"{run_context}.raw_time")
        derived.update(io_evidence(io_path, f"{run_context}.raw_io_json"))
        for name in INSTALLATION_FIELDS:
            if name not in derived:
                if name in installation:
                    fail(run_context, f"{name} must be omitted when its raw evidence is unavailable")
                continue
            measured = number(installation.get(name), f"{run_context}.{name}")
            if not math.isclose(measured, derived[name], rel_tol=1e-9, abs_tol=1e-6):
                fail(run_context, f"{name} mismatch with derived raw evidence")
            install_values[name].append(derived[name])
    installation_summary = {name: summarize(values) for name, values in install_values.items()}
    return {
        "label": wrapper["label"],
        "host_revision": wrapper["host_revision"],
        "host_patch_sha256": wrapper["host_patch_sha256"],
        "mod_revision": wrapper["mod_revision"],
        "patch_format": fmt,
        "cache_mib": cache,
        "game_build": wrapper["game_build"],
        "route_hash": wrapper["route_hash"],
        "cache_state": wrapper["cache_state"],
        "hardware": hardware,
        "settings": settings,
        "diagnostic": True,
        "shareable": False,
        "benchmark": benchmark,
        "installation": installation_summary,
    }


def comparison_delta(baseline, candidate):
    metrics = {}
    for section in ("benchmark", "installation"):
        for name, values in candidate[section].items():
            before = baseline[section].get(name)
            if not values or not before:
                continue
            absolute = values["mean"] - before["mean"]
            percent = absolute / before["mean"] * 100.0 if before["mean"] != 0 else None
            metrics[f"{section}.{name}"] = {"absolute": absolute, "percent": percent}
            if section == "benchmark":
                metrics[name] = {"absolute": absolute, "percent": percent}
    return {"label": candidate["label"], "metrics": metrics}


def compare_reports(paths):
    if len(paths) < 2:
        raise ReportError("at least two report paths are required")
    seen = {"run_ids": {}, "artifacts": {}}
    reports = [load_report(Path(path), seen) for path in paths]
    first = reports[0]
    v3_revisions = {report["mod_revision"] for report in reports if report["patch_format"] == "v3"}
    if len(v3_revisions) > 1:
        raise ReportError("mod_revision must be common across all V3 cache tuning variants")
    identities = {}
    for report in reports:
        identity = (report["mod_revision"], report["patch_format"], report["cache_mib"])
        previous = identities.setdefault(report["label"], identity)
        if previous != identity:
            raise ReportError(f"{report['label']}: mod_revision/patch_format/cache_mib mismatch for one label")
        for field in COMPARABLE_FIELDS:
            if report[field] != first[field]:
                raise ReportError(f"{report['label']}: {field} mismatch between compared reports")
    return {
        "schema_version": 1,
        "diagnostic": True,
        "shareable": False,
        "baseline_label": first["label"],
        "gpu_interpretation": "parity_only_no_added_render_work",
        "reports": reports,
        "deltas": [comparison_delta(first, candidate) for candidate in reports[1:]],
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", nargs="+", type=Path, help="two or more report sidecar JSON files")
    parser.add_argument("--output", type=Path, help="write comparison JSON here instead of stdout")
    args = parser.parse_args(argv)
    try:
        result = compare_reports(args.reports)
        output = json.dumps(result, indent=2, sort_keys=True, allow_nan=False) + "\n"
        if args.output:
            args.output.write_text(output, encoding="utf-8")
        else:
            sys.stdout.write(output)
        return 0
    except (ReportError, OSError) as error:
        print(f"compare_reports: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
