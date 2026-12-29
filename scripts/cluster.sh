#!/usr/bin/env bash
# Local kind test cluster for k8rs. Touches only the kind-k8rs context.
set -euo pipefail

name=k8rs
ctx="kind-$name"

# Gateway API standard-install, release of 2026-12-18.
GATEWAY_API_VERSION=v1.7.1
GATEWAY_API_SHA256=cf9ea2a1d53aec68bacc6cc47985cdd8143b6fb217ef6e6944693555acb67f54

up() {
  if grep -qx "$name" <<<"$(kind get clusters 2>/dev/null)"; then
    echo "cluster $name already exists"
  else
    kind create cluster --name "$name" --wait 120s
  fi
}

down() {
  kind delete cluster --name "$name"
}

# Two namespaces with one pod in every state the Pods tab colours:
# Running, CrashLoopBackOff, Pending (asks for more CPU than any node has), Completed.
seed() {
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: v1
kind: Namespace
metadata: {name: demo}
---
apiVersion: v1
kind: Namespace
metadata: {name: shop}
---
apiVersion: apps/v1
kind: Deployment
metadata: {name: web, namespace: demo}
spec:
  replicas: 2
  selector: {matchLabels: {app: web}}
  template:
    metadata: {labels: {app: web}}
    spec:
      containers:
        - name: web
          image: busybox:1.36.1
          command: ["sh", "-c", "sleep infinity"]
---
apiVersion: v1
kind: Pod
metadata: {name: api, namespace: demo}
spec:
  containers:
    - name: api
      image: busybox:1.36.1
      command: ["sh", "-c", "echo starting; sleep 2; exit 1"]
---
apiVersion: v1
kind: Pod
metadata: {name: worker, namespace: shop}
spec:
  containers:
    - name: worker
      image: busybox:1.36.1
      command: ["sh", "-c", "sleep infinity"]
      resources: {requests: {cpu: "1000"}}
---
apiVersion: batch/v1
kind: Job
metadata: {name: migrate, namespace: shop}
spec:
  template:
    spec:
      restartPolicy: Never
      containers:
        - name: migrate
          image: busybox:1.36.1
          command: ["sh", "-c", "echo migrated"]
YAML
}

# Problem pods in namespace lab, one per rule the Problems tab explains. Leaves `seed` alone.
seed_extra() {
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: v1
kind: Namespace
metadata: {name: lab}
YAML
  exit_pod crash 1
  exit_pod clean-exit 0
  exit_pod stopped 143
  exit_pod killed 137
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: v1
kind: Pod
metadata: {name: oom, namespace: lab}
spec:
  containers:
    - name: oom
      image: busybox:1.36.1
      command: ["sh", "-c", "x=$(head -c 100000000 /dev/zero | tr '\\0' x); sleep 1"]
      resources: {limits: {memory: 32Mi}}
---
apiVersion: v1
kind: Pod
metadata: {name: bad-image, namespace: lab}
spec:
  containers:
    - {name: c, image: "busybox:doesnotexist"}
---
apiVersion: v1
kind: Pod
metadata: {name: bad-name, namespace: lab}
spec:
  containers:
    - {name: c, image: "NGINX:::latest"}
---
apiVersion: v1
kind: Pod
metadata: {name: bad-config, namespace: lab}
spec:
  containers:
    - name: c
      image: busybox:1.36.1
      command: ["sh", "-c", "sleep infinity"]
      env:
        - name: MISSING
          valueFrom:
            configMapKeyRef: {name: no-such-config, key: no-such-key}
---
apiVersion: v1
kind: Pod
metadata: {name: bad-volume, namespace: lab}
spec:
  containers:
    - name: c
      image: busybox:1.36.1
      command: ["sh", "-c", "sleep infinity"]
      volumeMounts: [{name: settings, mountPath: /settings}]
  volumes:
    - {name: settings, secret: {secretName: no-such-secret}}
---
apiVersion: v1
kind: Pod
metadata: {name: init-crash, namespace: lab}
spec:
  initContainers:
    - {name: init, image: "busybox:1.36.1", command: ["sh", "-c", "exit 1"]}
  containers:
    - {name: c, image: "busybox:1.36.1", command: ["sh", "-c", "sleep infinity"]}
---
apiVersion: v1
kind: Pod
metadata: {name: two, namespace: lab}
spec:
  restartPolicy: Never
  initContainers:
    - {name: setup, image: "busybox:1.36.1", command: ["sh", "-c", "echo done"]}
  containers:
    - name: web
      image: busybox:1.36.1
      command: ["sh", "-c", "while true; do echo GET /healthz 200; sleep 1; done"]
    - name: sidecar
      image: busybox:1.36.1
      command: ["sh", "-c", "for i in $(seq 12); do echo reload ok; sleep 5; done; exit 1"]
---
apiVersion: v1
kind: Pod
metadata: {name: unhealthy, namespace: lab}
spec:
  containers:
    - name: c
      image: busybox:1.36.1
      command: ["sh", "-c", "sleep infinity"]
      livenessProbe:
        tcpSocket: {port: 9}
        initialDelaySeconds: 1
        periodSeconds: 3
        failureThreshold: 1
---
apiVersion: v1
kind: Pod
metadata:
  name: stuck
  namespace: lab
  finalizers: ["k8rs.test/hold"]
spec:
  containers:
    - {name: c, image: "busybox:1.36.1", command: ["sh", "-c", "sleep infinity"]}
YAML
  kubectl --context "$ctx" delete pod stuck -n lab --grace-period=30 --wait=false
  seed_healthy
  seed_reports
  seed_csr
  seed_limited
  seed_kinds
  seed_gateway
}

