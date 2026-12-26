# Project Map

Bookmarks. Updated in the same commit whenever a file is added, moved or deleted, or a new feature marker is opened. Kept short.

## Directories
- `src/` → Rust sources: `main.rs` (arguments, terminal setup, event loop), `app.rs` (`App` state, `handle_key`), `audit.rs` (`AuditEntry`, `audit_line`, `audit_path`, `AuditLog`: the file every write attempt is recorded in), `owner.rs` (`Owner`, `PodOwner`, `owner_of`, `read_owner`, `owned_replica_sets`: what stands behind a pod, and the ReplicaSets of a Deployment), `app/owner.rs` (`OwnerRead`, `refresh_owner`, `apply_owner`, `owner_text`: the owner of the pod whose popup is open), `ops.rs` (`Ops`, `Op`, `Target`, `ObjectRef`, `Workload`, `Checked`, `Verdict`, `Outcome`: the only file that writes to the cluster), `evict.rs` (`drain`, `Plan`, `Progress`, `Drained`: a drain from the cordon to the last pod, and its words), `restart.rs` (`consequence`: what a restart will do, in words), `delete.rs` (`consequence`, `warnings`: what deleting a pod will do, in words), `scale.rs` (`wanted_pods`, `scale_consequence`, `deletes_disks`, `hpa_warning`: the number of a scale, what it will do, whether disks go with it, and the HPA that sets it too), `app/scale.rs` (`ScaleInput`, `scale_key`: the number input), `follow.rs` (`Goal`, `Rollout`, `Counts`, `Before`, `progress`, `belongs_to`: how far a restart or scale is, in words), `app/follow.rs` (`Follow`, `apply_followed`, `refresh_follow`: that progress as a status line), `ui/scale.rs` (that input), `app/confirm.rs` (`Confirm`, `Stage`, `Status`, `OpRequest`, `Act`, `write_key`, `delete_key`, `apply_op`: the dialog of a write, its keys and the status line), `ui/drain.rs` (the rows of a drain in that dialog), `ui/confirm.rs` (that dialog and the status line), `marks.rs` (`Marks`, `MarksFile`: the contexts the user protects, one name per line in `~/.config/k8rs/marked-contexts`), `describe.rs` (the pure describe text: `Describe`, `EventRow`, `describe_pod`, `describe_node`, `policies_section`, `meta_section`, `selector_text`, `mask_env`), `describe/workloads.rs` (`describe_deployment`, `describe_statefulset`, `describe_daemonset`, `describe_service`, `describe_job`, `describe_cronjob`, `describe_hpa`, `describe_ingress`, `describe_network_policy`, `describe_pvc`, `describe_configmap`, `whole`), `describe/gateway.rs` (`describe_gateway_api`), `app/describe.rs` (`DescribeView`, `Subject`, describe keys, `apply_describe`, `line_count`), `ui/describe.rs` (describe view), `yaml.rs` (`Shown`, `shown`, `to_yaml`, `YamlDoc`, `YamlLine`, `yaml_doc`: the object as hidden-by-default YAML text), `app/resources.rs` (`Resources`, `KindRequest`, `request_kind`, `apply_kind`, `retry_kind`, `kind_state`, `groups`, `kinds_of`, `resources_key`: the Resources tab's state, keys and watch answers), `ui/resources.rs` (Resources tab: group and kind rows, table, in-table state blocks, `hints`, `command`, `kind_title`, `tab_names`, `shown_columns`), `app/contexts.rs` (`ContextPicker`, `ContextName` (raw and drawn copy), `open_contexts`, `contexts_key`, `reset_for_context`, `resume_view`: the context picker and the state rebuild on a switch), `app/guard.rs` (`is_protected`, `NamePrompt`, `ask_for_writes`, `apply_marks`, `apply_mark_change`, `type_name`: protected contexts and the prompt that asks for a context's name), `ui/guard.rs` (that prompt), `ui/contexts.rs` (the context picker popup), `ui/help.rs` (the help popup: the keys of the screen underneath), `app/reports.rs` (`request_reports`, `close_reports`, `apply_reports`: the start and stop of the Analysis lists; `Report`, `REPORTS`, `ReportState`, `report_state`, `refresh_reports`, `Drain`, `open_rows`, `analysis_key`: the open report, its state, rows and keys), `ui/analysis.rs` (Analysis tab: the row of reports, the nodes of Drain safety, the pods of one, the nodes of Capacity and Versions, the rows of Waste and Certificates, notes and states), `app/yaml.rs` (`YamlView`, `YamlRequest`, YAML keys incl. `v` reveal, `apply_yaml`, `yaml_rows`, `row_count`), `ui/yaml.rs` (YAML view), `app/logs.rs` (`LogView`, `LogEvent`, `EndReason`, log keys, `open_log`, `apply_log`, `end_reason`), `ui.rs` (`draw`), `ui/overview.rs` (Overview tab, Needs attention block), `ui/nodes.rs` (Nodes tab and node popup), `ui/pods.rs` (Pods tab, pod popup, filter prompt, namespace picker), `ui/problems.rs` (Problems tab and its popup), `ui/logs.rs` (log view, container picker, log key line), `ui/failure.rs` (header connection state, failure block, denied-pods notice), `theme.rs` (the only place colours live; the saved theme file), `drain.rs` (`drain_report`, `DrainReport`, `Blocker`, `PodRef`, `SkipReason`: what a drain of one node evicts, leaves and is blocked by; `drain_nodes`, `drain_rows`, `NodeDrain`: the same as rows and texts), `capacity.rs` (`capacity_report`, `CapacityRow`: requested, allocatable and limits per node as rows and texts; `total`, `fullest_node`, `Share`: the sum over all nodes for Overview; `pod_requests`, `pod_limits`, `cpu_millis`, `bytes`), `waste.rs` (`waste_report`, `WasteRow`, `WasteKind`: Services without a pod, unbound claims and piles of evicted pods as rows and texts), `versions.rs` (`version_rows`, `VersionRow`, `Skew`, `kubelet_skew`: each kubelet against the API server as rows and texts), `rules.rs` (`Finding`, `Problems`, `Sources`, `problems`, `overview_findings`, `explain_exit`, `pod_findings`, `pod_deadline`, `node_findings`, `node_deadline`, `event_findings`, `job_findings`, `hpa_findings`, `explain_pod`), `rules/volumes.rs` (`volume_finding`, `slow_start_diagnosis`: a pod that waits for a volume or starts too slowly), `k8s.rs` (kubeconfig client, `context_names`, `list_contexts`, API reads, `scoped_api`, `summarise`, pod groups), `k8s/command.rs` (`ShellCommand`, `named_command`, `filtered_command`: the command on the `$` line), `k8s/nodes.rs` (`NodeRow`, `list_nodes`, `slim_node`), `k8s/pods.rs` (`PodRow`, `Health`, `list_pods`, `slim`), `k8s/watch.rs` (`watch_kind`, `watch_with_relist` (a new LIST beside the running watch, asked for by `r`; every store, Resources kind and report list uses it), `KindUpdate`, `apply_update`), `k8s/events.rs` (`slim_event`, `event_time`, `trim_events`, `trim_events_keeping`, `EVENTS_MAX`: the Warning events store, `App.event_objs`; `EventListRow`, `trim_event_rows`, `EVENT_MESSAGE_MAX`: the Events kind's rows); the pod and node stores hold the watched `Pod` / `Node` objects (`App.pod_objs`, `App.node_objs`) and derive the rows from them, `k8s/logs.rs` (`LogBuffer`, `read_lines`, `stream_logs`, `log_targets`, `default_container`), `k8s/kinds.rs` (`TableRow` (`sort`, `detail`), `Mark`, `KindRow`, `columns`, `table_row`, `row_of`, `row_order`, `KindGroup`, `KindId`, `KindEntry`, `KINDS`: the Resources row layer and kind registry), `k8s/workloads.rs` (`DeploymentRow`, `StatefulSetRow`, `DaemonSetRow`), `k8s/services.rs` (`ServiceRow`), `k8s/jobs.rs` (`JobRow`, `CronJobRow`, `slim_job`), `k8s/hpas.rs` (`HpaRow`, `metric_texts`, `slim_hpa`), `k8s/ingresses.rs` (`IngressRow`, `IngressClassRow`), `k8s/network_policies.rs` (`NetworkPolicyRow`, `selects_pod`, `slim_policy`), `k8s/gateway.rs` (`GatewayKind`, `gateway_api`, `gateway_row`, and the JSON readers `conditions`, `parents`, `target_text` the describe view shares), `k8s/summary.rs` (`Summary`, `Fact`, `Live`: the sentence and facts of a Resources row, one function per kind), `k8s/storage.rs` (`PvcRow`, `PvRow`, `StorageClassRow`), `k8s/access.rs` (`ServiceAccountRow`, `RoleRow`, `RoleBindingRow`, `ClusterRoleRow`, `ClusterRoleBindingRow`), `k8s/reports.rs` (`ReportData`, `ReportList`, `ReportUpdate`, `certificate_api`, the `slim_*` of the five report kinds), `k8s/config_maps.rs` (`ConfigMapRow`, `ConfigMapKeys`, `key_sizes`, `bytes_text`), `k8s/failure.rs` (`ApiFailure`, `Failure`, `classify`, `Loaded`, `loaded_failure`), `k8s/setup.rs` (kubeconfig errors before the TUI, `read_kubeconfig`), `k8s/clashes.rs` (`name_clashes`, `Clashes`, `KubeFile`: the contexts two kubeconfig files define differently, with a warning each), `certs.rs` (certificate expiry, `cert_info`, thresholds), `cert_report.rs` (`cert_rows`, `CertRow`, `csr_rows`, `CsrState`, `cert_manager_rows`: signing requests, the kubeconfig's certificates and those of cert-manager as rows and texts)
- `docs/screens.md` → TUI layout, palette, keys and every state as 120×36 / 80×24 mockups; binding for `src/` screens
- `img/logo.png` → the logo at the top of both READMEs
- `docs/demo.gif` → README animation: Overview, Nodes and Pods tabs captured from the running TUI against `kind-k8rs`
- `tests/fixtures/` → test data: `deployments/web`, `statefulsets/db`, `daemonsets/kindnet`, `services/{kube-dns,orphan}`, `jobs/{broken-job,migrate}` (+ `broken-job-pod`), `cronjobs/tick`, `ingresses/dead-end`, `networkpolicies/web-allow-all`, `pvcs/{data,unbound}`, `pvs/data`, `configmaps/app-settings`, `storageclasses/standard` (JSON plus the `kubectl get --no-headers` line), `rbac/{role,rolebinding}-pod-reader` and `gateway-api/{gatewayclass-k8rs-none,gateway-front,httproute-front}` (JSON only), `cert.pem` (self-signed certificate, no key), `kubeconfig/minimal.yaml` (one fake cluster, context and user, no credentials), `nodes/` (`ready`, `not-ready` captured from `kind-k8rs`), `pods/` (pod JSON captured from `kind-k8rs` by `cluster.sh capture`, plus two `hand-*` variants)
- `clippy.toml` → bans every write call of kube outside `src/ops.rs` (decision 014); a kube update goes through the list again
- `deny.toml` → `cargo deny check` policy: license allowlist, crates.io only (decisions 002, 003)
- `scripts/cluster.sh` → local kind test cluster: `up`, `down`, `seed`, `seed-extra` (problem pods plus one object of each extra kind, and the pinned Gateway API CRDs with a GatewayClass, Gateway and HTTPRoute), `unseed-extra`, `capture`, `limited-kubeconfig <path>` (context `kind-k8rs`)

