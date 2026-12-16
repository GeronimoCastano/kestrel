#!/usr/bin/env bash
# Publish the Kestrel VS Code extension to the Visual Studio Marketplace.
#
# Publishing runs .github/workflows/extension.yml on GitHub Actions through
# Marketplace trusted publishing (GitHub OIDC). No PAT is stored on this machine:
# agents need only the GitHub CLI login they already use for this repository.
#
#   tools/publish-extension.sh                 publish the version on main
#   tools/publish-extension.sh patch           bump the patch version, push, publish
#   tools/publish-extension.sh minor           bump the minor version, push, publish
#   tools/publish-extension.sh major           bump the major version, push, publish
#   tools/publish-extension.sh 0.8.1           set that version, push, publish
#
# Set KESTREL_PUBLISH_SKIP_TESTS=1 to skip the local release build and extension
# tests before a version bump. The publish workflow always packages from origin/main.
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: tools/publish-extension.sh [patch|minor|major|X.Y.Z]

Without an argument, publish the version already committed on main.
With a bump or explicit version, first run the local checks, update
editors/vscode-kestrel/package.json and package-lock.json, commit and push main,
then dispatch extension.yml and wait for the Marketplace to list the version.

Requires: gh (logged in once with `gh auth login`), git, python3, and for a
version bump cargo and npm. The workflow uses trusted publishing; no PAT is read.
EOF
}

case "${1:-}" in
    -h|--help)
        usage
        exit 0
        ;;
esac
if [ "$#" -gt 1 ]; then
    usage >&2
    exit 2
fi

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

die() {
    printf 'publish-extension: %s\n' "$*" >&2
    exit 1
}

for tool in gh git python3; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required"
done
gh auth status >/dev/null 2>&1 || die "GitHub CLI is not logged in. Run: gh auth login"

manifest=editors/vscode-kestrel/package.json
lockfile=editors/vscode-kestrel/package-lock.json
workflow=extension.yml
branch=main
extension=kestrel-lang.kestrel-language

current_branch=$(git symbolic-ref --quiet --short HEAD 2>/dev/null) ||
    die "HEAD is detached; check out $branch"
[ "$current_branch" = "$branch" ] || die "publish from $branch (now on $current_branch)"
[ -z "$(git status --porcelain)" ] || die "the working tree has uncommitted changes"

marketplace_latest() {
    python3 - "$extension" <<'PY'
import json, sys, urllib.request

extension = sys.argv[1]
publisher, name = extension.split(".", 1)
body = {
    "filters": [{
        "criteria": [{"filterType": 7, "value": extension}],
        "pageNumber": 1,
        "pageSize": 1,
    }],
    "flags": 914,
}
request = urllib.request.Request(
    "https://marketplace.visualstudio.com/_apis/public/gallery/extensionquery",
    data=json.dumps(body).encode(),
    headers={
        "Content-Type": "application/json",
        "Accept": "application/json;api-version=7.2-preview.1",
    },
)
try:
    with urllib.request.urlopen(request, timeout=30) as response:
        data = json.load(response)
    found = data["results"][0]["extensions"][0]
    if found["publisher"]["publisherName"] != publisher or found["extensionName"] != name:
        raise RuntimeError("the Marketplace returned another extension")
    def version_key(version):
        return tuple(int(part) for part in version.split("."))
    versions = [entry["version"] for entry in found.get("versions", [])]
    print(max(versions, key=version_key) if versions else "")
except Exception as error:
    print(f"cannot read the Marketplace version: {error}", file=sys.stderr)
    raise SystemExit(1)
PY
}

current=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$manifest")
target=$current
requested=${1:-}