# Downloads the pinned Gateway API file to $1/gateway-api.yaml and refuses it unless the sha256 matches.
fetch_gateway() {
  local url="https://github.com/kubernetes-sigs/gateway-api/releases/download/$GATEWAY_API_VERSION/standard-install.yaml"
  curl -fsSL "$url" -o "$1/gateway-api.yaml" &&
    echo "$GATEWAY_API_SHA256  $1/gateway-api.yaml" | sha256sum -c --quiet -
}

# The CRDs are too large for client-side apply, so --server-side. Nothing is applied unless the hash matches.
seed_gateway() {
  local dir
  dir=$(mktemp -d)
  fetch_gateway "$dir" || { rm -f "$dir/gateway-api.yaml"; rmdir "$dir"; echo "Gateway API download or sha256 check failed" >&2; return 1; }
  kubectl --context "$ctx" apply --server-side -f "$dir/gateway-api.yaml"
  rm -f "$dir/gateway-api.yaml"
  rmdir "$dir"
  for crd in gatewayclasses gateways httproutes; do
    kubectl --context "$ctx" wait --for condition=Established --timeout=60s "crd/$crd.gateway.networking.k8s.io"
  done
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: gateway.networking.k8s.io/v1
kind: GatewayClass
metadata: {name: k8rs-none}
spec: {controllerName: k8rs.test/no-controller}
---
apiVersion: gateway.networking.k8s.io/v1
kind: Gateway
metadata: {name: front, namespace: lab}
spec:
  gatewayClassName: k8rs-none
  listeners:
    - {name: http, protocol: HTTP, port: 80}
---
apiVersion: gateway.networking.k8s.io/v1
kind: HTTPRoute
metadata: {name: front, namespace: lab}
spec:
  parentRefs: [{name: front}]
  rules:
    - backendRefs: [{name: orphan, port: 80}]
YAML
}