## Feature index
Counterparts of the `--- START FEATURE: <name> ---` markers in the code. To search:
`grep -rn "FEATURE: <name>" --exclude-dir=.git --exclude-dir=.claude --exclude-dir=tmp --exclude-dir=target --exclude-dir=docs --exclude=CLAUDE.md .`

| Feature | Where |
|---|---|
| terminal-lifecycle | src/main.rs |
| key-map | src/app.rs |
| too-small-screen | src/ui.rs |
| kube-connect | src/k8s.rs |
| safe-error-text | src/k8s.rs |
| hide-in-message | src/k8s.rs |
| shell-command | src/k8s/command.rs |
| kubeconfig-certs | src/certs.rs |
| pod-groups | src/k8s.rs |
| node-row | src/k8s/nodes.rs |
| pod-row | src/k8s/pods.rs |
| format-age | src/ui.rs |
| needs-attention | src/ui/overview.rs |
| how-full | src/ui/overview.rs |
| watch-kind | src/k8s/watch.rs |
| classify-failure | src/k8s/failure.rs |
| setup-errors | src/k8s/setup.rs |
| pods-fallback | src/k8s.rs |
| failure-screen | src/ui/failure.rs |
| pod-rules | src/rules.rs |
| node-rules | src/rules.rs |
| event-rules | src/rules.rs |
| volume-rules | src/rules/volumes.rs |
| job-rules | src/rules.rs |
| hpa-rules | src/rules.rs |
| saved-theme | src/theme.rs |
| audit-log | src/audit.rs |
| write-gate | src/ops.rs |
| restart-text | src/restart.rs |
| scale-text | src/scale.rs |
| delete-text | src/delete.rs |
| scale-input | src/app/scale.rs |
| confirm-write | src/app/confirm.rs |
| rollout-progress | src/follow.rs |
| follow-write | src/app/follow.rs |
| write-task | src/main.rs |
| pod-owner | src/owner.rs |
| marked-contexts | src/marks.rs |
| production-guard | src/app/guard.rs |
| log-buffer | src/k8s/logs.rs |
| stream-logs | src/k8s/logs.rs |
| describe-meta | src/describe.rs |
| mask-env | src/describe.rs |
| describe-pod | src/describe.rs |
| describe-node | src/describe.rs |
| describe-workloads | src/describe/workloads.rs |
| describe-gateway-api | src/describe/gateway.rs |
| yaml-shown | src/yaml.rs |
| loaded-state | src/k8s/failure.rs |
| report-data | src/k8s/reports.rs |
| drain-report | src/drain.rs |
| drain-rows | src/drain.rs |
| drain-node | src/evict.rs |
| pod-requests | src/capacity.rs |
| capacity-report | src/capacity.rs |
| waste-report | src/waste.rs |
| version-report | src/versions.rs |
| certificate-report | src/cert_report.rs |
| kind-rows | src/k8s/kinds.rs |
| resources-keys | src/app/resources.rs |
| deployment-row | src/k8s/workloads.rs |
| statefulset-row | src/k8s/workloads.rs |
| daemonset-row | src/k8s/workloads.rs |
| service-row | src/k8s/services.rs |
| job-row | src/k8s/jobs.rs |
| cronjob-row | src/k8s/jobs.rs |
| hpa-row | src/k8s/hpas.rs |
| ingress-row | src/k8s/ingresses.rs |
| ingress-class-row | src/k8s/ingresses.rs |
| network-policy-row | src/k8s/network_policies.rs |
| pod-policies | src/k8s/network_policies.rs |
| gateway-api-row | src/k8s/gateway.rs |
| pvc-row | src/k8s/storage.rs |
| pv-row | src/k8s/storage.rs |
| storage-class-row | src/k8s/storage.rs |
| configmap-row | src/k8s/config_maps.rs |
| service-account-row | src/k8s/access.rs |
| role-row | src/k8s/access.rs |
| role-binding-row | src/k8s/access.rs |
| cluster-role-row | src/k8s/access.rs |
| cluster-role-binding-row | src/k8s/access.rs |
| hide-config-values | src/yaml.rs |
| hide-route-values | src/yaml.rs |
| event-list-row | src/k8s/events.rs |
| row-summary | src/k8s/summary.rs |
| service-pods | src/k8s/services.rs |
| context-names | src/k8s.rs |
| name-clashes | src/k8s/clashes.rs |
| context-reset | src/app/contexts.rs |
| switch-context | src/main.rs |

