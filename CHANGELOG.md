# Changelog

## Unreleased

### Documentation

- Say how to install the ready binary
- Plan how k8rs finds kubeconfigs
- Decide how kubeconfigs are found

### Features

- Refuse the login program of a kubeconfig nobody accepted
- List the kubeconfig files found in ~/.kube
- Add a directory of kubeconfigs

### Maintenance

- Build a ready Linux binary for each release

## 2.0.0 — 2026-12-31

### Documentation

- Drop phase-closure releases; the only release is v2.0.0
- Track the todo list in git
- Add a demo gif to the README
- Add a demo gif to the README
- Add the v2 read scope to PROJECT.md
- Design the Problems tab and update tabs, keys and Overview wording
- Close phase 3 after security and test closure
- Add the pre-closure re-check rule and a box for the clean-exit wording
- Add the it-cannot-start sentence to the Problems screen text
- Close the selection and event cloning perf box as not needed, with the measured times
- Record that seed-extra fetches the pinned Gateway API YAML
- Design the six-tab bar, the key table and the help popup
- Design the Resources tab, the detail views and the context picker
- Design the log, describe and YAML views
- Record the futures and serde-saphyr dependencies for the read-depth views
- List the other kinds as typed rows
- Split the Resources tab shell into five boxes
- Note the flapping readiness probe limit in recovered
- Add the state rule, review step and kind-change test to the workflow
- Add Phase 3b review fixes to the todo
- Decide tokio signal for SIGTERM and SIGHUP
- Key lines of Pods, Problems and Nodes carry no tabs hint
- Add the flapping readiness probe box to phase 3b
- Trim duplicated rules in CLAUDE.md
- Match the Deployment describe mockups to the running app
- Add guard, cause line, detached-process and recurring-kinds rules to CLAUDE.md
- Mark the HorizontalPodAutoscalers box done
- Approve the Storage screens and note what the box needs
- Design sub-tabs, marks and a row summary for the Resources tab
- Plan the management ideas as the first step of phase 6
- Add the logo to the READMEs
- Design the Analysis tab and how its reports load
- Record the approved Analysis design and add a drain safety box
- Record the answers on the management ideas
- Add the k9s lessons and reorder the open boxes
- Decide the write operations
- Draw the write dialogs
- Add regression and review rules
- Record the move to Rust 1.101
- Name the riskiest change in the box summary
- Shorten the map and settle plugin precedence
- Name the built-in code-review and settle the reuse rule
- Order the later ideas into phases 7, 8 and 9
- List the keys, the phases and choosing a cluster in the READMEs
- Settle the open choices of the next Phase 6 boxes
- Record the review of four unattended decisions
- Move the Gateway annotations box after the edit boxes
- Decide how edit works
- Put the boxes that need no approval first
- Put the open port-forward and write boxes first
- Build k8rs in release mode in both READMEs
- Name edit among the changes in the Turkish README
- Record that k8rs does not renew the kubeconfig certificate
- Correct the shell and forward keys in four mockups
- Add a box for the tests of a write whose answer is lost
- Update both READMEs and record a new demo gif
- Add screenshots to both READMEs and show all six tabs in the gif
- Explain why, first run, safety and the test cluster in both READMEs
- Say that k8rs is still being developed in both READMEs
- Plan the boxes of phase 7
- Record the decisions on the open boxes of phase 7
- Record the approval for the setup of a paste test
- Plan phase 8
- Approve the help table for the unattended run
- Plan the boxes from the phase 8 closure checks
- Plan the first boxes of phase 9
- Plan the boxes from the second reading of phase 8
- Let one agent implement each box
- Sort findings into four, the fourth is not worth doing
- Close two boxes that are not worth doing
- Let the main session write every box itself
- Plan phase 9
- Decide how added kubeconfig files work
- Draw the screens of several kubeconfigs
- Put the added files first in Phase 9
- Take the pictures of both READMEs again with the new header
- Record the last control and plan phase 10
- Plan the decision on unknown conditions
- Decide the six open questions of the last control
- Record the second last control and its boxes
- Plan phase 11

### Features

