#!/bin/bash
# collect-findings.sh: the ## Script: findings step of the example job cve-renovate-sweep.md (docs/GUIDE.md, "A
# worked example"). An OUTLINE to adapt, not a finished tool.
#
# It prints the job's handoff items, one per repository with open CVE findings:
#
#   {"items": [{"key", "folder", "clone_url", "title", "data"}]}
#
# key: <org>-<name>; folder: <CODE_ROOT>/<name> (Deckhand clones clone_url there when it is missing,
# and opens a session in it when it is there); title: "example/web: 2 CVEs (1 critical), 1 Renovate
# PR"; data: the findings and the open Renovate pull requests, as Markdown (Deckhand saves it as
# the item's file: never the prompt). A repository that is not <org>/<name> is skipped (said on
# stderr). No findings: {"items": []}, and the run is quiet.
#
# Usage:
#   collect-findings.sh                 fetch from Wiz and GitHub (the PLACEHOLDER calls below)
#   collect-findings.sh --sample FILE   no network, no credentials: FILE's findings, in the shape
#                                       of sample-findings.json, turned into items (the sample's
#                                       repositories are made up: example.invalid clones nothing)
#
# Credentials, never printed nor put on a command line: WIZ_CLIENT_ID and WIZ_CLIENT_SECRET from
# the environment (the job's script_env passes them from Deckhand's), else from the login
# Keychain, stored once with:
#   security add-generic-password -s deckhand-wiz -a client-id -w
#   security add-generic-password -s deckhand-wiz -a client-secret -w
# (-w last: security asks for the value, so it is not in your shell history.)
#
# Settings (environment):
#   CODE_ROOT     where the repositories are, or are cloned to (default ~/code)
#   WIZ_API_URL   your tenant's GraphQL endpoint (a PLACEHOLDER until set: see Wiz's API docs)
#   WIZ_AUTH_URL  the token endpoint (default: the one Wiz documents)
# Needs: bash, python3; for live data also curl, and gh (signed in) for the Renovate pull requests.
set -euo pipefail
umask 077

