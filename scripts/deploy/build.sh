#!/usr/bin/env bash
#
# Build and push the Jammie image on the nyrox.dev cluster's rootless buildkitd (native
# arm64), driven from the local docker CLI. Same transport as canally's deploy:build:
# buildkitd is a ClusterIP service, so we port-forward to it and create a throwaway
# buildx builder (remote driver, mTLS) that is removed on exit.
#
#   bash scripts/deploy/buildkit-certs.sh   # once per CA rotation (cheap; run it every time)
#   bash scripts/deploy/build.sh
#   bash scripts/deploy/rollout.sh
#
# Works in Git Bash on Windows as well as Linux/macOS (no nc or python needed).

# The whole script is one { ...; exit; } block so bash parses it completely before running
# anything. Bash otherwise reads a script as it goes, so editing or checking out this file
# during a long build made the run fail with a bogus syntax error after the push.
{
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
REGISTRY="${REGISTRY:-git.nyrox.dev/nyrox}"
REGISTRY_HOST="${REGISTRY%%/*}"
IMAGE="${JAMMIE_IMAGE_NAME:-jammie}"
CERT_DIR="${BUILDKIT_CERT_DIR:-$HOME/.buildkit-certs}"
PORT="${BUILDKIT_LOCAL_PORT:-31235}" # canally uses 31234; both can run at once

BUILDER="jammie-build-$$"
PF_PID=""
PF_LOG="$(mktemp "${TMPDIR:-/tmp}/jammie-pf.XXXXXX")"

cleanup() {
  if [[ -n "$PF_PID" ]]; then
    kill "$PF_PID" 2>/dev/null || true
    wait "$PF_PID" 2>/dev/null || true
  fi
  docker buildx rm "$BUILDER" >/dev/null 2>&1 || true
  rm -f "$PF_LOG"
}
trap cleanup EXIT

pf_diag() {
  echo "--- kubectl port-forward output ---" >&2
  if [[ -s "$PF_LOG" ]]; then cat "$PF_LOG" >&2; else echo "(no output)" >&2; fi
  echo "-----------------------------------" >&2
}

port_open() { (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; }

# docker.exe on Windows needs native paths inside --driver-opt.
native_path() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi
}

# --- provenance -------------------------------------------------------------
# :<short-sha> traces an image to a commit; mark builds of a dirty tree.
SHA="$(git -C "$ROOT" rev-parse --short HEAD)"
if [[ -n "$(git -C "$ROOT" status --porcelain 2>/dev/null)" ]]; then
  SHA="${SHA}-dirty"
  echo "WARNING: working tree is dirty; tagging :$SHA (commit first for a clean :<short-sha> tag)."
  echo
fi

# --- which cluster ----------------------------------------------------------
KUBE_CONTEXT="$(kubectl config current-context 2>/dev/null || echo '<none>')"
KUBE_SERVER="$(kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}' 2>/dev/null || true)"
echo "kube context : $KUBE_CONTEXT"
echo "kube server  : ${KUBE_SERVER:-<unknown>}"
echo "image        : $REGISTRY/$IMAGE  (:latest and :$SHA, linux/arm64)"
echo

if [[ -n "${JAMMIE_EXPECT_KUBE_CONTEXT:-}" && "$KUBE_CONTEXT" != "$JAMMIE_EXPECT_KUBE_CONTEXT" ]]; then
  echo "error: refusing to run against the wrong cluster (expected $JAMMIE_EXPECT_KUBE_CONTEXT)" >&2
  exit 1
fi

# --- preconditions ----------------------------------------------------------
for f in ca.crt cert.pem key.pem; do
  if [[ ! -f "$CERT_DIR/$f" ]]; then
    echo "error: missing $CERT_DIR/$f; run scripts/deploy/buildkit-certs.sh first" >&2
    exit 1
  fi
done

if ! docker system info >/dev/null 2>&1; then
  echo "error: no reachable docker daemon (the build runs remotely, but the docker CLI needs one)" >&2
  exit 1
fi

# buildx pushes with the local credential store. A missing login only fails at push
# time, after the whole build, so check now. Key presence only: with a credential
# helper the secret lives outside config.json.
DOCKER_CFG="${DOCKER_CONFIG:-$HOME/.docker}/config.json"
if [[ -z "${JAMMIE_SKIP_REGISTRY_CHECK:-}" ]] &&
  ! { [[ -f "$DOCKER_CFG" ]] && grep -Eq "\"(https?://)?${REGISTRY_HOST//./\\.}(/v1/)?\"|\"credsStore\"" "$DOCKER_CFG"; }; then
  echo "error: no credential for $REGISTRY_HOST in $DOCKER_CFG; run: docker login $REGISTRY_HOST" >&2
  echo "       (JAMMIE_SKIP_REGISTRY_CHECK=1 to bypass)" >&2
  exit 1
fi

if port_open; then
  echo "error: local port $PORT is in use; set BUILDKIT_LOCAL_PORT" >&2
  exit 1
fi

# --- port-forward -----------------------------------------------------------
kubectl -n buildkit port-forward svc/buildkitd "$PORT:1234" >"$PF_LOG" 2>&1 &
PF_PID=$!

# kubectl binds the local port before it knows whether the pod is reachable, so
# also watch that the process stays alive.
ready=""
for _ in $(seq 1 40); do
  if ! kill -0 "$PF_PID" 2>/dev/null; then
    echo "error: kubectl port-forward exited early" >&2
    pf_diag
    exit 1
  fi
  if port_open; then
    ready=1
    break
  fi
  sleep 0.5
done
if [[ -z "$ready" ]]; then
  echo "error: 127.0.0.1:$PORT did not accept connections within 20s" >&2
  pf_diag
  exit 1
fi

CD="$(native_path "$CERT_DIR")"
docker buildx create --name "$BUILDER" --driver remote \
  --driver-opt "cacert=$CD/ca.crt,cert=$CD/cert.pem,key=$CD/key.pem,servername=buildkitd" \
  "tcp://127.0.0.1:$PORT" >/dev/null

# --- build ------------------------------------------------------------------
# buildkitd only has an arm64 worker (cax11 nodes); be explicit so a mismatch fails clearly.
#
# buildkitd runs on a 4 GB node with a 2.5 GiB memory limit. The final compile runs two
# jobs: the jobserver also caps rustc's codegen threads, so -j1 left one of the two cores
# idle. The server crate peaks near 2 GB at -j2 (with lto = "off"); if it gets OOM-killed
# (signal 9), set JAMMIE_CARGO_JOBS=1. Dependencies build in parallel either way.
#
# buildkitd keeps its cache on a persistent volume, but the registry cache below covers a
# lost volume or a fresh daemon. mode=max exports the intermediate stages too (the
# cargo-chef dependency layer lives in the build stage). image-manifest/oci-mediatypes
# because Forgejo rejects the legacy cache index format. ignore-error so a cache export
# problem never fails an otherwise good push. Cache mounts (cargo registry) are not
# exported. JAMMIE_NO_REGISTRY_CACHE=1 skips both.
CACHE_REF="$REGISTRY/$IMAGE:buildcache"
CACHE_ARGS=()
if [[ -z "${JAMMIE_NO_REGISTRY_CACHE:-}" ]]; then
  CACHE_ARGS=(
    --cache-from "type=registry,ref=$CACHE_REF"
    --cache-to "type=registry,ref=$CACHE_REF,mode=max,image-manifest=true,oci-mediatypes=true,ignore-error=true"
  )
fi

build() {
  docker buildx build \
    --builder "$BUILDER" \
    --platform linux/arm64 \
    --build-arg "CARGO_JOBS=${JAMMIE_CARGO_JOBS:-2}" \
    "${CACHE_ARGS[@]}" \
    --push \
    -t "$REGISTRY/$IMAGE:latest" \
    -t "$REGISTRY/$IMAGE:$SHA" \
    "$@" \
    "$(native_path "$ROOT")"
}

# The push needs the client session (it carries the registry credential). If the
# port-forward drops during a long build (API server or pod restart, laptop sleep), the
# push fails with "no active session". The first attempt has cached every layer by then
# (buildkitd's state is on a persistent volume), so the retry is short. Bounded at two
# attempts so real errors still surface promptly.
if ! build "$@"; then
  echo
  echo "-----------------------------------------------------------------------"
  echo "Attempt 1 of 2 failed. Retrying once: after a cold build the cache is warm"
  echo "and a 'no active session' push failure normally succeeds on the second try."
  echo "-----------------------------------------------------------------------"
  echo
  if ! build "$@"; then
    echo "FAILED after 2 attempts: $REGISTRY/$IMAGE was not pushed (the registry keeps the previous image)." >&2
    pf_diag
    exit 1
  fi
fi

echo "pushed $REGISTRY/$IMAGE:{latest,$SHA}"
exit
}