- Connect through the kubeconfig and show the cluster in the header
- Show certificate expiry from the kubeconfig
- Draw the overview tab
- Add the nodes tab with a node detail popup
- Add the pods tab with filter, namespace picker and pod detail
- Add the needs attention block to the overview tab
- Watch nodes and pods for live updates
- Show error states for kubeconfig, unreachable, login and 403 failures
- Add seed-extra and unseed-extra problem pods
- Add healthy and report objects to seed-extra
- Add limited service account and limited-kubeconfig to the test cluster
- Add capture and pod fixtures for the Problems tab
- Add rules for exit codes, CrashLoopBackOff and OOMKilled
- Add rules for unusable images, config errors and high restart counts
- Add rules for unschedulable pods and stuck Terminating
- Add the Problems tab with live findings and a deadline timer
- Add node rules for not-ready and pressure with a deadline wake
- Remember the theme given with --theme for the next start
- Show probe failures from Warning events in the Problems tab
- Read pod logs: recent lines, previous run and container picker
- Follow pod logs: live stream, pause, why it ended and resume
- Describe pods and nodes with their events
- View pod and node YAML with env values hidden until revealed
- Per-kind load state for list and watch results
- Row layer and kind registry for the Resources tab
- Deployment and statefulset rows for the Resources tab
- Resources tab state and keys
- Resources watch slot for the selected kind
- Resources tab drawn with the kind list and table
- Resources in-table states, header state and r to check again
- Resources key line, help and dollar line per pane and state
- DaemonSets and Services in the Resources tab
- Describe and YAML for workloads and Services from the Resources tab
- Context switching with a context picker and a state reset
- Add Jobs and CronJobs to the Resources tab
- Add failed Jobs to the Problems tab
- Add the full Events list to the Resources tab
- Add HorizontalPodAutoscalers to the Resources tab
- Add HPAs that cannot scale to the Problems tab
- Add PersistentVolumeClaims, PersistentVolumes and StorageClasses to the Resources tab
- Add Ingresses and IngressClasses to the Resources tab
- Add NetworkPolicies to the Resources tab
- Replace the Resources kind list with group and kind sub-tabs
- Mark every Resources row as ok, waiting, failing or neutral
- Summarise the selected Resources row under the table
- Mark Services from the pods behind them
- Add ConfigMaps to the Resources tab with their values hidden
- Wrap long lines in the YAML view and say where one was cut
- Add ServiceAccounts to the Resources tab
- Add Roles and RoleBindings to the Resources tab
- Add ClusterRoles and ClusterRoleBindings to the Resources tab
- Add GatewayClasses, Gateways and HTTPRoutes to the Resources tab
- Wrap long condition messages in the describe views
- Hide container commands and arguments until v
- Hide the command that a kubelet message repeats
- Hide recorded commands and zipped object copies in annotations
- Hide more copies of the object in annotations
- Show Pods, Object and External metrics of an HPA
- Watch the lists of the Analysis reports while the tab is open
- Tell on the Analysis tab whether a node can be drained
- List the NetworkPolicies that select a pod in its describe view
- Show on the Analysis tab why a node cannot be drained
- Say when data is incomplete and let r ask for a new full list
- Say when no other node can take the pods of a drain
- Show what the pods of each node request against its capacity
- List Services without pods, unbound claims and piles of evicted pods
- List the Ingress paths that lead to no Service or no pod
- Compare each node's kubelet version with the API server
- List signing requests and certificate expiry in Analysis
- Show how full the cluster is on Overview, certificates as plain numbers
- Read keys in the pod, problem and node popups
- Add the audit log and --read-only
- Warn when two kubeconfig files use the same name
- Protect contexts so they start with writes off
- Add the write gate and a rollout restart behind it
- Name the owner behind a pod in its popup
- Keep pasted text from pressing keys
- Restart a workload from the UI behind a confirmation
- Scale a workload from the UI after typing the number
- Show a volume that does not attach or mount in Problems
- Show the progress of a restart or a scale in the status line
- Delete a pod after its name was typed
- Close a node to new pods and open it again
- Drain a node one pod at a time
- Take a deployment back to its previous version
- Show how far a rollout undo is
- Hand the terminal to another program and take it back
- Open a shell in a pod's container
- Forward a port of a pod to this computer
- Keep a login program away from the open screen
- Hide passwords in addresses, server messages and annotations
- Open a workload in the editor and read it back
- Show what an edit changes and send it
- Approve a pending certificate request
- Show what a certificate request asks for and log whose it is
- Show when a certificate request asks to be a CA
- Say in the audit log when a certificate request asks to be a CA
- Hide the annotation values in a Gateway's infrastructure
- Search in an open log
- Search in the describe view
- Search in the YAML view
- Filter the nodes by name
- Filter pods and nodes by label
- Filter the Resources tables by label
- Sort the pods by restarts or age
- Open the pods of a workload or a Service
- Open the pods of a node or a ServiceAccount
- Show the pods that use a ConfigMap or a claim
- Go to a kind by typing its name
- Show the filter prompt in Resources
- Name the new keys in the key line and the help
- Say in describe when an event's message was cut
- Show the time of each log line
- Show only the log lines of a time window
- Read the logs of all containers of a pod at once
- Keep reading the other containers when one ends or fails
- Show the lines of all containers in the order of their time
- Copy the $ command to the terminal's clipboard with C
- Copy the name of the selected object with Y
- Suspend and resume a CronJob
- Run a CronJob now
- Name the new keys in the help popup
- Show the name of the connected context as a label beside the connection state
- Know a context by its file and its name
- Name the file and the context in a command for an added kubeconfig
- Name the context in a command when it is not the current one
- Protect the contexts of an added kubeconfig until each is opened by its name
- Connect to a context of an added kubeconfig through that file alone
- List the contexts of added kubeconfig files in the picker
- Start with an added kubeconfig file when there is no own one
- Take an added kubeconfig file off the list with D
- Add a kubeconfig file with A in the context picker
- Warn in the context picker about a file that others can read
- Show a workload whose pods are refused in Problems
- Wait for a full budget in a drain