# One object of each extra kind the Resources tab lists, in namespace lab. The HPA has no metrics, so it stays inactive.
seed_kinds() {
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: batch/v1
kind: CronJob
metadata: {name: tick, namespace: lab}
spec:
  schedule: "* * * * *"
  suspend: true
  jobTemplate:
    spec:
      template:
        spec:
          restartPolicy: OnFailure
          containers:
            - {name: c, image: "busybox:1.36.1", command: ["date"]}
---
apiVersion: batch/v1
kind: Job
metadata: {name: broken-job, namespace: lab}
spec:
  backoffLimit: 0
  template:
    spec:
      restartPolicy: Never
      containers:
        - {name: c, image: "busybox:1.36.1", command: ["sh", "-c", "exit 1"]}
---
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata: {name: dead-end, namespace: lab}
spec:
  rules:
    - http:
        paths:
          - path: /missing
            pathType: Prefix
            backend: {service: {name: nothing-here, port: {number: 80}}}
          - path: /orphan
            pathType: Prefix
            backend: {service: {name: orphan, port: {number: 80}}}
---
apiVersion: autoscaling/v2
kind: HorizontalPodAutoscaler
metadata: {name: web, namespace: lab}
spec:
  scaleTargetRef: {apiVersion: apps/v1, kind: Deployment, name: web}
  minReplicas: 1
  maxReplicas: 10
  metrics:
    - type: Resource
      resource: {name: cpu, target: {type: Utilization, averageUtilization: 50}}
---
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: {name: web-allow-all, namespace: lab}
spec:
  podSelector: {matchLabels: {app: web}}
  policyTypes: [Ingress]
  ingress: [{}]
---
apiVersion: v1
kind: ConfigMap
metadata: {name: app-settings, namespace: lab}
data: {greeting: dummy-value-k8rs}
---
apiVersion: rbac.authorization.k8s.io/v1
kind: Role
metadata: {name: pod-reader, namespace: lab}
rules:
  - {apiGroups: [""], resources: [pods], verbs: [get, list]}
---
apiVersion: rbac.authorization.k8s.io/v1
kind: RoleBinding
metadata: {name: pod-reader, namespace: lab}
roleRef: {apiGroup: rbac.authorization.k8s.io, kind: Role, name: pod-reader}
subjects:
  - {kind: ServiceAccount, name: limited, namespace: lab}
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata: {name: data, namespace: lab}
spec:
  storageClassName: standard
  accessModes: [ReadWriteOnce]
  resources: {requests: {storage: 100Mi}}
---
apiVersion: v1
kind: Pod
metadata: {name: with-volume, namespace: lab}
spec:
  containers:
    - name: c
      image: busybox:1.36.1
      command: ["sh", "-c", "sleep infinity"]
      volumeMounts: [{name: data, mountPath: /data}]
  volumes:
    - {name: data, persistentVolumeClaim: {claimName: data}}
YAML
}

# Healthy objects the Problems tab must leave out, plus a pod to read logs from.
seed_healthy() {
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: apps/v1
kind: Deployment
metadata: {name: web, namespace: lab}
spec:
  replicas: 2
  selector: {matchLabels: {app: web}}
  template:
    metadata: {labels: {app: web}}
    spec:
      containers:
        - {name: c, image: "busybox:1.36.1", command: ["sh", "-c", "sleep infinity"]}
---
apiVersion: apps/v1
kind: StatefulSet
metadata: {name: db, namespace: lab}
spec:
  serviceName: db
  replicas: 1
  selector: {matchLabels: {app: db}}
  template:
    metadata: {labels: {app: db}}
    spec:
      containers:
        - {name: c, image: "busybox:1.36.1", command: ["sh", "-c", "sleep infinity"]}
---
apiVersion: v1
kind: Pod
metadata: {name: chatty, namespace: lab}
spec:
  containers:
    - name: c
      image: busybox:1.36.1
      command: ["sh", "-c", "i=0; while true; do i=$((i+1)); echo line $i; usleep 100000; done"]
---
apiVersion: v1
kind: Pod
metadata: {name: http, namespace: lab}
spec:
  containers:
    - {name: c, image: "busybox:1.36.1", command: ["busybox", "httpd", "-f", "-p", "8080"]}
YAML
}

# Objects that are valid but flagged: a PDB with no room, a Service with no pods, a PVC nothing can bind.
seed_reports() {
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: policy/v1
kind: PodDisruptionBudget
metadata: {name: web, namespace: lab}
spec:
  minAvailable: 2
  selector: {matchLabels: {app: web}}
---
apiVersion: v1
kind: Service
metadata: {name: orphan, namespace: lab}
spec:
  selector: {app: nothing}
  ports: [{port: 80}]
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata: {name: unbound, namespace: lab}
spec:
  storageClassName: none-such
  accessModes: [ReadWriteOnce]
  resources: {requests: {storage: 1Mi}}
YAML
}

# A CSR's request is immutable, so create it once. Only the CSR object is posted; the key is removed by name.
seed_csr() {
  if kubectl --context "$ctx" get csr k8rs-pending >/dev/null 2>&1; then return; fi
  local dir
  dir=$(mktemp -d)
  openssl genrsa -out "$dir/k.pem" 2048 2>/dev/null
  local req
  req=$(openssl req -new -key "$dir/k.pem" -subj "/CN=k8rs-pending" | base64 -w0)
  rm "$dir/k.pem"
  rmdir "$dir"
  kubectl --context "$ctx" apply -f - <<YAML
apiVersion: certificates.k8s.io/v1
kind: CertificateSigningRequest
metadata: {name: k8rs-pending}
spec:
  request: $req
  signerName: kubernetes.io/kube-apiserver-client
  usages: [client auth]
YAML
}

