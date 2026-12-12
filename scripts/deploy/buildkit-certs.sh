#!/usr/bin/env bash
#
# Sync the buildkit mTLS client certificate out of the nyrox.dev cluster (same as
# canally's deploy:certs; both default to ~/.buildkit-certs, so one sync serves both).
#
# cert-manager rotates the self-signed buildkit CA and buildkitd then rejects older
# client certs, which shows up as an unexplained TLS handshake timeout. Re-sync before
# building rather than debugging that.
set -euo pipefail

NAMESPACE="${BUILDKIT_NAMESPACE:-buildkit}"
SECRET="${BUILDKIT_CLIENT_SECRET:-buildkit-client-certs}"
DEST="${BUILDKIT_CERT_DIR:-$HOME/.buildkit-certs}"

# The context is literally named "default": say which cluster this reads from.
KUBE_CONTEXT="$(kubectl config current-context 2>/dev/null || echo '<none>')"
KUBE_SERVER="$(kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}' 2>/dev/null || true)"
echo "kube context : $KUBE_CONTEXT"
echo "kube server  : ${KUBE_SERVER:-<unknown>}"
echo "secret       : $NAMESPACE/$SECRET"
echo "destination  : $DEST"

if [[ -n "${JAMMIE_EXPECT_KUBE_CONTEXT:-}" && "$KUBE_CONTEXT" != "$JAMMIE_EXPECT_KUBE_CONTEXT" ]]; then
  echo "error: refusing to run against the wrong cluster (expected $JAMMIE_EXPECT_KUBE_CONTEXT)" >&2
  exit 1
fi

mkdir -p "$DEST"
chmod 700 "$DEST"

# Stage, validate, then rename into place, so a failed fetch (wrong context, expired
# kubeconfig) never replaces working certs with empty files.
STAGE="$(mktemp -d "$DEST/.sync.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT

fetch() {
  kubectl -n "$NAMESPACE" get secret "$SECRET" -o "jsonpath={.data.$1}" | base64 -d
}

fetch 'ca\.crt' >"$STAGE/ca.crt"
fetch 'tls\.crt' >"$STAGE/cert.pem"
fetch 'tls\.key' >"$STAGE/key.pem"
chmod 600 "$STAGE/key.pem"

for f in ca.crt cert.pem; do
  if ! openssl x509 -in "$STAGE/$f" -noout -checkend 0 >/dev/null 2>&1; then
    echo "error: fetched $f is empty, unparseable or expired; existing certs in $DEST were NOT modified" >&2
    echo "       check: kubectl -n $NAMESPACE get secret $SECRET" >&2
    exit 1
  fi
done
if [[ ! -s "$STAGE/key.pem" ]]; then
  echo "error: fetched key.pem is empty; existing certs in $DEST were NOT modified" >&2
  exit 1
fi

mv -f "$STAGE/ca.crt" "$DEST/ca.crt"
mv -f "$STAGE/cert.pem" "$DEST/cert.pem"
mv -f "$STAGE/key.pem" "$DEST/key.pem"

echo "buildkit client certs synced to $DEST"
openssl x509 -in "$DEST/cert.pem" -noout -subject -enddate
