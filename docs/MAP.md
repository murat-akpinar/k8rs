# Project Map

Bookmarks. Updated in the same commit whenever a file is added, moved or deleted, or a new feature marker is opened. Kept short.

## Directories
- `src/` → Rust sources: `main.rs` (arguments, terminal, event loop, tasks), `app.rs` + `app/` (state, keys), `ui.rs` + `ui/` (drawing), `theme.rs` (colours), `k8s.rs` + `k8s/` (client, reads, watch, rows per kind), `describe.rs` + `describe/` and `yaml.rs` (object text), `rules.rs` + `rules/` (findings), `ops.rs` (the only file that writes to the cluster), `evict.rs`, `restart.rs`, `undo.rs`, `scale.rs`, `delete.rs`, `approve.rs`, `cronjob.rs`, `shell.rs`, `forward.rs`, `follow.rs`, `owner.rs`, `edit.rs`, `changes.rs` (what a write does, in words, and its progress), `audit.rs`, `marks.rs` (files k8rs writes), `kubeconfigs.rs` (the list of added kubeconfig files), `tty.rs` (the terminal's raw keys), `login.rs` (runs the login program of a kubeconfig user), `drain.rs`, `capacity.rs`, `waste.rs`, `versions.rs`, `certs.rs`, `cert_report.rs` (Analysis reports)
- `docs/screens.md` → TUI layout, palette, keys and every state as 120×36 / 80×24 mockups; binding for `src/` screens
- `img/logo.png` → the logo at the top of both READMEs
- `img/tour-2.gif`, `img/screenshots/` → the animation and the stills of both READMEs, captured from the running TUI against `kind-k8rs` at 112×32 (narrow enough to leave out the kernel version of the computer); give a new animation a new name, browsers keep the old one
- `docs/test/README.md` → bookmark page of the tests: suites, commands, backup and restore, and one record per tested change
- `docs/last.md` → what three reviews found before the closure of Phase 9, and what was done about it
- `docs/last-control.md` → what two Kubernetes experts and a manager found in the whole app after Phase 9; the boxes of Phase 10 come from it
- `docs/last-control-2.md` → the same control done again: which findings are gone, and the new ones, boxes of Phase 10 too
- `tests/closed_terminal.rs` → runs the built binary with a stderr that cannot be written
- `tests/hand_over.rs` → runs the built binary in a terminal of its own (`script`), gives that terminal to another program (`K8RS_TEST_HAND_OVER`, debug builds only), and checks what a login program gets
- `tests/start.rs` → runs the built binary and checks what it says when it starts with only added kubeconfig files, with `--context`, and with a kubeconfig from a pipe
- `tests/fixtures/` → test data: `deployments/web`, `statefulsets/db`, `daemonsets/kindnet`, `services/{kube-dns,orphan}`, `jobs/{broken-job,migrate}` (+ `broken-job-pod`), `cronjobs/tick` (+ `tick-job.yaml`, the Job kubectl makes from it), `ingresses/dead-end`, `networkpolicies/web-allow-all`, `pvcs/{data,unbound}`, `pvs/data`, `configmaps/app-settings`, `storageclasses/standard` (JSON plus the `kubectl get --no-headers` line), `rbac/{role,rolebinding}-pod-reader` and `gateway-api/{gatewayclass-k8rs-none,gateway-front,httproute-front}` (JSON only), `cert.pem` (self-signed certificate, no key), `csrs/` (certificate requests, no key: two groups, a node with host names, no user name, and four that k8rs must refuse), `kubeconfig/minimal.yaml` (one fake cluster, context and user, no credentials), `nodes/` (`ready`, `not-ready` captured from `kind-k8rs`), `pods/` (pod JSON captured from `kind-k8rs` by `cluster.sh capture`, plus two `hand-*` variants)
- `clippy.toml` → bans every write call of kube outside `src/ops.rs` (decision 014); a kube update goes through the list again; also limits a function to 50 lines
- `deny.toml` → `cargo deny check` policy: license allowlist, crates.io only (decisions 002, 003)
- `.github/workflows/release-binary.yml` → builds the static Linux binary of a published release and adds it with its SHA-256; can be started by hand for a tag (decision 033)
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
| label-filter | src/k8s/label_filter.rs |
| pod-sort | src/app.rs |
| pods-of | src/app/pods_of.rs |
| go-to-kind | src/app/jump.rs |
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
| added-kubeconfig | src/k8s/setup.rs |
| added-files | src/kubeconfigs.rs |
| found-files | src/k8s/found.rs |
| add-file | src/app/add_file.rs |
| pods-fallback | src/k8s.rs |
| failure-screen | src/ui/failure.rs |
| command-rows | src/ui/failure.rs |
| pod-rules | src/rules.rs |
| node-rules | src/rules.rs |
| event-rules | src/rules.rs |
| volume-rules | src/rules/volumes.rs |
| job-rules | src/rules.rs |
| hpa-rules | src/rules.rs |
| create-rules | src/rules/creates.rs |
| saved-theme | src/theme.rs |
| audit-log | src/audit.rs |
| write-gate | src/ops.rs |
| restart-text | src/restart.rs |
| undo-text | src/undo.rs |
| scale-text | src/scale.rs |
| delete-text | src/delete.rs |
| approve-text | src/approve.rs |
| cronjob-text | src/cronjob.rs |
| cronjob-run | src/cronjob.rs |
| scale-input | src/app/scale.rs |
| confirm-write | src/app/confirm.rs |
| rollout-progress | src/follow.rs |
| follow-write | src/app/follow.rs |
| write-task | src/main.rs |
| pod-owner | src/owner.rs |
| pod-shell | src/shell.rs |
| port-forward | src/forward.rs |
| login-program | src/login.rs |
| edit-file | src/edit.rs |
| line-diff | src/changes.rs |
| edit-changes | src/changes.rs |
| run-editor | src/edit.rs |
| marked-contexts | src/marks.rs |
| production-guard | src/app/guard.rs |
| search-view | src/app/search.rs |
| copy-text | src/app/copy.rs |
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
| used-by | src/k8s/used_by.rs |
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
| whether the nodes were never read (`unread_nodes`) or may not be (`denied_nodes`); an empty node list alone does not say that a cluster has none | src/app.rs |
| the `$` text for every pod the user may read (`read_pods`); the lines of a 403 block (`denied_lines`), cut to `state_room` | src/ui.rs, src/ui/analysis.rs, src/ui/resources.rs |
| whether a failure stands in place of the Resources table (`kind_failed`), so keys of the table do not work | src/app/resources.rs |
| whether `q` quits now (`q_quits`): not while it is text, or while a write runs; a new text input is added there; for the dialog under the help `dialog_lets_quit` | src/app.rs |
| role styles for every flavour, 16-colour fallback (`theme`, `truecolor`) | src/theme.rs |
| whether the context is protected (`is_protected`), and whether its name was typed since (`App.writes_on`); a protected context without it offers no write, `ask_for_writes` opens the prompt; ask `Marks::covers` with `App::context_id`, never with the drawn `App.context`: a name mark covers that name in every file, and a context of an added file is covered until it has an exception of its own (decision 026) | src/app/guard.rs |
| a write to the cluster: `write_ops` (`App.ops` is private) gives the `Ops` of the connected context when `--read-only`, a name clash or a protection does not forbid it; `Ops::dry_run`, `apply`, `apply_unless` (taken back while nothing was sent) and `cancel` write the audit lines (decision 016); `connect_ops` builds it on every connection, with `Cluster.watch_client`, which never repeats a request | src/app/guard.rs, src/ops.rs, src/k8s.rs |
| the controller of an object, by its owner references (`controller`); the Deployment, StatefulSet or DaemonSet behind a pod as a `Target` with its uid (`owner_of`, `read_owner`; for the open popup or a waiting `t` or `s` (`OwnerWait`) `App.owner`, asked for by `refresh_owner` once per batch of updates); whether it has a number of pods to set (`Workload::can_scale`); how the version of its ReplicaSet stands (`Standing`, `read_standing`), read beside the owner in Problems only; the versions of a namespace without their annotations and templates (`Version`, `read_versions`), and one whole (`read_version`) | src/owner.rs, src/app/owner.rs, src/ops.rs |
| a write from the UI: a key is an `Act` for `write_key`, which finds the workload of the row or behind the pod, (`undo_goal` for `u` in Problems) or has its own function when it acts on the row itself (`delete_key`, `cordon_key`, `drain_key`, `approve_key`, `suspend_key`, `run_key`; the row of the Resources table is `selected_row`); both ask `may_write` first; `open_confirm` opens the dialog and pushes an `OpRequest`; `begin_op` runs its steps (`Step`: check, send, cancel; a `Stop` only tells the running drain, `halt_drains`) one after the other, `apply_op` takes the answer by dialog id; `open_ready` opens one that has no dry-run; whether a write key works here is `offers_writes`; leaving waits for the audit line (`finish_op`), never on the main thread without a limit; what a drop writes to the disk goes into `end_session`; what is said about the line of a shell's end is `shell_line`; an answer whose context was left before a frame showed it is said on the status line (`late_answer`, `say_late`); what leaving its context does to each write (goes on, stops, ends) is decided in `on_leave` | src/app/confirm.rs, src/app/guard.rs, src/main.rs |
| a port-forward: `Ops::open_forward` takes the local port and tries one connection, `Forward::run` serves until its `End`, each connection by `Ops::tunnel`; `begin_forward` runs it in `Session.forwards`, ended at once when its context was left meanwhile (`Session.left_dialog`), `end_forwards` ends one or all, `finish_forwards` waits for the audit lines on leaving. What the screen knows is `App.forwards`; an end is asked for with `App.forward_ends`. | src/ops.rs, src/forward.rs, src/app/forward.rs, src/main.rs |
| the box of a write dialog, with its title, rows and keys (`draw_dialog`), the whole name of its object when the title cuts it (`object_rows`), and the rows of a marked message or a sentence in it (`marked_text`, `sentence`) | src/ui/confirm.rs |
| copy a text to the clipboard of the terminal: `ask_copy` sets `App.copy_request`, the event loop writes it before anything else takes the terminal (`send_copy`, `write_copy`), `copy_told` says so; `copy_text` cleans it and refuses one that is too long; the name of the object on top (or under the help), or none, is `object_name` | src/app/copy.rs, src/main.rs |
| what counts as shown to the user: `draw_frame` draws and then tells the `saw_*` functions, only when the window had the size that was measured; a new "was it on the screen" goes there | src/main.rs |
| the status line above `$`, gone with the next key after it was drawn (`App.status`, `say`, `clear_status`, `saw_status`, `draw_status`); under it the progress of the last restart, undo or scale, which stays until it is over (`App.follow`); which of the two is drawn is `shown_status` | src/app/confirm.rs, src/app/follow.rs, src/ui/confirm.rs |
| what a Deployment does with its pods when its template changes, as a sentence (`replacing`); whether it is paused (`paused`) | src/restart.rs |
| the pods that use a ConfigMap or a claim (`pods_using`, from the names `slim` keeps), as a describe section (`used_by_section`); pods for a describe view, None when the pod list cannot say (`told_pods`) | src/k8s/used_by.rs, src/describe/workloads.rs, src/app/describe.rs |
| the message of an event without `(combined from similar events): ` (`event_message`), for the rules | src/rules.rs |
| the revision number of a Deployment or a ReplicaSet (`revision`) | src/undo.rs |
| the metadata of every ReplicaSet of a namespace, page by page (`for_each_replica_set`) | src/owner.rs |
| the pods of a Deployment, StatefulSet or DaemonSet, without a read of its ReplicaSets (`belongs_to`) | src/follow.rs |
| an object's name for a sentence, cleaned and cut (`Target::label`, `object_label`); what a write changes, whatever its kind (`Op::object`, `ObjectRef`), and the workload behind it when there is one (`Op::workload`) | src/ops.rs |
| end a call to the API server at a limit of its own (`within`) | src/k8s.rs |
| connect to a pod (`Ops::connect`, the only caller of exec and port-forward): the connection comes with the read of the uid, awaited before anything goes through; whether an object is still the chosen one (`Ops::still_it`, `Astray`) | src/ops.rs |
| work that a stop takes back, also one that comes as the work ends (`unless`; it looks only when the work waits, so work with a second call yields before it, as `Ops::check` does; `unless_quit` for a drain, a forward and a shell that opens) | src/ops.rs, src/evict.rs |
| read or change the files of the marks (`marked-contexts`, `unprotected-contexts`) off the event loop, one job after the other (`start_marks_worker`, `MarkJob`), and put a file on the list of added ones or take it off (`AddedFiles::add`, which `MarksFile::drop_exceptions` goes before, and `remove`); leaving waits up to 2 s for a change (`finish_marks`). `App.file_request` asks for it, `App.forgetting` holds what to say after it, and `on_files_changed` and `on_file_added` read an open picker again; `read_contexts` drops an older read that ends later | src/main.rs |
| read an added kubeconfig alone, with a size and a time limit and a reason that has nothing of its content (`read_added`; `read_with_mode` also says whether other users can read the file); check a typed path (`typed_path`), and tell what logs in with a file, never an argument or a token (`logins_of`, `look_into` in src/k8s.rs); stop waiting for a read of the disk at a limit (`answer_within`); look at the certificate, key and token files of a context before kube reads them (`check_credential_files`, `credential_files` in src/k8s.rs); refuse a file that names a login and is not on the list of added files, before anything it names is opened or run (`names_login`, `accepted_files`, which leaves out the lines of directories: they end in `/`, `SetupError::NotAsked`, or `NotKnown` when the list cannot be read; `read_accepted` in src/k8s.rs, which every connection goes through); it holds its thread for that long, so never on the event loop | src/k8s/setup.rs |
| the added kubeconfig files (`AddedFiles::read`: one spelling per path, at most 50, a line of no use with its problem; `is_usable` for a path that may be read and stand in a command) and their contexts together with those of the files found in `~/.kube` and in the added directories (`list_all`; `with_found` and `is_kubeconfig` in src/k8s/found.rs; `listed` is the line a row comes from: the file itself, its directory, or none for `~/.kube`; `with_empty_dirs` gives a directory without rows one; and `ask_first` in src/app/add_file.rs asks before the first connection through one), at most 50 files read side by side; the picker's row of a file without contexts has a `problem`, and its path is shown nowhere when `is_hidden`; `read_each` reads something else of each file side by side, `told_file` names one in a message, `whole_file` the same at any length, and `is_suspect` says that no line may be named; `start_context` picks the context to start with; `is_behind_broken_link` (src/marks.rs) tells a link without a target from a missing file | src/kubeconfigs.rs, src/k8s.rs, src/app/contexts.rs |
| a file of k8rs with one entry per line, and its path for the screen (`NamesFile`, `read_names`, `NamesFile::write`) | src/marks.rs |
| the reason of an I/O error inside a sentence (`reason`) | src/marks.rs |
| a context name as it is drawn and typed, never blank (`shown_name`) | src/app/contexts.rs |
| a context: its file and its raw name (`ContextId`; `App::context_id` for the open one), never the name alone; name marks, `Clashes` and the audit column go by the name, an exception from the protection by both. Drawn as `label` (file first) in the header and on Overview, as `place_name` (path last; the path alone is `shown_file`) in dialogs and in `In <context>: …`, in one row through `fit_place`, which keeps the end of both. A command reaches it through `ContextId::flags`, never through the label; `off_current` (`Cluster`, `App`, `Ops`) says that a context without a file has to be named too | src/k8s/setup.rs, src/app/contexts.rs, src/ui/undo.rs |
| give the terminal to another program and take it back (`hand_over`: stops the key reader, `suspend_terminal`, the work, `resume_terminal`, drops the keys the work did not read, a new reader); `None` when the reader was in the middle of a key and nothing ran; the work gets the messages that waited, apply them before newer ones (`run_unseen` runs the event loop without drawing meanwhile, for a shell and an editor); a connected shell ends only through `begin_end`, `leave_ops` or, when it connected later, `end_session`, which also end it in the pod; `suspend_terminal` is the only way out of the TUI, also for quit and panic (decision 018) | src/main.rs |
| an object in `$EDITOR` (decisions 021, 022): `m` sets `App.edit_request`, `begin_edit` reads it (`current_object`) and writes its `Draft` (`edit_file`), `give_editor` runs the editor once the batch is over and no key came (`takes_draft`), `edited` waits for it and gives an `Ended`; `edit_over` opens the dialog of an `Op::Replace`, whose `EditView` holds the `Draft`: the directory goes with the dialog, `m` gives the text to the editor again (`take_again`). A directory that stays is told on leaving (`left_behind`) | src/edit.rs, src/app/edit.rs, src/ui/edit.rs, src/main.rs |
| the lines two texts differ in (`line_diff`); what an edit changes, hidden values hidden and marked when they changed (`Changes`), and what that does with the pods (`told`) | src/changes.rs |
| a new directory only this user can enter (`private_dir`), and `$XDG_RUNTIME_DIR` when it is usable (`runtime_dir`) | src/login.rs |
| read and put back the settings of the terminal (`mode`, `set_mode`) | src/tty.rs |
| a line on stderr that never panics when the terminal is gone (`print_error`); use it instead of `eprintln!`. Every panic, of the login helper too, is cleaned by the hook (`add_panic_hook`), and only its place is said when a library or the login helper panicked; those of other threads wait in `PANICS` until k8rs is left (`print_panics`) | src/main.rs |
| k8rs's own directory under an XDG base directory or its default in the home directory (`user_dir`) | src/theme.rs |
| create that directory, private when it is new (`create_user_dir`) | src/theme.rs |
| rounded block with a `─ name` title (`titled_block`; `styled_title_block` for a title in another colour) | src/ui.rs |
| the cells a text takes on screen (`cells`); cut text to a width with `…` (`fit_text`, counted in letters; `fit_end`, counted in cells, for a command or wide letters); the same at its start, for names that differ at the end (`fit_start`); the same in the middle, for image names (`fit_middle`); the same with the matches of a search marked, moved so that the first one is on screen (`marked_line`); the marks alone, for a part of a text (`marked_spans`) | src/ui.rs, src/ui/undo.rs |
| key-line hints that fit the width, always ending `? help  q quit` (`fit_hints`) | src/ui.rs |
| AGE as kubectl prints it (`format_age`), or a number of seconds (`format_seconds`) | src/ui.rs |
| certificate days left at a given moment, its ok / warn / error threshold and the texts of both (`cert_info`, `days_left`, `level`, `days_text`, `date_text`) | src/certs.rs |
| the cluster address for the screen, without user, password and query, or `None` when a badly written password may have cut it (`display_server`); `connect` then refuses; give it the kubeconfig's own text (`server_of`), not `Config::cluster_url` | src/k8s.rs |
| drop control characters, characters that reorder text or are not seen, and emoji skin tones from API / kubeconfig text before drawing, and rewrite the emoji and half-width kana ratatui measures differently from terminals (`strip_control`); run it again on text cut after it, or half of a joined emoji can stay | src/k8s.rs |
| API text stripped and cut at 400 characters: with `…`, for a sentence, a fact or other text that is only read (`cut_text`); without a mark, for a name that a key or a command is made of (`bounded`) | src/k8s.rs |
| a message of the server, an event, a condition or a container status without the user and password of its addresses, what follows their `?`, and the command or mount options it repeats: cut for a row or a `Finding` (`bounded_message`), whole (`message_text`), or with a placeholder (`hide_in_message`); run it on the raw text, before any cut | src/k8s.rs |
| a path of `$KUBECONFIG` in a message, at most 200 characters (`shown_path`); one that is missing may be a piece of a kubeconfig put into the variable, so ask `is_no_path` first or leave it out | src/k8s/setup.rs |
| read the kubeconfig the way kubectl does: missing `$KUBECONFIG` entries skipped, first file wins, and the contexts that hides something for (`read_kubeconfig`, `Clashes`; for the connected context `App.name_clash`, where writes are off) | src/k8s/setup.rs |
| list a resource page by page, one page held at a time (`for_each_page`) | src/k8s.rs |
| a command inside a view in as many rows as it needs, safe to paste (`command_rows`; with `Check it yourself:` before it `check_rows`); never `wrap` or a wrapping `Paragraph` for a command | src/ui/failure.rs |
| a `kubectl` command with object names and flags, for the `$` line (`named_command`): a name is quoted when a shell (bash, zsh or fish) would read more than a name in it, and the names go after `--` when one starts with `-`; CSR, PodDisruptionBudget and RBAC names need not be DNS names; the same for a list and its `/` filter (`filtered_command`); all are a `ShellCommand`, the only thing `draw_command` takes: fixed text (`From<&'static str>`, `then`) or a quoted part (`word`, `namespace`), never a `String`. `to_cluster` puts flags after each `kubectl` of the fixed text; every command that is shown to be pasted goes through `aim`, which does that for a context of an added file or one that is not the current-context (decision 032), and `Ops::record` does the same; `contexts_command` lists the contexts of a file | src/k8s/command.rs, src/k8s/setup.rs, src/app/contexts.rs |
| the namespace picker's highlighted row in the current list, by name and clamped when the name is gone (`Picker`, `picker_row`); the pickers key and draw code both resolve through it | src/app.rs, src/ui/pods.rs |
| the `/` filter of Pods, Nodes and Resources: a label filter as `kubectl -l` with a `=`, else a case-insensitive part of the name (`RowFilter`, `name_matches`), its `$` line (`filtered_list`), the labels of a row to match (`bounded_labels`), its prompt, which gives back the room above it, and its empty list (`draw_filter_prompt`, `no_match_lines`); the rows on screen after scope, filter and, for pods, sort (`visible_pods`, `visible_nodes`, `visible_rows`), which `App.selected` counts, so a key never indexes `App.pods`, `App.nodes` or `Resources.rows` with it; how many rows the open tab's table has (`table_len`) | src/app.rs, src/app/resources.rs, src/k8s/label_filter.rs, src/ui.rs |
| watch a kind (LIST once, then changes; a new LIST after a failed reconnect, decision 011) into a channel (`watch_kind`); fold an update into sorted rows (`apply_update`), whole objects by namespace and name (`by_key`); the same for a store that shows its failure, which only a new LIST clears (`apply_watched`); an always-on store's watch, forwarded with its epoch (`watch_store`, listed in `start_watchers`) | src/k8s/watch.rs, src/main.rs |
| the findings of one pod (`findings_of`), and the count of running pods (`running_pods`) | src/app.rs |
| popup block with a key hint in its bottom border (`popup_block`), a detail popup with its keys under a rule (`PopupText`, `fit_popup`, `popup_chrome`, `draw_popup`), `▶` selectable table (`selectable_table`), table scrollbar (`draw_scrollbar`) | src/ui.rs |
| a login program of the kubeconfig (decision 020): `connect` at start, `reconnect` with the TUI open; both put k8rs between kube and the program (`run_helper`), which obeys the connection's `Gate`. `ApiFailure::LoginNeeded` says that it gave no login; A 401 of a call of `Ops` closes the gate too (`Ops::heard`), and a write key opens it (`open_for_key`). `InVain` counts the failures that each ran the program and says when to stop (decision 028), for a watch in `forward` and for writes in `Ops::heard`. `take_msg` keeps that in `App.login_lost` until `r` (`login_again`, then `watch_again`); a new watch of a view is started again in `renew_view`, which keeps the rows (`ask_for_kind`, `ask_for_reports`), and checked in `watch_failure`. The rows are `login_rows`, above a tab `login_notice`, whose rows `log_rows` takes off. A login that no program gave has no flag: `is_token_refused` reads it from the failures of the lists (`list_failures`) and the open view, and `settle` then connects anew on `r` | src/login.rs, src/k8s.rs, src/app/login.rs |
| any API error as `ApiFailure { LoginExpired, LoginNeeded, LoginRefused, NoClient, Denied, NotFound, Unreachable, Other }` (`classify` for a `kube::Error`, `Failure::from_error` for an `anyhow` chain or watcher error: kind + safe text) | src/k8s/failure.rs |
| the text for a proxy k8rs cannot use, without its user and password (`unsupported_proxy`, for a `kube::Error`; `has_fragment` catches in `connect` what the parsed address no longer shows) | src/k8s.rs |
| centred message lines in a block body: loading, empty, error (`draw_message`) | src/ui.rs |
| findings of every pod, node, probe-failing pod (events), failed Job, HPA that cannot scale and workload whose pods are refused (`create_findings`, from the watch `CREATE_EVENTS`, what `drop_answered` left), sorted, plus the next moment one appears (`problems(&Sources, now)`; a pod of a failed Job gets no row); the Overview reads only pod and node findings (`overview_findings`); the event loop sleeps until `wake_in`; a probe event is `is_probe_event`, and one of a pod that is ready with no stop since is dropped; the watch asks for `POD_EVENTS` and the store keeps `is_rule_event` | src/rules.rs, src/app.rs |
| findings of one pod with its own events (`explain_pod`: a missing volume replaces the rest), for Problems and describe; without events `pod_findings` | src/rules.rs, src/rules/volumes.rs |
| log text, bounded and safe: strip, cut at 4096 bytes, keep 5000 lines, count the dropped (`LogBuffer`), with the time of each line beside its text (`Origin`, `split_stamp`); a reader that never holds more than one line's cap (`read_lines`); a followed stream fills a bounded sink and wakes the loop once (`stream_logs`); up to 10 containers share one sink and buffer, each with its part of the first read (`tail_for`), are put in the order of their time (`LogBuffer::merge`), and end together (`first_failure`) | src/k8s/logs.rs, src/main.rs |
| the container whose log `l` opens; a native sidecar that has started counts as done (`default_container`, `LogTarget::started_sidecar`) | src/k8s/logs.rs |
| the exit code of a container that has stopped, also while it waits for its next start (`LogTarget::stopped_with`) | src/k8s/logs.rs |
| a name typed by hand to confirm: the keys (`type_name`) and the `Name` rows with the cursor (`typed_name`); any other typed text: `type_text` with its own limit, and `last_rows` | src/app/guard.rs, src/ui/guard.rs |
| name, namespace, created, labels and annotations of any object, without the annotations `is_hidden_annotation` names (`meta_section`); a label selector as kubectl prints it (`selector_text`); events as rows, oldest first (`event_rows`) | src/describe.rs |
| a workload object as a describe view keeps it: template env blanked, hidden annotations dropped (`whole`; `Shown` gives the YAML view the same masking); its watch is one `watch_whole` arm in `watch_object` | src/describe/workloads.rs, src/yaml.rs, src/main.rs |
| blank every env value, command and argument and probe / lifecycle hook exec command, HTTP header value and path query of a pod spec and drop its volumes (`mask_env`, or `mask_env_with` for a placeholder, volumes kept; `mask_list` for one list of texts); the describe view applies it before it keeps a pod | src/describe.rs, src/main.rs |
| an object as YAML without `managedFields`, and, unless revealed, without the values `Shown::mask_values` hides (env, commands and arguments, HTTP headers and path queries, ConfigMap, volume settings), the annotation values of a kind with `Shown::HIDES_ANNOTATIONS` (Ingress, Service, and the Gateway API kinds; `whole` empties them for describe), those in a Gateway's `spec.infrastructure`, those on what a Gateway's controller made (`is_made_from_gateway`, `src/describe.rs`), the address queries, passwords and commands in its status messages (`Shown::messages_mut`; a new kind with conditions overrides it) or the hidden annotations, on the object or a template inside it (`inner_metas_mut`) (`shown`, `to_yaml`); an annotation that can repeat a hidden value, whichever tool wrote it, is told by `is_hidden_annotation` (`src/describe.rs`); the view's finished lines are built where the watch delivers the object (`yaml_doc`) | src/yaml.rs, src/main.rs |
| a describe row that goes on in the next lines instead of being cut: a free row (`long_row`), a list under its key (`long_fact`), a rule (`wrap_rule`); all by `wrap`, whose lines are joined by `\n` in one `Row`, counted by `line_count` and coloured by `row_lines` | src/describe/workloads.rs, src/app/describe.rs |
| the lines of a describe view before they are cut, each with its colour role (`describe_lines`, `Tone`); only their text, for a search (`describe_texts`) | src/app/describe.rs |
| cut text into rows by cells, a wide character as two (`hard_wrap`); a YAML line's screen rows, counted and drawn from the same function (`yaml_rows`, `row_count`); the row in which a line's match starts (`yaml_match_row`) | src/app/yaml.rs |
| the rows a log, describe or YAML view shows, less the 403 notice's row (`log_rows`, `stale_failure`) | src/app/logs.rs |
| one screen line of untrusted text: control characters stripped, cut at 4096 bytes (`cut_line`) | src/k8s/logs.rs |
| whether the name of an object could be read as another one's: cleaned, cut or with something not noticed (`is_ambiguous`; `hides_something` without the cut); then no command names it and its uid, where the row has one, is in the row key; for a CSR it is `told_name(name) != name`, which also finds a name typed like an escape | src/k8s.rs |
| a name or a command for the audit log, with the characters that would be taken out or are not seen written as `\u{200b}` (`escape_hidden`); the same for the name of a user or a budget on the screen, where one without them stays as it is (`name_on_screen`, for the raw name and only once; cut at 400 characters with `…`: `told_name`; the same for a name in a list or a sentence, in quotes when it could be read as more than one or as our words: `told_part`, or `told_target` beside a namespace, a kind or a port, which `target_text` and `backend_text` already use, `told_before_group` for a kind or a resource before its group, `told_object` for `Kind.group/name`, `told_path` for a path before its target; `fit_item` in `src/k8s/summary.rs` cuts such a text and keeps the closing quote). The names that the API does not check (CSR, PDB, RBAC objects, subjects, roleRef, the verbs, groups, resources and URLs of a rule, `imagePullSecrets`, `spec.username`, the target and the resource of a metric of an HPA, the volume and old class of a claim, the claim of a volume, an Ingress backend that is no Service, the parameters of a class, the class, Gateways, targets and listener certificates of the Gateway API, the object of an event, an image) reach a sentence, a fact or a row of a describe view only through one of these three (the box title through `TableRow::title`; `trim_meta` keeps the old class of a claim uncleaned for it); a new such field is a new row in the test `no_sentence_tells_a_hidden_name_as_another` | src/audit.rs |
| whether a character can be in a text without being noticed: a joiner, an accent, a blank letter, a space other than U+0020 (`unseen`); more than `strip_control` drops | src/k8s.rs |
| an event as it is kept: the first line of its message, bounded (`slim_event`); the same with a mark when more followed, for describe (`slim_event_saying_cut`) | src/k8s/events.rs |
| stop a view's background task unless its view is the open one (`sync_task`, used by `sync_log`, `sync_describe`, `sync_yaml`) | src/main.rs |
| a list or watch result as a per-kind state: ready, denied, not installed, login expired, failed (`Loaded`, exported as `KindLoaded`; `loaded_failure` for a `Failure` the watch delivered; `Loaded::map`; never for a `get` of one object); the Resources kind's state is `kind_state` | src/k8s/failure.rs |
| the run that a read of one container shows: whether it is the last one, in back-off or passed, and its exit code (`shown_run`) | src/app/logs.rs |
| what became of each container while all are read (`SourceState` in `LogView.sources`, those worth a closing line: `notable`); whether `r` reads a log again, for the key, its hint, the closing line and the help (`can_reread`); whether the pod of the name is another one than the read is about (`LogView::is_made_again`, by its `uid`) | src/app/logs.rs |
| the search of an open view: its text and current line (`Search`), where a text matches, ignoring case (`match_ranges`), whether it does, for many lines (`finder`), the numbers of the lines that match (`matching_lines`), the next match with a wrap (`next_match`) and where to look for it (`step_from`), the search of the view that is open (`open_search`), undone (`clear_search`); `LogView.matches` keeps the lines found | src/app/search.rs, src/app/logs.rs |
| the `/` prompt drawn in the last row (`draw_prompt`), with a note of what it found (`search_note`); the `▶` of the current line (`draw_current`), the key line while typing (`SEARCH_HINTS`) and what `Esc` does, for the border (`esc_label`) | src/ui.rs |
| the `/` prompt's text for the open view or tab (`filter_mut`); the groups and the kinds of one, in registry order (`groups`, `kinds_of`) | src/app.rs, src/app/resources.rs |
| a row of tabs with one highlighted (`tab_row`): the tab bar, the Resources group and kind rows | src/ui.rs |
| any kind as a Resources table row: implement `KindRow`, then `row_of::<R>` (the watch's converter); sort with `row_order`; whether two rows are the same object is `is_same`, and the key the selection follows is `TableRow::key` or `CertRow::key` (`row_key`: the uid counts when the name was changed for the screen); text drawn after the name but not part of it is `KindRow::suffix` (` (default)`); how the object does is `KindRow::mark` (`Mark`, `ready_mark`; `row_of` makes a deleted object `Warn`), drawn by `mark_symbol` and `mark_style`; its sentence and facts are `KindRow::summary`, built only with `sentence`, `fact` and `gauge` (`src/k8s/summary.rs`), which strip and cut, and drawn by `draw_summary`; a Service's mark and pod count come at draw time from `pods_behind` (`src/app/resources.rs`; whether the pod list can speak for a namespace is `pods_known`, also used for a Job's pods) over `service_pods`, `pods_mark` and `with_pods`; a kind with no describe or YAML view is left out by `has_describe` / `has_yaml`; the `/` filter on rows is `filter_rows` | src/k8s/kinds.rs, src/app.rs |
| a kind without k8s-openapi types as a Resources row: read the `DynamicObject`'s JSON with `text_at` and `items`, build the box with `plain` and `list` (`src/k8s/summary.rs`), then `mark_deleted`; whether a condition is good, bad or unknown is `conditions` (some are bad when `True`) | src/k8s/gateway.rs, src/k8s/kinds.rs |
| a table column that is an age (Job `DURATION`, CronJob `LAST SCHEDULE`): `KindRow::ages` gives the timestamp, `full_cells` draws it at draw time like `AGE` | src/k8s/kinds.rs, src/ui/resources.rs |
| an `Api` for all namespaces or one (`scoped_api`); the Resources watch of the current kind, replaced on a kind or namespace change (`request_kind`, `begin_kind`, `sync_kind`) | src/k8s.rs, src/app/resources.rs, src/main.rs |
| what an Analysis report shows, worked out once per batch of updates and never while drawing: a store change sets `Drain.stale`, `refresh_reports` clears it (`drain_nodes`, `drain_rows`, `capacity_report`, `waste_report`, `version_rows`, `cert_rows`; what depends on the time, days left and AGE, is worked out while drawing); a new report is a `Report` in `REPORTS`, with its lists in `report_state` | src/app/reports.rs, src/drain.rs, src/capacity.rs, src/waste.rs, src/versions.rs, src/cert_report.rs |
| `Note` lines above a table (`draw_notes`), the split into a table and the box of its row (`summary_split`, `draw_summary`), a box's text (`plain`), column widths (`natural_widths`), a block that closes with a key (`view_block`) | src/ui/problems.rs, src/ui/resources.rs, src/k8s/summary.rs, src/ui.rs |
| a list only the Analysis reports read: a `ReportList` in `ReportData`, its `slim_*`, a `ReportUpdate` arm and a `watch_report` in `begin_reports`; watched while the tab is open, a late answer dropped by `ReportData.id`; read it with `state`. A `ReportList` also holds the policies of an open pod describe (`DescribeView.policies`) | src/k8s/reports.rs, src/main.rs, src/app/describe.rs |
| read the kubeconfig context names off the loop thread; `x` sets `contexts_loading`, `Msg::Contexts` opens the picker only while it is set (`read_contexts`, `open_contexts`) | src/main.rs, src/app/contexts.rs |
| leave a context: every watch stopped, the state rebuilt, answers of the old one dropped by epoch (`switch_context`, `leave_context`, `reset_for_context`); a new store or watch is added to `reset_for_context` and `leave_context` and to their tests | src/main.rs, src/app/contexts.rs |
| the Events kind: its rows come from `EventListRow` (`KindRow`), ordered by `lastTimestamp` through `TableRow.sort` (none first, as kubectl); `Enter` sets `App.detail` and the popup draws `TableRow.detail`; `MESSAGE` is the one column that takes the spare width (`FLEX`) | src/k8s/events.rs, src/k8s/kinds.rs, src/ui/resources.rs |
| read the API server's version and the namespaces again: set `App.version_request`; the event loop starts both reads (`begin_version`, `read_version_again`, `read_namespaces_again`), `apply_version` puts the answer in the header, Overview and Versions, `apply_namespaces` in Overview and the namespace picker | src/app/reports.rs, src/main.rs, src/k8s.rs |
| a Kubernetes quantity as whole millicores or bytes, rounded up, `None` when it is not one (`cpu_millis`, `bytes`); what the scheduler charges a pod and its limits (`pod_requests`, `pod_limits`) | src/capacity.rs |
| who a certificate request is for (`approval`): the user, groups and host names inside it, what it asks for (its spec and its extensions, `asked`), and whose it is and whether it asks to be a CA for the audit log (`Approval::about`); never `spec.username`, which only sent it and is told with its hidden characters written out (`sender`); it reads the DER itself, because x509-parser drops what follows an element it does not know; whether it still waits (`csr_state`) | src/approve.rs, src/cert_report.rs |
| whether a node is Ready (`is_ready`) or closed to new pods (`cordoned`) | src/k8s.rs, src/k8s/nodes.rs |
| whether a Service has a selector that no live pod of its namespace matches (`matches_no_pod`); the same rule as the pod count of Resources; Waste judges Services and Ingress backends with it | src/k8s/services.rs |
| whether a label selector matches an object's labels, every operator, an empty selector matching all (`labels_match`); a missing selector is the caller's case | src/k8s.rs |
| the pods of one object in the Pods tab (`App.pods_of`): `open_pods_of`, `leave_pods_of` (keeps the rows it goes back to), `go_to` ends it; the namespace and the `/` text of the Pods tab are `pod_scope` and `pod_filter`, never `App.scope` and `App.filter`; a node and a ServiceAccount are picked by name (`PodPick::Node`, `PodPick::Account`, `PodRow.account`); any other kind gives its selector with `KindRow::pods` through `usable_selector`, which refuses an empty, too big or unknown one | src/app/pods_of.rs, src/k8s/label_filter.rs |
| pasted text: `handle_paste`, the only way in; a new text input takes a paste only if it is added there | src/app.rs |
| the box of `:` (`App.jump`): the kinds and tabs that match a name, best first (`places`), drawn by `draw_jump`; whether nothing covers the tab, for a key that works on every tab (`nothing_open`) | src/app/jump.rs, src/ui/jump.rs, src/app.rs |
| tests: every tab, report and kind by the keys of the user (`every_view`); the users with different rights, what each view must say about a list they may not read (`refusals`), and the rules that hold in every view. A new tab, report or list gets its row in the table | src/ui.rs, src/ui/tests/limited_rights.rs |
| tests: a cluster in which every object is in a normal state (`normal` for each kind, `pods`, `nodes`, `events`, `reports`), and the check that no view shows it red (`wrong_with`). A normal state that was shown as a problem is added here first; a new kind does not compile without its objects | src/ui/tests/normal_states.rs |
| tests: a function's time grows linearly with its input, two sizes compared instead of a fixed limit (`assert_linear`) | src/k8s.rs |
| tests: a local port that nothing else takes before the test opens it (`free_port`); never bind port 0 and give it back; whether a closed one is free again, with a short wait for programs that other tests start (`comes_free`); or right now (`is_free`, only in a process of its own); a test that cannot wait runs in a process of its own (`assert_passes_alone`) | src/forward.rs, src/main.rs |