# A ServiceAccount that may only read pods, nodes and namespaces: events and the rest answer 403.
seed_limited() {
  kubectl --context "$ctx" apply -f - <<'YAML'
apiVersion: v1
kind: ServiceAccount
metadata: {name: limited, namespace: lab}
---
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRole
metadata: {name: limited}
rules:
  - apiGroups: [""]
    resources: [pods, nodes, namespaces]
    verbs: [get, list, watch]
---
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRoleBinding
metadata: {name: limited}
roleRef: {apiGroup: rbac.authorization.k8s.io, kind: ClusterRole, name: limited}
subjects:
  - {kind: ServiceAccount, name: limited, namespace: lab}
YAML
}

# Writes a kubeconfig for lab/limited to $1. The token never reaches stdout.
limited_kubeconfig() {
  local out=${1:?usage: $0 limited-kubeconfig <path>}
  local server
  server=$(kubectl --context "$ctx" config view --minify -o jsonpath='{.clusters[0].cluster.server}')
  kubectl --kubeconfig "$out" config set-cluster "$ctx" --server="$server" --embed-certs \
    --certificate-authority=<(kubectl --context "$ctx" -n lab get configmap kube-root-ca.crt -o jsonpath='{.data.ca\.crt}') >/dev/null
  kubectl --kubeconfig "$out" config set-credentials limited \
    --token="$(kubectl --context "$ctx" -n lab create token limited)" >/dev/null
  kubectl --kubeconfig "$out" config set-context limited --cluster="$ctx" --user=limited >/dev/null
  kubectl --kubeconfig "$out" config use-context limited >/dev/null
  chmod 600 "$out"
}

# Pod JSON for the Problems tab tests, and the workload fixtures of the kind-row tests. The hand-*.json files are built from these by hand and are not rewritten.
capture() {
  local dir=tests/fixtures/pods n pod
  mkdir -p "$dir"
  for n in crash clean-exit stopped killed oom bad-image bad-name bad-config init-crash unhealthy stuck; do
    kubectl --context "$ctx" -n lab get pod "$n" -o json >"$dir/$n.json"
  done
  pod=$(kubectl --context "$ctx" -n lab get pod -l app=web -o jsonpath='{.items[0].metadata.name}')
  kubectl --context "$ctx" -n lab get pod "$pod" -o json >"$dir/web.json"
  kubectl --context "$ctx" -n shop get pod worker -o json >"$dir/worker.json"
  pod=$(kubectl --context "$ctx" -n shop get pod -l job-name=migrate -o jsonpath='{.items[0].metadata.name}')
  kubectl --context "$ctx" -n shop get pod "$pod" -o json >"$dir/migrate.json"
  capture_object deployments deploy web lab
  capture_object statefulsets sts db lab
  capture_object daemonsets ds kindnet kube-system
  capture_object services svc kube-dns kube-system
  capture_object services svc orphan lab
  capture_object jobs job broken-job lab
  capture_object jobs job migrate shop
  capture_object cronjobs cronjob tick lab
  kubectl --context "$ctx" -n lab create job tick-manual-101503 --from=cronjob/tick --dry-run=client -o yaml \
    >tests/fixtures/cronjobs/tick-job.yaml
  capture_object hpas hpa web lab
  capture_object ingresses ingress dead-end lab
  capture_object networkpolicies networkpolicy web-allow-all lab
  capture_object pvcs pvc data lab
  capture_object pvcs pvc unbound lab
  capture_object configmaps cm app-settings lab
  capture_storage
  mkdir -p tests/fixtures/gateway-api
  kubectl --context "$ctx" get gatewayclass k8rs-none -o json >tests/fixtures/gateway-api/gatewayclass-k8rs-none.json
  kubectl --context "$ctx" -n lab get gateway front -o json >tests/fixtures/gateway-api/gateway-front.json
  kubectl --context "$ctx" -n lab get httproute front -o json >tests/fixtures/gateway-api/httproute-front.json
  mkdir -p tests/fixtures/rbac
  kubectl --context "$ctx" -n lab get role pod-reader -o json >tests/fixtures/rbac/role-pod-reader.json
  kubectl --context "$ctx" -n lab get rolebinding pod-reader -o json >tests/fixtures/rbac/rolebinding-pod-reader.json
  pod=$(kubectl --context "$ctx" -n lab get pod -l batch.kubernetes.io/job-name=broken-job -o jsonpath='{.items[0].metadata.name}')
  [ -n "$pod" ] || { echo "no pod for Job lab/broken-job; run seed-extra first" >&2; return 1; }
  kubectl --context "$ctx" -n lab get pod "$pod" -o json >tests/fixtures/jobs/broken-job-pod.json
  mkdir -p tests/fixtures/events
  kubectl --context "$ctx" -n lab get events -o json >tests/fixtures/events/lab-all.json
}