CODE_ROOT=${CODE_ROOT:-'~/code'} # kept as written: Deckhand reads ~/… itself
sample=""
case "${1:-}" in
  --sample)
    sample=${2:?usage: collect-findings.sh --sample FILE}
    [ -r "$sample" ] || { echo "collect-findings: cannot read $sample" >&2; exit 2; }
    ;;
  "") ;;
  *) echo "usage: collect-findings.sh [--sample FILE]" >&2; exit 2 ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Writes the findings to $tmp/findings.json as {"findings": [{repo, clone_url, cve, severity,
# package, installed, fixed, manifest}], "renovate": [{repo, url, title}]}.
fetch_findings() {
  local id=${WIZ_CLIENT_ID:-} secret=${WIZ_CLIENT_SECRET:-}
  [ -n "$id" ] || id=$(security find-generic-password -s deckhand-wiz -a client-id -w 2>/dev/null || true)
  [ -n "$secret" ] || secret=$(security find-generic-password -s deckhand-wiz -a client-secret -w 2>/dev/null || true)
  if [ -z "$id" ] || [ -z "$secret" ]; then
    echo "collect-findings: no Wiz credentials (WIZ_CLIENT_ID and WIZ_CLIENT_SECRET, or the Keychain's deckhand-wiz items)" >&2
    exit 1
  fi
  local api=${WIZ_API_URL:-'https://api.<your-region>.app.wiz.io/graphql'}
  case "$api" in
    *"<"*) echo "collect-findings: set WIZ_API_URL to your tenant's endpoint (it is a placeholder)" >&2; exit 1 ;;
  esac
  local auth=${WIZ_AUTH_URL:-https://auth.app.wiz.io/oauth/token}

  # 1. A token (OAuth client credentials). The id and the secret reach curl through a file, never
  #    its command line.
  #    Each file goes as soon as curl has read it: a script timeout kills this script outright, and
  #    the EXIT trap does not run then.
  WIZ_ID=$id WIZ_SECRET=$secret python3 -I -c 'import os, urllib.parse; print(urllib.parse.urlencode({"grant_type": "client_credentials", "audience": "wiz-api", "client_id": os.environ["WIZ_ID"], "client_secret": os.environ["WIZ_SECRET"]}), end="")' > "$tmp/auth.form"
  curl -sS --fail --max-time 60 -X POST "$auth" -H 'Content-Type: application/x-www-form-urlencoded' --data @"$tmp/auth.form" > "$tmp/token.json" || { rm -f "$tmp/auth.form"; exit 1; }
  rm -f "$tmp/auth.form"
  python3 -I -c 'import json, sys; print("Authorization: Bearer " + json.load(open(sys.argv[1]))["access_token"])' "$tmp/token.json" > "$tmp/auth.header" || { rm -f "$tmp/token.json" "$tmp/auth.header"; exit 1; }
  rm -f "$tmp/token.json"

  # 2. PLACEHOLDER: the open vulnerability findings on code repositories. The query's name and its
  #    fields differ per tenant and API version: adapt it from Wiz's API docs, and page through
  #    pageInfo.endCursor when there is more than one page.
  cat > "$tmp/query.json" <<'GRAPHQL'
{"query": "query Findings($first: Int) { vulnerabilityFindings(first: $first, filterBy: {status: [OPEN]}) { nodes { name severity version fixedVersion detailedName vulnerableAsset { ... on VulnerableAssetRepositoryBranch { repositoryName } } } } }", "variables": {"first": 500}}
GRAPHQL
  curl -sS --fail --max-time 120 -X POST "$api" -H @"$tmp/auth.header" -H 'Content-Type: application/json' --data @"$tmp/query.json" > "$tmp/wiz.json" || { rm -f "$tmp/auth.header"; exit 1; }
  rm -f "$tmp/auth.header"

  # 3. PLACEHOLDER: the findings in this script's shape (adapt the field names to what your query
  #    returns), and each repository's open Renovate pull requests (gh).
  python3 -I - "$tmp/wiz.json" > "$tmp/findings.json" <<'PY'
import json, subprocess, sys
nodes = json.load(open(sys.argv[1]))["data"]["vulnerabilityFindings"]["nodes"]
findings, repos = [], set()
for n in nodes:
    repo = (n.get("vulnerableAsset") or {}).get("repositoryName") or ""
    if not repo:
        continue
    repos.add(repo)
    findings.append({"repo": repo, "clone_url": "git@github.com:%s.git" % repo, "cve": n.get("name", ""),
                     "severity": n.get("severity", ""), "package": n.get("detailedName", ""),
                     "installed": n.get("version", ""), "fixed": n.get("fixedVersion") or "", "manifest": ""})
renovate = []
for repo in sorted(repos):
    out = subprocess.run(["gh", "pr", "list", "--repo", repo, "--author", "app/renovate", "--state", "open", "--json", "url,title"],
                         capture_output=True, text=True, timeout=60)
    if out.returncode == 0:
        renovate += [{"repo": repo, "url": p["url"], "title": p["title"]} for p in json.loads(out.stdout or "[]")]
json.dump({"findings": findings, "renovate": renovate}, sys.stdout)
PY
}

if [ -n "$sample" ]; then
  cp "$sample" "$tmp/findings.json"
else
  fetch_findings
fi

# The findings → the items, by repository (sorted, so the same findings print the same items and
# an unchanged run stays quiet), each CVE once per package, the worst first. Only <org>/<name>
# repositories (letters, digits, ., _ and -; not . or ..): their names make the key and the folder.
CODE_ROOT=$CODE_ROOT python3 -I - "$tmp/findings.json" <<'PY'
import json, os, re, sys
src = json.load(open(sys.argv[1]))
root = os.environ["CODE_ROOT"].rstrip("/")
rank = {"CRITICAL": 0, "HIGH": 1, "MEDIUM": 2, "LOW": 3, "UNKNOWN": 4}
plural = lambda n, word: "%d %s%s" % (n, word, "" if n == 1 else "s")
text = lambda v: "" if v is None else str(v)
repo_ok = re.compile(r"^[\w.-]+/[\w.-]+$", re.ASCII)
by_repo = {}
for f in src.get("findings", []):
    repo = text(f.get("repo"))
    if not repo_ok.match(repo) or any(part in (".", "..") for part in repo.split("/")):
        print("collect-findings: skipped %r: not an org/name repository" % repo, file=sys.stderr)
        continue
    sev = text(f.get("severity")).upper()
    f = dict(f, severity=sev if sev in rank else "UNKNOWN")
    r = by_repo.setdefault(repo, {"clone_url": text(f.get("clone_url")), "findings": {}})
    r["findings"][(text(f.get("cve")), text(f.get("package")))] = f
prs = {}
for p in src.get("renovate", []):
    prs.setdefault(text(p.get("repo")), []).append(p)
items = []
for repo in sorted(by_repo):
    org, name = repo.split("/")
    key = ("%s-%s" % (org, name)).lstrip(".")[:64] or "repo"  # two orgs' same name: two keys
    fs = sorted(by_repo[repo]["findings"].values(), key=lambda f: (rank[f["severity"]], text(f.get("cve")), text(f.get("package"))))
    worst = fs[0]["severity"]
    title = "%s: %s (%d %s)" % (repo, plural(len(fs), "CVE"), sum(1 for f in fs if f["severity"] == worst), worst.lower())
    rp = prs.get(repo, [])
    if rp:
        title += ", " + plural(len(rp), "Renovate PR")
    lines = ["# Open findings in " + repo, "", "| CVE | Severity | Package | Installed | Fixed in | Manifest |", "|---|---|---|---|---|---|"]
    for f in fs:
        lines.append("| %s | %s | %s | %s | %s | %s |" % (text(f.get("cve")), f["severity"].lower(), text(f.get("package")), text(f.get("installed")), text(f.get("fixed")) or "no fix yet", text(f.get("manifest"))))
    lines += ["", "## Open Renovate pull requests", ""]
    lines += ["- %s: %s" % (text(p.get("title")), text(p.get("url"))) for p in rp] or ["- none"]
    item = {"key": key, "folder": "%s/%s" % (root, name), "title": title, "data": "\n".join(lines) + "\n"}
    if by_repo[repo]["clone_url"]:
        item["clone_url"] = by_repo[repo]["clone_url"]
    items.append(item)
json.dump({"items": items}, sys.stdout, indent=1)
print()
PY
