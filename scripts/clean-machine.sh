#!/usr/bin/env bash
# Runs the README's reviewer path on a machine that has never seen this repository:
# a new Ubuntu 24.04 container with only the listed prerequisites put on it.
#
#   scripts/clean-machine.sh                                   # the no-key path: the tests
#   GRPC_X_TOKEN=... HELIUS_API_KEY=... scripts/clean-machine.sh   # and the reproduction on each network
#
# The container uses the host's Docker for Postgres, as a reviewer's machine would use its own,
# and the host's network, so the database is at 127.0.0.1:54329. The repository is cloned inside
# the container from this checkout's committed history; nothing uncommitted is seen, and no
# build output, toolchain or package cache is shared. EXTRA_PACKAGES is the apt packages put on
# beside git, curl, Docker, rustup and mise; set it empty to see what fails without them.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
image='ubuntu@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b'
commit="$(git rev-parse HEAD)"
# A worktree keeps its history in the main checkout; mount that so the clone works from either.
history="$(git rev-parse --path-format=absolute --git-common-dir)"
docker run --rm --network host \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -v "$history":/history.git:ro \
  -e COMMIT="$commit" -e EXTRA_PACKAGES="${EXTRA_PACKAGES-build-essential python3}" \
  -e GRPC_X_TOKEN="${GRPC_X_TOKEN:-}" -e HELIUS_API_KEY="${HELIUS_API_KEY:-}" \
  -e RUN_SECONDS="${RUN_SECONDS:-}" -e DOWN_SECONDS="${DOWN_SECONDS:-}" \
  "$image" bash -euo pipefail -c '
    export DEBIAN_FRONTEND=noninteractive
    step() { echo; echo "== $*"; }
    step "prerequisites: git, curl, Docker with Compose, rustup, mise; and: $EXTRA_PACKAGES"
    apt-get update -qq >/dev/null
    apt-get install -y -qq --no-install-recommends ca-certificates curl git docker.io docker-compose-v2 $EXTRA_PACKAGES >/dev/null
    curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal >/dev/null 2>&1
    curl -sSf https://mise.run | sh >/dev/null 2>&1
    export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$HOME/.local/share/mise/shims:$PATH"
    git config --global --add safe.directory "*"
    git clone -q /history.git /work && cd /work && git checkout -q "$COMMIT"
    echo "   cloned at $(git rev-parse --short HEAD); $(. /etc/os-release; echo $PRETTY_NAME); docker $(docker version --format "{{.Client.Version}}"), compose $(docker compose version --short)"
    trap "docker compose down -v >/dev/null 2>&1 || true" EXIT
    docker compose down -v >/dev/null 2>&1 || true

    step "docker compose up -d --wait"
    docker compose up -d --wait 2>&1 | tail -1
    step "cargo test --locked"
    cargo test --locked 2>&1 | grep -E "^test result|^error|warning: unused|FAILED|could not|not found|failed to" | sed "s/^/   /"
    step "mise install"
    mise trust -q && mise install 2>&1 | tail -2 | sed "s/^/   /"
    step "(cd web && pnpm install --frozen-lockfile && pnpm run ci)"
    (cd web && pnpm install --frozen-lockfile 2>&1 | tail -1 && pnpm run ci 2>&1 | grep -E "Tests|built in|error" ) | sed "s/^/   /"

    if [ -n "$GRPC_X_TOKEN" ]; then
      step "scripts/reproduce.sh devnet"
      docker compose down -v >/dev/null 2>&1
      scripts/reproduce.sh devnet
    fi
    if [ -n "$HELIUS_API_KEY" ]; then
      step "scripts/reproduce.sh mainnet"
      docker compose down -v >/dev/null 2>&1
      scripts/reproduce.sh mainnet
    fi
    step "the clean machine finished: every step above exited zero"
  '