# The object as JSON plus the line `kubectl get` prints for it; tests compare the two.
capture_object() {
  local dir=tests/fixtures/$1
  mkdir -p "$dir"
  kubectl --context "$ctx" -n "$4" get "$2" "$3" -o json >"$dir/$3.json"
  kubectl --context "$ctx" -n "$4" get "$2" "$3" --no-headers >"$dir/$3.txt"
}

# The volume's name is generated, and only the StorageClass list prints ` (default)`.
capture_storage() {
  local pv
  pv=$(kubectl --context "$ctx" -n lab get pvc data -o jsonpath='{.spec.volumeName}')
  [ -n "$pv" ] || { echo "PVC lab/data has no volume; run seed-extra first" >&2; return 1; }
  mkdir -p tests/fixtures/pvs tests/fixtures/storageclasses
  kubectl --context "$ctx" get pv "$pv" -o json >tests/fixtures/pvs/data.json
  kubectl --context "$ctx" get pv "$pv" --no-headers >tests/fixtures/pvs/data.txt
  kubectl --context "$ctx" get storageclass standard -o json >tests/fixtures/storageclasses/standard.json
  kubectl --context "$ctx" get storageclass --no-headers | grep '^standard ' >tests/fixtures/storageclasses/standard.txt
}

exit_pod() {
  kubectl --context "$ctx" apply -f - <<YAML
apiVersion: v1
kind: Pod
metadata: {name: $1, namespace: lab}
spec:
  containers:
    - {name: c, image: "busybox:1.36.1", command: ["sh", "-c", "exit $2"]}
YAML
}

# Removes the Gateway objects and CRDs. A failed download leaves the CRDs and returns 1; the caller still cleans the rest.
unseed_gateway() {
  if ! kubectl --context "$ctx" get crd gateways.gateway.networking.k8s.io >/dev/null 2>&1; then
    echo "Gateway API CRDs not installed, skipping"
    return 0
  fi
  kubectl --context "$ctx" delete gatewayclass k8rs-none --ignore-not-found
  local dir
  dir=$(mktemp -d)
  if fetch_gateway "$dir"; then
    kubectl --context "$ctx" delete --ignore-not-found -f "$dir/gateway-api.yaml"
    rm -f "$dir/gateway-api.yaml"; rmdir "$dir"
  else
    rm -f "$dir/gateway-api.yaml"; rmdir "$dir"
    echo "Gateway API download or sha256 check failed: its CRDs stay installed" >&2
    return 1
  fi
}

unseed_extra() {
  local rc=0
  unseed_gateway || rc=1
  kubectl --context "$ctx" patch pod stuck -n lab --type=merge \
    -p '{"metadata":{"finalizers":null}}' 2>/dev/null || true
  kubectl --context "$ctx" delete csr k8rs-pending --ignore-not-found
  kubectl --context "$ctx" delete clusterrolebinding limited --ignore-not-found
  kubectl --context "$ctx" delete clusterrole limited --ignore-not-found
  kubectl --context "$ctx" delete namespace lab --ignore-not-found
  return $rc
}

case "${1:-}" in
  up) up ;;
  down) down ;;
  seed) seed ;;
  seed-extra) seed_extra ;;
  unseed-extra) unseed_extra ;;
  capture) capture ;;
  limited-kubeconfig) limited_kubeconfig "${2:-}" ;;
  *) echo "usage: $0 up|down|seed|seed-extra|unseed-extra|capture|limited-kubeconfig <path>" >&2; exit 2 ;;
esac
