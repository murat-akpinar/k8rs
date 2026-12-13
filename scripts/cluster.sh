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

case "${1:-}" in
  up) up ;;
  down) down ;;
  seed) seed ;;
  *) echo "usage: $0 up|down|seed" >&2; exit 2 ;;
esac
