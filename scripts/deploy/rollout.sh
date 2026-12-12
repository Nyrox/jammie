#!/usr/bin/env bash
#
# Roll out the freshly pushed :latest image. The Deployment uses imagePullPolicy Always,
# so a restart is what pulls the new digest. Strategy is Recreate (one pod, RWO volume),
# so expect a short gap; clients reconnect on their own.
set -euo pipefail

NAMESPACE="${JAMMIE_NAMESPACE:-jammie}"
DEPLOYMENT="${JAMMIE_DEPLOYMENT:-jammie}"

# The only deploy script that changes the cluster: say which one first.
KUBE_CONTEXT="$(kubectl config current-context 2>/dev/null || echo '<none>')"
KUBE_SERVER="$(kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}' 2>/dev/null || true)"
echo "kube context : $KUBE_CONTEXT"
echo "kube server  : ${KUBE_SERVER:-<unknown>}"
echo "restarting   : $NAMESPACE/deployment/$DEPLOYMENT"
echo

if [[ -n "${JAMMIE_EXPECT_KUBE_CONTEXT:-}" && "$KUBE_CONTEXT" != "$JAMMIE_EXPECT_KUBE_CONTEXT" ]]; then
  echo "error: refusing to run against the wrong cluster (expected $JAMMIE_EXPECT_KUBE_CONTEXT)" >&2
  exit 1
fi

kubectl -n "$NAMESPACE" rollout restart "deployment/$DEPLOYMENT"
# Generous: the first start after an upgrade runs migrations (and restores a backup on
# an empty volume).
kubectl -n "$NAMESPACE" rollout status "deployment/$DEPLOYMENT" --timeout=10m
kubectl -n "$NAMESPACE" get pods