if [ -n "$requested" ]; then
    case "$requested" in
        patch|minor|major)
            target=$(python3 - "$current" "$requested" <<'PY'
import sys
version = [int(part) for part in sys.argv[1].split(".")]
which = sys.argv[2]
if which == "patch":
    version[2] += 1
elif which == "minor":
    version[1] += 1
    version[2] = 0
else:
    version[0] += 1
    version[1] = 0
    version[2] = 0
print(".".join(map(str, version)))
PY
)
            ;;
        *)
            [[ "$requested" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
                die "expected patch, minor, major or a version such as 0.8.1"
            target=$requested
            python3 - "$target" "$current" <<'PY' ||
import sys
version = tuple(int(part) for part in sys.argv[1].split("."))
current = tuple(int(part) for part in sys.argv[2].split("."))
if version < current:
    print(f"version {sys.argv[1]} is older than package.json version {sys.argv[2]}", file=sys.stderr)
    raise SystemExit(1)
PY
                die "$target is older than $current"
            ;;
    esac
fi

published=$(marketplace_latest) || die "could not query the Marketplace"
if [ "$published" = "$target" ]; then
    printf '%s %s is already on the Marketplace.\n' "$extension" "$target"
    exit 0
fi
if [ -n "$published" ]; then
    python3 - "$target" "$published" <<'PY' || die "$target is older than Marketplace version $published"
import sys
target = tuple(int(part) for part in sys.argv[1].split("."))
published = tuple(int(part) for part in sys.argv[2].split("."))
if target < published:
    raise SystemExit(1)
PY
fi

git fetch origin "$branch"
git merge-base --is-ancestor "origin/$branch" HEAD ||
    die "local $branch has diverged from origin/$branch; integrate it first"

if [ "$target" != "$current" ]; then
    if [ "${KESTREL_PUBLISH_SKIP_TESTS:-0}" != 1 ]; then
        command -v cargo >/dev/null 2>&1 || die "cargo is required to verify the extension tests"
        command -v npm >/dev/null 2>&1 || die "npm is required to verify the extension tests"
        printf 'Building the release compiler and running extension tests...\n'
        cargo build --release
        (cd editors/vscode-kestrel && npm test)
    fi
    python3 - "$manifest" "$lockfile" "$target" <<'PY'
import json, sys
manifest, lockfile, target = sys.argv[1:]
with open(manifest, encoding="utf-8") as source:
    package = json.load(source)
package["version"] = target
with open(manifest, "w", encoding="utf-8") as output:
    output.write(json.dumps(package, indent=2, ensure_ascii=False) + "\n")
with open(lockfile, encoding="utf-8") as source:
    lock = json.load(source)
lock["version"] = target
lock["packages"][""]["version"] = target
with open(lockfile, "w", encoding="utf-8") as output:
    output.write(json.dumps(lock, indent=2, ensure_ascii=False) + "\n")
PY
    git add -- "$manifest" "$lockfile"
    git commit -m "chore: release the extension $target"
fi

sha=$(git rev-parse HEAD)
remote_sha=$(git rev-parse "origin/$branch")
if [ "$sha" != "$remote_sha" ]; then
    git push origin "$branch"
fi

repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner)
before_ids=$(gh run list --repo "$repo" --workflow "$workflow" --branch "$branch" \
    --limit 30 --json databaseId --jq '.[].databaseId' || true)

printf 'Dispatching %s on %s at %s for %s %s...\n' "$workflow" "$branch" "${sha:0:7}" "$extension" "$target"
gh workflow run "$workflow" --repo "$repo" --ref "$branch"

run_id=""
for _ in $(seq 1 60); do
    runs=$(gh run list --repo "$repo" --workflow "$workflow" --branch "$branch" \
        --limit 30 --json databaseId,headSha || true)
    run_id=$(printf '%s' "$runs" | BEFORE_IDS="$before_ids" EXPECTED_SHA="$sha" python3 -c '
import json, os, sys
before = set(os.environ.get("BEFORE_IDS", "").split())
expected = os.environ["EXPECTED_SHA"]
for run in json.load(sys.stdin):
    if str(run["databaseId"]) not in before and run.get("headSha") == expected:
        print(run["databaseId"])
        break
' 2>/dev/null || true)
    [ -n "$run_id" ] && break
    sleep 2
done
[ -n "$run_id" ] || die "no Extension workflow run appeared for ${sha:0:7}; check gh run list"

printf 'Waiting for workflow run %s...\n' "$run_id"
deadline=$((SECONDS + 1200))
while :; do
    state=$(gh run view "$run_id" --repo "$repo" --json status,conclusion --jq '[.status, .conclusion] | @tsv')
    status=${state%%$'\t'*}
    conclusion=${state#*$'\t'}
    [ "$status" = completed ] && break
    if [ "$SECONDS" -ge "$deadline" ]; then
        die "workflow run $run_id is still $status; inspect it with: gh run view $run_id --web"
    fi
    sleep 5
done

if [ "$conclusion" != success ]; then
    printf '\nLast lines of the failed workflow:\n' >&2
    gh run view "$run_id" --repo "$repo" --log-failed | tail -n 60 >&2 || true
    printf '\nIf the log rejects the OIDC token, configure one-time trusted publishing at https://marketplace.visualstudio.com/manage/publishers/kestrel-lang (publisher kestrel-lang, repository GeronimoCastano/kestrel, workflow extension.yml, no environment).\n' >&2
    die "the Extension workflow did not publish $target"
fi

# The gallery's public listing is cached and can trail the publisher's
# confirmation by several minutes; 0.8.0 took about eight.
deadline=$((SECONDS + 900))
while :; do
    published=$(marketplace_latest) || die "the workflow succeeded but the Marketplace query failed"
    [ "$published" = "$target" ] && break
    if [ "$SECONDS" -ge "$deadline" ]; then
        die "the workflow succeeded but the Marketplace still lists ${published:-nothing} instead of $target"
    fi
    sleep 5
done

printf 'Published %s %s: https://marketplace.visualstudio.com/items?itemName=%s\n' "$extension" "$target" "$extension"
printf 'Workflow: https://github.com/%s/actions/runs/%s\n' "$repo" "$run_id"