### Fixes

- Never print kubeconfig source lines in a parse error
- Count AGE from the live clock and keep the selection on its object as rows arrive
- Stop flagging finished init containers, flag unknown waiting reasons, keep the Problems selection when the status flips
- Show node findings before the pods load and leave flagged pods out of the running count
- Drop probe events of recovered pods, keep only probe events in the store, and add boxes for the review leftovers
- Say a clean exit in CrashLoopBackOff is started again, and ask the server for probe events only
- Drop the row filter when the kind changes
- Let the log view handle its own r key
- Bound the waiting reason and image in findings
- Clear the deleted flag when the object comes back
- Bound the terminated reason and memory limit in findings
- Bound the API names in findings
- Skip missing KUBECONFIG entries like kubectl
- End the app on SIGTERM and SIGHUP through the normal exit path
- Draw Needs attention on Overview at 120x24
- Fit the key line hints and always keep help and quit
- Shorten the help popup logs line so no line is cut
- The namespace picker picks the row it shows
- The log header of a container that has not started says not started
- The Pods command line greps case-insensitively like the filter
- R leaves no retry behind in describe, yaml and the picker; describe needs a pod uid
- Bound API text in rows, describe and logs; saturate restart counts
- A Ready pod whose probe failed 3 times in the last hour is shown as flapping
- Leaving the terminal stays silent so a closed terminal no longer aborts
- Drop a retry timer that belongs to a context that was left
- Keep a quit already asked for when the context is switched
- Read the context names off the event loop thread
- Keep context names that are not safe to draw in the picker
- Name describe and YAML on the Resources key line only when a row exists
- List the context names sorted, as kubectl prints them
- Cut a Resources table title with an ellipsis inside its frame
- Draw the namespace picker on the Resources tab
- List HPAs whose target cannot be read or scaled in Problems
- Keep rows with emoji intact when a view scrolls
- Keep rows with half-width kana and joined emoji intact when a view scrolls
- Keep rows with single emoji intact when a view scrolls
- Keep rows with skin tone emoji intact when a view scrolls in tmux
- Hide volume settings written inside a pod or a workload template
- Hide HTTP header values and gitRepo addresses in pod specs
- Hide the query of HTTP probe and hook paths in pod specs
- Hide the query of addresses in event and container status messages
- Hide the query of an address in every condition message
- Show repeating events once and explain what the lists cannot say
- Clear a could-not-be-read note when the watch recovers
- Group the help popup by where the keys work
- Go to the previous tab with Shift+Tab
- Keep the note about an unreadable object until the next full list
- Show a finished DaemonSet pod as removed by a drain
- Hide commands and env values that some annotations and messages still showed
- Hide the user and password of a proxy address in errors
- Keep the Resources and Analysis rows when r asks for a new list
- Read the API server's version again after an upgrade
- Quote object names in the kubectl commands on the $ line
- Quote the / filter in the grep command on the $ line
- Refuse a server address that a badly written password may have cut
- Name the missing permission when a describe view may not read events
- Warn before a scale deletes disks and ask for the name
- Show a long name whole in the write dialogs
- Do not restart a rollout paused under the open dialog
- Do not restart when the dialog's sentence is no longer true
- Count the pods a restart replaces when ordinals.start is set
- Keep the result of a write until it was on the screen
- Keep the line of every cancel when k8rs is left at once
- Tell every cancel without an audit line when k8rs is left
- Hide the mount options a storage driver repeats in a message
- Follow a restart or a scale in the rare cases too
- Exit normally when the terminal is gone and an error cannot be printed
- Take an eviction back when k8rs is left as its last check ends
- Keep the keys typed after a hand-over that did not happen
- Do not quit on a name typed while its dry-run is asked
- Create the list of protected contexts for the user only
- Leave k8rs without waiting for a disk that hangs
- Say on leaving when the audit log has no line for the end of a shell
- End a shell that cannot get the terminal back when leaving
- Keep a shell that waits when a second one connects
- End a shell in the pod that connects while k8rs is being left
- Say on leaving that a shell without an answer may stay in the container
- End a shell whose connection was left before it could open
- Name the container a shell may be left in
- End a port-forward whose context was left before it could open
- Say the answer of a write whose context was left
- Name the container a shell may be left in at every end
- Say that a shell may be left only when its connect was cut
- Name the container of a shell also when the audit log hangs
- Say a panic that comes while k8rs ends, and clean its text
- Clean the text of every panic, also of the main thread and the login helper
- Say that a shell may be left when it failed after it was open
- Hide the annotation values of a Gateway, a GatewayClass and an HTTPRoute
- Hide the annotation values of the objects made from a Gateway
- End a shell in a pod made anew, and stop a drain whose context was left
- See a quit before the dry-run of an eviction goes out
- Let / do nothing where Resources has no table
- Let the row keys do nothing where Resources has no table
- Open no filter prompt before the first load on Pods and Resources
- Open no namespace picker before the first load on Pods and Resources
- Keep the selected row of Resources over a retry
- Name Ctrl+C in a window too small while a write runs
- Name Ctrl+C in a window too small while a text is typed
- Name only the keys that work on Nodes and Pods without a row
- Keep following a log that is quiet for five minutes
- Say that a followed container in back-off exited
- Do not say that a running container without a line has exited
- End the previous run of a finished container with its own exit code
- Do not offer the previous run of a container in back-off
- Do not offer the run on screen as the previous one after a restart
- Show the list command when a name was changed for the screen
- Keep rows apart whose names look the same on screen
- Write out the hidden characters of a name in the audit log
- Write out every unseen character of a name in the audit log
- Treat a name with a blank letter or an outer space as a changed one
- Write out the hidden characters of a sender in the approval dialog
- Write out the hidden characters of a requester in the Certificates report
- Write out the hidden characters of a budget name
- Name a budget in full when its name reads like the sentence
- Name the budget in every sentence of a refused eviction
- Write out hidden characters in the names of bindings and requests
- Write out hidden characters in the names of roles and in their rules
- Write out hidden characters in the rules of roles and in pull secrets
- Mark the cut of a long role name in the box of a binding
- Mark the cut of a long name in the title of a box
- Mark the cut of a long sentence or fact in a box
- Write out hidden characters in the names of other objects in a box
- Do not take the HPA of a hidden name for the HPA of another workload
- Write out hidden characters in the name of an image
- Write out hidden characters in the names of a describe view
- Write out hidden characters in the metric of an HPA and the certificate of a listener
- Say the namespace and the kind of a listener certificate that is not the Gateway's own Secret
- End a describe row in … when it is cut after other text
- Clean a text the same a second time when a dropped joiner lets two parts grow together
- Keep the value and the other metrics of an HPA when a metric name is long
- Write the API group of a certificate or a route target that is not of the core group
- Show the start and the end of a long image name in the dialog of going back
- Write the API group of a route parent that is not of the Gateway API
- Show the start of a long image name in the key of going back
- Put a name in quotes when it could be read as a wildcard or a list
- Put the other names of a binding, a role, a route and an Ingress in quotes when they mislead
- Put the kind and the name of a parameter, a target, a claim and an event object in quotes when they mislead
- Keep a long value in the popup of an event from reading as its next line
- Say where the message starts in the popup of an event
- End every cut value of a describe view and every cut cell with a mark
- Name the Job of a manual run whose answer comes late or not at all
- Name the context of every write that was left when k8rs ends
- Offer p and r in the log view as the pod is now
- Say that the pod was made again when its log ends
- Show nothing of a key when a certificate or the kubeconfig is broken
- Show nothing of a kubeconfig that was put into $KUBECONFIG itself
- End the connecting with a reason when a token cannot be sent
- Run a login program whose answer cannot be used only when asked again
- Run a login program whose login is refused only when asked again
- End the watches of a refused login instead of running its program again
- Ask for a new login with r after a refused one
- Stop the login program after a refused write, drain or port-forward
- Stop a login program that runs in vain and wait longer after a failed list
- Read the kubeconfig again with r after a token that is refused later
- Refuse a certificate, key or token file that holds up a connection
- Keep the lines of the block for a context that is gone
- Name every login of an added file and ask for its end to be read
- Show a long name whole in the question before a file is added
- Name the context in every write and refuse a file without an end
- Start for a user who may read only one namespace
- Count the pods and namespaces of the Overview from the running cluster
- Mark a failing condition as bad in describe
- Show why a node rejected a pod in Problems
- Say that a container could not be started instead of that it ended
- Warn before a drain when a budget has room for fewer pods than leave
- Leave out of Problems what a succeeded Job or a done container left behind
- Call a failing startup probe by its name
- Say that a pod was stopped at its deadline
- Do not mark a Service as good when no pod has its named port
- Leave a failed pod out of Problems once its replacement runs
- Do not mark a condition as good when its type is not known
- Correct eight texts that were not quite true
- Leave a pod that only started slowly out of Problems
- Show a warning event whole in describe
- Wait as long as a pod may take to stop in a drain
- Read the kubeconfig again with r on a failed first load
- Tell a user of one namespace how to name it in the kubeconfig
- Ask the cluster on the screen in every line to check with
- Keep a pasted login command from running a context name
- Open the log of a crashing app, not of its running sidecar
- Say why pods are refused, and nothing about a pod that is not there
- Tell a user of one namespace no more than is true
- Name the missing right of a refused shell or port-forward
- Keep the status of a pod in its popup at 80×24
- Give no red mark to a normal state in describe
- Tell a crash of an init container as one
- Drop the row of a replaced pod also when the clock of its node is ahead
- Keep a late failure from closing the login that r opened
- List a kind in all namespaces also for a user without all pods
- Do not show three normal states as errors

