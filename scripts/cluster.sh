#!/usr/bin/env bash
# Local kind test cluster for k8rs. Touches only the kind-k8rs context.
set -euo pipefail

name=k8rs
ctx="kind-$name"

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
metadata: {name: init-crash, namespace: lab}
spec:
  initContainers:
    - {name: init, image: "busybox:1.36.1", command: ["sh", "-c", "exit 1"]}
  containers:
    - {name: c, image: "busybox:1.36.1", command: ["sh", "-c", "sleep infinity"]}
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

unseed_extra() {
  kubectl --context "$ctx" patch pod stuck -n lab --type=merge \
    -p '{"metadata":{"finalizers":null}}' 2>/dev/null || true
  kubectl --context "$ctx" delete namespace lab --ignore-not-found
}

case "${1:-}" in
  up) up ;;
  down) down ;;
  seed) seed ;;
  seed-extra) seed_extra ;;
  unseed-extra) unseed_extra ;;
  *) echo "usage: $0 up|down|seed|seed-extra|unseed-extra" >&2; exit 2 ;;
esac
