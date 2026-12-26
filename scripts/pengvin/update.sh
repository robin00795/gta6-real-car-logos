#!/usr/bin/env bash
# Maintainer helper: pull a newer upstream Real Car Logos release and rebuild
# the PengVIn Linux port branch.  Not needed for a normal PR checkout or by
# players; it rewrites history of the port branch with a rebase.
#
# What it does:
#   1. git fetch <remote> --tags
#   2. finds the newest release tag (vX.Y[.Z...]) in that remote
#   3. rebases the port commits (after the previous upstream v* tag) onto it
#   4. updates version in linux/mod.toml to match the tag
#   5. rebuilds dist/carswap.so (unless --no-build)
#   6. reports the new version and commit
# It never pushes and never touches the local `main` branch.
#
# Usage: scripts/pengvin/update.sh [--no-build] [--tag <tag>] [--remote <name>] [--branch <name>]
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$repo_root"

no_build=0
wanted_tag=""
remote=${UPDATE_REMOTE:-origin}
branch=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --no-build) no_build=1; shift ;;
        --tag)
            if [[ $# -lt 2 || -z "${2:-}" ]]; then echo "error: --tag needs a tag" >&2; exit 2; fi
            wanted_tag=$2
            shift 2
            ;;
        --remote)
            if [[ $# -lt 2 || -z "${2:-}" ]]; then echo "error: --remote needs a name" >&2; exit 2; fi
            remote=$2
            shift 2
            ;;
        --branch)
            if [[ $# -lt 2 || -z "${2:-}" ]]; then echo "error: --branch needs a name" >&2; exit 2; fi
            branch=$2
            shift 2
            ;;
        -h|--help) sed -n '2,19p' "$0"; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

if [[ -z "$branch" ]]; then
    branch=$(git branch --show-current)
fi
if [[ -z "$branch" ]]; then
    echo "error: detached HEAD; pass --branch <name>" >&2
    exit 1
fi
if [[ "$branch" == "main" ]]; then
    echo "error: refusing to rebase main; run this on the port branch" >&2
    exit 1
fi
if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
    echo "error: working tree has uncommitted changes; commit or stash them first" >&2
    exit 1
fi

git fetch "$remote" --tags --prune
if [[ -n "$wanted_tag" ]]; then
    if [[ ! "$wanted_tag" =~ ^v[0-9]+(\.[0-9]+)*$ ]]; then
        echo "error: --tag must look like v1.9 or v1.9.1: $wanted_tag" >&2
        exit 1
    fi
    new_tag=$wanted_tag
else
    new_tag=$(git ls-remote --tags --refs "$remote" 'v*' | awk -F/ '{print $NF}' \
        | grep -E '^v[0-9]+(\.[0-9]+)*$' | sort -V | tail -n 1 || true)
fi
if [[ -z "$new_tag" ]] || ! git rev-parse -q --verify "refs/tags/$new_tag" >/dev/null; then
    echo "error: release tag not found: ${new_tag:-<none>}" >&2
    exit 1
fi
old_base=$(git describe --tags --abbrev=0 --match 'v*' "$branch" 2>/dev/null || true)
if [[ -z "$old_base" ]]; then
    echo "error: $branch has no upstream v* tag in its history; cannot find the port base" >&2
    exit 1
fi
if [[ "$old_base" == "$new_tag" ]]; then
    echo "already based on newest release tag $new_tag"
    if [[ $no_build -eq 0 ]]; then "$repo_root/scripts/pengvin/build.sh"; fi
    exit 0
fi

echo "upstream base: $old_base -> new release: $new_tag"
backup="${branch}-backup-$(date +%Y%m%d-%H%M%S)"
git branch "$backup"
echo "backup branch: $backup"

if ! git rebase --onto "$new_tag" "$old_base" "$branch"; then
    echo "rebase failed; aborting and leaving the branch as it was (backup: $backup)" >&2
    git rebase --abort 2>/dev/null || true
    exit 1
fi

# Keep the mod manifest version in step with the upstream release tag.
new_version=${new_tag#v}
if [[ "$new_version" != *.*.* ]]; then
    new_version="$new_version.0"
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "error: python3 is needed to update linux/mod.toml" >&2
    exit 1
fi
python3 - "$repo_root/linux/mod.toml" "$new_version" <<'PY'
import re, sys
path, version = sys.argv[1], sys.argv[2]
text = open(path, encoding="utf-8").read()
text2, n = re.subn(r'^version\s*=\s*"[^"]*"', f'version = "{version}"', text, count=1, flags=re.M)
if n != 1:
    raise SystemExit("could not find version = \"...\" in " + path)
if text2 != text:
    open(path, "w", encoding="utf-8").write(text2)
    print("updated linux/mod.toml version to", version)
else:
    print("linux/mod.toml version already", version)
PY
if [[ -n "$(git status --porcelain -- linux/mod.toml)" ]]; then
    git add linux/mod.toml
    git commit -m "Update PengVIn mod manifest for upstream $new_tag"
fi

if [[ $no_build -eq 0 ]]; then
    "$repo_root/scripts/pengvin/build.sh"
fi

new_commit=$(git rev-parse --short HEAD)
echo "updated to upstream $new_tag (version $new_version) at $new_commit"
echo "rebuilt: $([[ $no_build -eq 0 ]] && echo dist/carswap.so || echo skipped)"
echo "nothing was pushed; run scripts/pengvin/package.sh <patches_dir> to assemble the mod package"