### Maintenance

- Mark phase closures with a commit the scans can find
- Stop tracking core dumps and ignore core files
- Seed one object of each extra kind in seed-extra
- Seed Gateway API kinds in seed-extra and unseed-extra
- Ignore the night runner script and its log
- Shrink the logo to 480 pixels
- Let clippy refuse eprintln
- Turn on kube ws and the tokio features for exec and port-forward
- Hold functions to 50 lines with clippy

### Performance

- List the Resources kinds in pages of 50 objects
- List the watched Jobs and HPAs in pages of 50 objects
- List the pods and nodes once in the first load
- Read a long budget name once per draw

### Refactoring

- Take Needs attention, pod popup text and pod groups from the rules
- Split the message step out of run and attention_lines, and name the bare numbers in the Problems screen
- Split the four functions over the size limits
- Split the functions that were over the size limit at phase closure
- Split start_watchers into one watch_store call per store
- Split apply_msg and describe_cronjob to the size limit
- Give the $ line a command type that quotes every name
- Decide in one place what leaving a context does to each write
- Connect to a pod in one way that reads its uid afterwards
- Split the functions over 50 lines
- Tell the run a log shows and its end in one place

### Tests

- Cover G on an ended log
- Cover the watcher step function and pod_scope
- Compare two sizes instead of a fixed limit in the linear-time tests
- Compare two sizes in the huge-message test of hide_queries
- Measure the two sizes of assert_linear in turns
- Hold the free port of a port-forward test until the test is over
- Cover a write whose answer is lost or cannot be read
- Tell the client that the log server closes its connections
- Wait for a closed port that a starting program still holds
- Keep starting programs away from the ports of five more tests
- Catch a forward step that ends before its port is closed every time
- Keep the check of linear time from failing on a busy machine
- Keep the tests with a time limit from failing on a busy computer
- Check every tab for users with different rights
- Check that no normal state has a red mark

## 0.1.0 — 2026-12-13

### Documentation

- Fill in the project goal, v1 scope and stack proposal
- Add TUI and Kubernetes rules, skills and the format hook to the project rules
- Limit superpowers skills to ones that fit the project rules
- Add badges, scope and build steps to the README
- Add the approved screen design
- Separate the theme flag sentence from the palette table

### Features

- Add the Cargo skeleton with --help and --version
- Add a script for the local kind test cluster
- Add the app shell with tabs, footer and themes
- Quit with Ctrl+C as well as q

### Fixes

- Exit with a message instead of a panic when there is no terminal
- Leave no escape codes behind when the terminal cannot start

### Maintenance

- Start from the RuleForge template
- Keep .claude out of git

### Refactoring

- Simplify the theme palettes, tab keys and help popup

### Tests

- Close phase 1 with dependency policy and help popup tests