## Shared helpers
Look here before writing something new. If something already does the job, don't write it again.

| What it does | Where |
|---|---|
| role styles for every flavour, 16-colour fallback (`theme`, `truecolor`) | src/theme.rs |
| whether the context is protected (`is_protected`), and whether its name was typed since (`App.writes_on`); a protected context without it offers no write, `ask_for_writes` opens the prompt; match marks with `App.raw_context`, never with the drawn `App.context` | src/app/guard.rs |
| a write to the cluster: `write_ops` (`App.ops` is private) gives the `Ops` of the connected context when `--read-only`, a name clash or a protection does not forbid it; `Ops::dry_run`, `apply`, `apply_unless` (taken back while nothing was sent) and `cancel` write the audit lines (decision 016); `connect_ops` builds it on every connection, with `Cluster.watch_client`, which never repeats a request | src/app/guard.rs, src/ops.rs, src/k8s.rs |
| the controller of an object, by its owner references (`controller`); the Deployment, StatefulSet or DaemonSet behind a pod as a `Target` with its uid (`owner_of`, `read_owner`; for the open popup or a waiting `t` or `s` (`OwnerWait`) `App.owner`, asked for by `refresh_owner` once per batch of updates); whether it has a number of pods to set (`Workload::can_scale`) | src/owner.rs, src/app/owner.rs, src/ops.rs |
| a write from the UI: a key is an `Act` for `write_key`, which finds the workload of the row or behind the pod, or has its own function when it acts on the row itself (`delete_key`, `cordon_key`, `drain_key`); both ask `may_write` first; `open_confirm` opens the dialog and pushes an `OpRequest`; `begin_op` runs its steps (`Step`: check, send, cancel; a `Stop` only tells the running drain, `halt_drains`) one after the other, `apply_op` takes the answer by dialog id; whether a write key works here is `offers_writes`; leaving waits for the audit line (`finish_op`) | src/app/confirm.rs, src/app/guard.rs, src/main.rs |
| the box of a write dialog, with its title, rows and keys (`draw_dialog`), the whole name of its object when the title cuts it (`object_rows`), and the rows of a marked message or a sentence in it (`marked_text`, `sentence`) | src/ui/confirm.rs |
| the status line above `$`, gone with the next key after it was drawn (`App.status`, `say`, `clear_status`, `saw_status`, `draw_status`); under it the progress of the last restart or scale, which stays until it is over (`App.follow`); which of the two is drawn is `shown_status` | src/app/confirm.rs, src/app/follow.rs, src/ui/confirm.rs |
| the pods of a Deployment, StatefulSet or DaemonSet, without a read of its ReplicaSets (`belongs_to`) | src/follow.rs |
| an object's name for a sentence, cleaned and cut (`Target::label`, `object_label`); what a write changes, whatever its kind (`Op::object`, `ObjectRef`), and the workload behind it when there is one (`Op::workload`) | src/ops.rs |
| end a call to the API server at a limit of its own (`within`) | src/k8s.rs |
| read or change the marks file off the event loop, one job after the other (`start_marks_worker`, `MarkJob`); leaving waits up to 2 s for a change (`finish_marks`) | src/main.rs |
| a context name as it is drawn and typed, never blank (`shown_name`) | src/app/contexts.rs |
| k8rs's own directory under an XDG base directory or its default in the home directory (`user_dir`) | src/theme.rs |
| rounded block with a `─ name` title (`titled_block`; `styled_title_block` for a title in another colour) | src/ui.rs |
| cut text to a width with `…` (`fit_text`) | src/ui.rs |
| key-line hints that fit the width, always ending `? help  q quit` (`fit_hints`) | src/ui.rs |
| AGE as kubectl prints it (`format_age`) | src/ui.rs |
| certificate days left at a given moment, its ok / warn / error threshold and the texts of both (`cert_info`, `days_left`, `level`, `days_text`, `date_text`) | src/certs.rs |
| the cluster address for the screen, without user, password and query, or `None` when a badly written password may have cut it (`display_server`); `connect` then refuses; give it the kubeconfig's own text (`server_of`), not `Config::cluster_url` | src/k8s.rs |
| drop control characters and emoji skin tones from API / kubeconfig text before drawing, and rewrite the emoji and half-width kana ratatui measures differently from terminals (`strip_control`); run it again on text cut after it, or half of a joined emoji can stay | src/k8s.rs |
| an event, condition or container status message without what follows the `?` of its addresses and without the command or mount options it repeats: cut for a row or a `Finding` (`bounded_message`), whole (`message_text`), or with a placeholder (`hide_in_message`); run it on the raw text, before any cut | src/k8s.rs |
| read the kubeconfig the way kubectl does: missing `$KUBECONFIG` entries skipped, first file wins, and the contexts that hides something for (`read_kubeconfig`, `Clashes`; for the connected context `App.name_clash`, where writes are off) | src/k8s/setup.rs |
| list a resource page by page, one page held at a time (`for_each_page`) | src/k8s.rs |
| a `kubectl` command with object names and flags, for the `$` line (`named_command`): a name is quoted when a shell (bash, zsh or fish) would read more than a name in it, and the names go after `--` when one starts with `-`; CSR, PodDisruptionBudget and RBAC names need not be DNS names; the same for a list and its `/` filter (`filtered_command`); all are a `ShellCommand`, the only thing `draw_command` takes: fixed text (`From<&'static str>`, `then`) or a quoted part (`word`, `namespace`), never a `String` | src/k8s/command.rs |
| the namespace picker's highlighted row in the current list, by name and clamped when the name is gone (`Picker`, `picker_row`); the pickers key and draw code both resolve through it | src/app.rs, src/ui/pods.rs |
| the `/` filter: case-insensitive substring of the pod name only (`name_matches`); the rows on screen after scope and filter (`visible_pods`); how many rows the open tab's table has (`table_len`) | src/app.rs |
| watch a kind (LIST once, then changes; a new LIST after a failed reconnect, decision 011) into a channel (`watch_kind`); fold an update into sorted rows (`apply_update`), whole objects by namespace and name (`by_key`); the same for a store that shows its failure, which only a new LIST clears (`apply_watched`); an always-on store's watch, forwarded with its epoch (`watch_store`, listed in `start_watchers`) | src/k8s/watch.rs, src/main.rs |
| the findings of one pod (`findings_of`), and the count of running pods (`running_pods`) | src/app.rs |
| popup block with a key hint in its bottom border (`popup_block`), a detail popup with its keys under a rule (`PopupText`, `fit_popup`, `popup_chrome`, `draw_popup`), `▶` selectable table (`selectable_table`), table scrollbar (`draw_scrollbar`) | src/ui.rs |
| any API error as `ApiFailure { LoginExpired, Denied, NotFound, Unreachable, Other }` (`classify` for a `kube::Error`, `Failure::from_error` for an `anyhow` chain or watcher error: kind + safe text) | src/k8s/failure.rs |
| the text for a proxy k8rs cannot use, without its user and password (`unsupported_proxy`, for a `kube::Error`; `has_fragment` catches in `connect` what the parsed address no longer shows) | src/k8s.rs |
| centred message lines in a block body: loading, empty, error (`draw_message`) | src/ui.rs |
| findings of every pod, node, probe-failing pod (events), failed Job and HPA that cannot scale, sorted, plus the next moment one appears (`problems(&Sources, now)`; a pod of a failed Job gets no row); the Overview reads only pod and node findings (`overview_findings`); the event loop sleeps until `wake_in`; a probe event is `is_probe_event`, and one of a pod that is ready with no stop since is dropped; the watch asks for `POD_EVENTS` and the store keeps `is_rule_event` | src/rules.rs, src/app.rs |
| findings of one pod with its own events (`explain_pod`: a missing volume replaces the rest), for Problems and describe; without events `pod_findings` | src/rules.rs, src/rules/volumes.rs |
| log text, bounded and safe: strip, cut at 4096 bytes, keep 5000 lines, count the dropped (`LogBuffer`); a reader that never holds more than one line's cap (`read_lines`); a followed stream fills a bounded sink and wakes the loop once (`stream_logs`) | src/k8s/logs.rs, src/main.rs |
| a name typed by hand to confirm: the keys (`type_name`) and the `Name` rows with the cursor (`typed_name`) | src/app/guard.rs, src/ui/guard.rs |
| name, namespace, created, labels and annotations of any object, without the annotations `is_hidden_annotation` names (`meta_section`); a label selector as kubectl prints it (`selector_text`); events as rows, oldest first (`event_rows`) | src/describe.rs |
| a workload object as a describe view keeps it: template env blanked, hidden annotations dropped (`whole`; `Shown` gives the YAML view the same masking); its watch is one `watch_whole` arm in `watch_object` | src/describe/workloads.rs, src/yaml.rs, src/main.rs |
| blank every env value, command and argument and probe / lifecycle hook exec command, HTTP header value and path query of a pod spec and drop its volumes (`mask_env`, or `mask_env_with` for a placeholder, volumes kept; `mask_list` for one list of texts); the describe view applies it before it keeps a pod | src/describe.rs, src/main.rs |
| an object as YAML without `managedFields`, and, unless revealed, without the values `Shown::mask_values` hides (env, commands and arguments, HTTP headers and path queries, ConfigMap, volume settings), the address queries and commands in its status messages (`Shown::messages_mut`; a new kind with conditions overrides it) or the hidden annotations, on the object or a template inside it (`inner_metas_mut`) (`shown`, `to_yaml`); an annotation that can repeat a hidden value, whichever tool wrote it, is told by `is_hidden_annotation` (`src/describe.rs`); the view's finished lines are built where the watch delivers the object (`yaml_doc`) | src/yaml.rs, src/main.rs |
| a describe row that goes on in the next lines instead of being cut: a free row (`long_row`), a list under its key (`long_fact`), a rule (`wrap_rule`); all by `wrap`, whose lines are joined by `\n` in one `Row`, counted by `line_count` and coloured by `row_lines` | src/describe/workloads.rs, src/app/describe.rs, src/ui/describe.rs |
| cut text into rows by cells, a wide character as two (`hard_wrap`); a YAML line's screen rows, counted and drawn from the same function (`yaml_rows`, `row_count`) | src/app/yaml.rs |
| the rows a log, describe or YAML view shows, less the 403 notice's row (`log_rows`, `stale_failure`) | src/app/logs.rs |
| one screen line of untrusted text: control characters stripped, cut at 4096 bytes (`cut_line`) | src/k8s/logs.rs |
| stop a view's background task unless its view is the open one (`sync_task`, used by `sync_log`, `sync_describe`, `sync_yaml`) | src/main.rs |
| a list or watch result as a per-kind state: ready, denied, not installed, login expired, failed (`Loaded`, exported as `KindLoaded`; `loaded_failure` for a `Failure` the watch delivered; `Loaded::map`; never for a `get` of one object); the Resources kind's state is `kind_state` | src/k8s/failure.rs |
| the `/` prompt's text for the open tab (`filter_mut`); the groups and the kinds of one, in registry order (`groups`, `kinds_of`) | src/app.rs, src/app/resources.rs |
| a row of tabs with one highlighted (`tab_row`): the tab bar, the Resources group and kind rows | src/ui.rs |
| any kind as a Resources table row: implement `KindRow`, then `row_of::<R>` (the watch's converter); sort with `row_order`; text drawn after the name but not part of it is `KindRow::suffix` (` (default)`); how the object does is `KindRow::mark` (`Mark`, `ready_mark`; `row_of` makes a deleted object `Warn`), drawn by `mark_symbol` and `mark_style`; its sentence and facts are `KindRow::summary`, built only with `sentence`, `fact` and `gauge` (`src/k8s/summary.rs`), which strip and cut, and drawn by `draw_summary`; a Service's mark and pod count come at draw time from `pods_behind` (`src/app/resources.rs`; whether the pod list can speak for a namespace is `pods_known`, also used for a Job's pods) over `service_pods`, `pods_mark` and `with_pods`; a kind with no describe or YAML view is left out by `has_describe` / `has_yaml`; the `/` filter on rows is `filter_rows` | src/k8s/kinds.rs, src/app.rs |
| a kind without k8s-openapi types as a Resources row: read the `DynamicObject`'s JSON with `text_at` and `items`, build the box with `plain` and `list` (`src/k8s/summary.rs`), then `mark_deleted`; whether a condition is good, bad or unknown is `conditions` (some are bad when `True`) | src/k8s/gateway.rs, src/k8s/kinds.rs |
| a table column that is an age (Job `DURATION`, CronJob `LAST SCHEDULE`): `KindRow::ages` gives the timestamp, `full_cells` draws it at draw time like `AGE` | src/k8s/kinds.rs, src/ui/resources.rs |
| an `Api` for all namespaces or one (`scoped_api`); the Resources watch of the current kind, replaced on a kind or namespace change (`request_kind`, `begin_kind`, `sync_kind`) | src/k8s.rs, src/app/resources.rs, src/main.rs |
| what an Analysis report shows, worked out once per batch of updates and never while drawing: a store change sets `Drain.stale`, `refresh_reports` clears it (`drain_nodes`, `drain_rows`, `capacity_report`, `waste_report`, `version_rows`, `cert_rows`; what depends on the time, days left and AGE, is worked out while drawing); a new report is a `Report` in `REPORTS`, with its lists in `report_state` | src/app/reports.rs, src/drain.rs, src/capacity.rs, src/waste.rs, src/versions.rs, src/cert_report.rs |
| `Note` lines above a table (`draw_notes`), the split into a table and the box of its row (`summary_split`, `draw_summary`), a box's text (`plain`), column widths (`natural_widths`), a block that closes with a key (`view_block`) | src/ui/problems.rs, src/ui/resources.rs, src/k8s/summary.rs, src/ui.rs |
| a list only the Analysis reports read: a `ReportList` in `ReportData`, its `slim_*`, a `ReportUpdate` arm and a `watch_report` in `begin_reports`; watched while the tab is open, a late answer dropped by `ReportData.id`; read it with `state`. A `ReportList` also holds the policies of an open pod describe (`DescribeView.policies`) | src/k8s/reports.rs, src/main.rs, src/app/describe.rs |
| read the kubeconfig context names off the loop thread; `x` sets `contexts_loading`, `Msg::Contexts` opens the picker only while it is set (`read_contexts`, `open_contexts`) | src/main.rs, src/app/contexts.rs |
| leave a context: every watch stopped, the state rebuilt, answers of the old one dropped by epoch (`switch_context`, `leave_context`, `reset_for_context`); a new store or watch is added to `reset_for_context` and `leave_context` and to their tests | src/main.rs, src/app/contexts.rs |
| the Events kind: its rows come from `EventListRow` (`KindRow`), ordered by `lastTimestamp` through `TableRow.sort` (none first, as kubectl); `Enter` sets `App.detail` and the popup draws `TableRow.detail`; `MESSAGE` is the one column that takes the spare width (`FLEX`) | src/k8s/events.rs, src/k8s/kinds.rs, src/ui/resources.rs |
| read the API server's version again: set `App.version_request`; the event loop starts the read (`begin_version`, `read_version_again`), and `apply_version` puts the answer in the header, Overview and Versions | src/app/reports.rs, src/main.rs, src/k8s.rs |
| a Kubernetes quantity as whole millicores or bytes, rounded up, `None` when it is not one (`cpu_millis`, `bytes`); what the scheduler charges a pod and its limits (`pod_requests`, `pod_limits`) | src/capacity.rs |
| whether a node is Ready (`is_ready`) or closed to new pods (`cordoned`) | src/k8s.rs, src/k8s/nodes.rs |
| whether a Service has a selector that no live pod of its namespace matches (`matches_no_pod`); the same rule as the pod count of Resources; Waste judges Services and Ingress backends with it | src/k8s/services.rs |
| whether a label selector matches an object's labels, every operator, an empty selector matching all (`labels_match`); a missing selector is the caller's case | src/k8s.rs |
| pasted text: `handle_paste`, the only way in; a new text input takes a paste only if it is added there | src/app.rs |
| tests: a function's time grows linearly with its input, two sizes compared instead of a fixed limit (`assert_linear`) | src/k8s.rs |
