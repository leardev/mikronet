#!/usr/bin/env bash
# Checks for the Helm chart (charts/mikronet), inside Docker only (no local helm or kubectl needed).
#   charts/helm.sh                   lint (default)
#   charts/helm.sh lint              helm lint --strict, then every values file in charts/mikronet/ci/
#                                    rendered and validated against the Kubernetes schemas (kubeconform)
#   charts/helm.sh install           installs the chart into a throwaway k3s cluster (namespace with
#                                    the "restricted" Pod Security Standard), upgrades it, runs
#                                    `helm test` and removes the cluster again
#   charts/helm.sh package VERSION   charts/dist/mikronet-VERSION.tgz, chart and app version VERSION
#   charts/helm.sh push FILE OCI     pushes a packaged chart (e.g. oci://ghcr.io/leardev/mikronet/charts);
#                                    signs in with REGISTRY_USER and REGISTRY_PASSWORD
# For install, BACKEND_IMAGE and FRONTEND_IMAGE (e.g. mikrotik-network-backend:ci) put local images
# into the cluster and use them; without them the cluster pulls the "latest" images from GHCR.
set -euo pipefail
cd "$(dirname "$0")"
HELM_IMAGE=alpine/helm:4.3.3@sha256:7a67b35df96f2ebc295072d4748a82853224c8ea70eed5aaddc107482d0589ba
KUBECONFORM_IMAGE=ghcr.io/yannh/kubeconform:v0.8.0@sha256:faffaf43f95aa6425306e1ab8d6fcad72acb9049158f38e574c085ea1ec0f64e
K3S_IMAGE=rancher/k3s:v1.37.4-k3s1@sha256:df13d70f3ae9f8b4fc60516ef6c78d6f7da7367e41016611ed9a7f2e9b804f9a
# kubeconform validates against the Kubernetes version of the k3s image (v1.34.2-k3s1 → 1.34.2)
KUBERNETES_VERSION=${K3S_IMAGE#*:v}
KUBERNETES_VERSION=${KUBERNETES_VERSION%%-*}
# Schemas of CRDs (HTTPRoute), at a fixed commit
CRDS_CATALOG=https://raw.githubusercontent.com/datreeio/CRDs-catalog/c8d113b36f975e6aa942b34a80a2074d242dea08
cmd=${1:-lint}

helm() { docker run --rm -v "$PWD":/charts:ro,z -w /charts "$HELM_IMAGE" "$@"; }

lint() {
  echo "== helm lint =="
  helm lint mikronet --strict
  for values in mikronet/ci/*-values.yaml; do
    echo "== render + validate: $values =="
    helm lint mikronet --strict -f "$values" >/dev/null
    helm template ci mikronet --namespace mikronet -f "$values" \
      | docker run --rm -i "$KUBECONFORM_IMAGE" -strict -summary \
          -kubernetes-version "$KUBERNETES_VERSION" \
          -schema-location default \
          -schema-location "$CRDS_CATALOG/{{.Group}}/{{.ResourceKind}}_{{.ResourceAPIVersion}}.json"
  done
}

k3s="mikronet-chart-k3s-$$"

install() {
  local set=()
  trap 'docker rm -f "$k3s" >/dev/null 2>&1 || true' EXIT
  echo "== Starting k3s =="
  docker run -d --name "$k3s" --privileged --tmpfs /run --tmpfs /var/run "$K3S_IMAGE" \
    server --disable=traefik --disable=metrics-server >/dev/null
  # kubectl and helm run in containers sharing the cluster's network, so the API is on localhost
  kube() { docker exec -i "$k3s" kubectl "$@"; }
  khelm() {
    docker run --rm -i --network "container:$k3s" -v "$PWD":/charts:ro,z -w /charts \
      -e KUBECONFIG=/tmp/kubeconfig --entrypoint sh "$HELM_IMAGE" \
      -c 'cat > /tmp/kubeconfig && exec helm "$@"' helm "$@" < <(docker exec "$k3s" cat /etc/rancher/k3s/k3s.yaml)
  }
  local i
  for i in $(seq 60); do
    kube get serviceaccount default >/dev/null 2>&1 && break
    [ "$i" = 60 ] && { echo "k3s did not start"; return 1; }
    sleep 2
  done

  if [ -n "${BACKEND_IMAGE:-}" ] && [ -n "${FRONTEND_IMAGE:-}" ]; then
    echo "== Loading $BACKEND_IMAGE and $FRONTEND_IMAGE =="
    docker save "$BACKEND_IMAGE" "$FRONTEND_IMAGE" | docker exec -i "$k3s" ctr images import - >/dev/null
    set=(--set "backend.image.repository=${BACKEND_IMAGE%:*}" --set "backend.image.tag=${BACKEND_IMAGE##*:}"
      --set "frontend.image.repository=${FRONTEND_IMAGE%:*}" --set "frontend.image.tag=${FRONTEND_IMAGE##*:}"
      --set backend.image.pullPolicy=Never --set frontend.image.pullPolicy=Never)
  fi

  kube create namespace mikronet >/dev/null
  kube label namespace mikronet pod-security.kubernetes.io/enforce=restricted >/dev/null
  echo "== helm install =="
  if ! khelm install mn mikronet -n mikronet ${set[@]+"${set[@]}"} --wait --timeout 10m; then
    kube -n mikronet get pods,events
    kube -n mikronet logs deploy/mn-mikronet-backend --all-containers --tail=50 || true
    return 1
  fi
  local password
  password=$(kube -n mikronet get secret mn-mikronet-db -o jsonpath='{.data.password}')
  echo "== helm upgrade =="
  # The k3s pod network: also checks that nginx accepts the real-IP settings
  khelm upgrade mn mikronet -n mikronet ${set[@]+"${set[@]}"} --set backend.dnsSyslog.enabled=true \
    --set backend.dnsSyslog.service.type=NodePort --set backend.trustedProxies=10.42.0.0/16 \
    --set "frontend.realIpFrom={10.42.0.0/16}" \
    --set-json 'networkPolicy.frontendFrom=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"kube-system"}}}]' \
    --wait --timeout 5m >/dev/null
  [ "$(kube -n mikronet get secret mn-mikronet-db -o jsonpath='{.data.password}')" = "$password" ] \
    || { echo "The upgrade changed the generated database password"; return 1; }
  kube -n mikronet rollout restart deployment/mn-mikronet-backend >/dev/null
  kube -n mikronet rollout status deployment/mn-mikronet-backend --timeout=5m
  echo "== helm test =="
  khelm test mn -n mikronet --logs
}

package() {
  local version=${1:?usage: $0 package VERSION}
  # Helm accepts "1.2" too; a release must be a full semantic version (1.2.3, 1.2.3-rc.1)
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] \
    || { echo "Not a semantic version: $version" >&2; return 1; }
  mkdir -p dist
  docker run --rm -v "$PWD":/charts:z -w /charts -u "$(id -u):$(id -g)" -e HOME=/tmp "$HELM_IMAGE" \
    package mikronet --version "$version" --app-version "$version" --destination dist
}

push() {
  local file=${1:?usage: $0 push FILE OCI} repo=${2:?usage: $0 push FILE OCI}
  : "${REGISTRY_USER:?}" "${REGISTRY_PASSWORD:?}"
  # The password goes in on stdin, never on a command line
  printf '%s' "$REGISTRY_PASSWORD" | docker run --rm -i -v "$PWD":/charts:ro,z -w /charts \
    -e REGISTRY_USER -e REPO="$repo" -e FILE="$file" --entrypoint sh "$HELM_IMAGE" -ec '
      host=${REPO#oci://}
      helm registry login "${host%%/*}" --username "$REGISTRY_USER" --password-stdin >/dev/null
      helm push "$FILE" "$REPO"'
}

case "$cmd" in
  lint) lint ;;
  install) install ;;
  package) package "${2:-}" ;;
  push) push "${2:-}" "${3:-}" ;;
  *) echo "usage: $0 [lint|install|package VERSION|push FILE OCI]" >&2; exit 2 ;;
esac
