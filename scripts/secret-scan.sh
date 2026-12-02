#!/usr/bin/env bash
# Scans the full git history and the checked-out tree for secrets.
#
#   scripts/secret-scan.sh [path-to-gitleaks]
#
# Five checks, all run before the script fails once at the end:
#   1. gitleaks over every commit and over the tree;
#   2. no keypair, env, .pem or .key file name was ever committed;
#   3. no line ever committed holds a JSON array of 64 byte values, the shape
#      of a Solana keypair file, whatever the file was called;
#   4. no line ever committed holds a provider key in the two places this indexer
#      puts one: an `api-key=` query parameter or an `x-token` header;
#   5. no line ever committed sets a typed constant named like a key to a long literal.
# CI downloads gitleaks at a pinned version and SHA-256; see the workflow.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
gitleaks="${1:-gitleaks}"
failed=0

if ! "$gitleaks" git --redact --exit-code 1 --log-opts=--all .; then
  echo "::error::gitleaks found secrets in the git history"
  failed=1
fi
if ! "$gitleaks" dir --redact --exit-code 1 .; then
  echo "::error::gitleaks found secrets in the checked-out tree"
  failed=1
fi

names=$(git log --all --name-only --format= | sort -u)
bad=$(printf '%s\n' "$names" \
  | grep -E '(^|/)(\.env(\.[^/]*)?|id\.json|[^/]*keypair[^/]*\.json|[^/]*\.(pem|key))$' \
  | grep -Ev '(^|/)\.env\.example$' || true)
if [ -n "$bad" ]; then
  echo "::error::keypair or env files in the history:"
  printf '%s\n' "$bad"
  failed=1
fi

# Added lines only, so the file and commit that introduced one can be found with git log -S.
added=$(git log --all -p --format= | grep -E '^\+' || true)
arrays=$(printf '%s\n' "$added" \
  | grep -cE '\[[[:space:]]*([0-9]{1,3}[[:space:]]*,[[:space:]]*){63}[0-9]{1,3}[[:space:]]*\]' || true)
if [ "$arrays" -ne 0 ]; then
  echo "::error::$arrays committed line(s) hold a 64-byte array, the shape of a Solana keypair"
  failed=1
fi

# A Helius key is a UUID. The pattern is the shape, with or without the dashes.
uuid='[0-9a-fA-F]{8}-?[0-9a-fA-F]{4}-?[0-9a-fA-F]{4}-?[0-9a-fA-F]{4}-?[0-9a-fA-F]{12}'
keys=$(printf '%s\n' "$added" | grep -ciE "(api-key=|x-token[\"' :=]+)$uuid" || true)
if [ "$keys" -ne 0 ]; then
  echo "::error::$keys committed line(s) hold a provider key in an api-key parameter or an x-token header"
  failed=1
fi

# The scanner's catch-all rule does not see a typed constant such as `const API_KEY: &str = "..."`,
# which is how a key would be pasted into this repository's Rust or TypeScript.
typed=$(printf '%s\n' "$added" \
  | grep -ciE "(key|token|secret|password)[a-z0-9_]*[[:space:]]*:[[:space:]]*&?('static )?(str|string)[[:space:]]*=[[:space:]]*[\"'][A-Za-z0-9+/_-]{24,}[\"']" || true)
if [ "$typed" -ne 0 ]; then
  echo "::error::$typed committed line(s) set a typed constant named like a key to a long literal"
  failed=1
fi

if [ "$failed" -ne 0 ]; then exit 1; fi
echo "No secrets found; no keypair or env file names, no 64-byte arrays, no provider keys and no key-named constants in $(printf '%s\n' "$names" | wc -l) paths ever committed."
