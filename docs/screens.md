# Screens

**Approved:** 2026-12-13 by the user, with the three choices in "Decided at approval" below. **Problems tab (tab 4) approved 2026-12-14:** the user left the decision to Claude, who approved it (cluster-wide list without `/` and `n`, `lab/stuck` and `shop/worker` as warnings, popup over the table's full width).

**HPAs that cannot scale in Problems (Phase 4b) approved 2026-12-20 by the user**, as worded below: the HPA row, the popup without Container and Where, and the HorizontalPodAutoscalers notes. **Failed Jobs in Problems (Phase 4b) approved 2026-12-20 by the user**, as worded below: the Job row, the popup without Container and Where, and the Jobs notes. **Tab bar, Keys table and Help popup (Phase 4) approved 2026-12-17 by the user**, as drawn, with `x` (context picker), `b` (kind list) and `d` / `y` on Pods, Nodes and Problems.

**Resources tab, detail views and context picker (Phase 4) approved 2026-12-17**: the user left the choice to Claude, who approved them as drawn (section "Resources (tab 6)").

**Logs, describe and YAML views (Phase 4) approved 2026-12-17 by the user**, as drawn (section "Logs, describe and YAML").

**Analysis tab (Phase 5) drawn and approved by the user 2026-12-25** (section "Analysis (tab 5)").

**Write dialogs (Phase 6) drawn and approved by the user 2026-12-25** (section "Write dialogs (Phase 6)").

**Several kubeconfigs (Phase 9) drawn and approved by the user 2026-12-30** (section "Context picker: added kubeconfig files").

**Found kubeconfigs (Phase 12) drawn and approved by the user 2027-01-02** (sections "Context picker: found kubeconfig files" and "All contexts on the command line").

This is the layout, wording and key contract for the k8rs TUI. `.claude/rules/tui.md` makes it binding: a screen that differs from this file is changed here first, with the user's approval. The source design is the canvas "k8rs TUI screen design" (Catppuccin, nine boards). The mockups below carry it over at 120×36 and 80×24. Their sample data comes from the local `kind-k8rs` cluster (Kubernetes v1.37.0, seeded by `scripts/cluster.sh seed`) on 2026-12-13. Certificate dates are examples: k8rs reads them from the kubeconfig, and this file was not written from one.

## What we took from others

Ideas only, nothing copied. Every note is based on the project's README or source as read on 2026-12-13.

- **ratatui demo2** (https://github.com/ratatui/ratatui/tree/main/examples/apps/demo2): the root is three rows, `Length(1)` title and `Tabs`, `Min(0)` body, `Length(1)` key-hint line. That is our frame, plus the header row and the `$` line. Every style comes from one `const THEME` struct of `Color::Rgb` values. That is the model for `src/theme.rs`. Tables pair a `TableState` with a `Scrollbar`, and popups `Clear` their area before drawing. The README itself is only two lines; these notes come from `src/app.rs`, `src/theme.rs` and `src/tabs/*.rs`.
- **ratatui app showcase** (https://ratatui.rs/showcase/apps/): a list of apps with one line and a GIF each. Its text says nothing about UI patterns. It was useful only to find comparable tools (bottom, gitui, oxker for containers).
- **k9s** (https://github.com/derailed/k9s): `?` opens the active key list, `/` filters (regex, label, fuzzy), and `ctrl-w` toggles wide columns. We take `?`, `/` and the "wide columns only when there is room" idea, shown as a hint line instead of a hidden key. Its README admits there may be "no resources visible initially until local caches have finished populating". Its tracker has an open issue asking to tell "none" apart from "not loaded yet" (`tmp/reference/PRIOR-ART.md` C2). That is why loading and empty are two different screens here.
- **kdash** (https://github.com/kdash-rs/kdash): Kubernetes TUI in Rust (ratatui). `?` shows the full key list, an info bar can be hidden, and `w` reveals all columns "when the viewport is wide enough". Counts sit in tabs and titles, and zero-count badges are hidden. It ships a light theme as well as a dark one. We take counts in block titles and keep both light and dark in mind from the start.
- **gitui** (https://github.com/gitui-org/gitui): "context based help (no need to memorize tons of hot-keys)". The bottom line lists only the keys that work in the current state. Our key-hint line changes with the state (filter, popup, error) for the same reason.
- **bottom** (https://github.com/ClementTsang/bottom): widgets can be laid out and one can be focused (expanded), there is an htop-like basic mode, and `?` opens the key list. We take one idea: the same data in a denser layout when space is short. That is our 80×24 variant, which stacks or narrows blocks instead of cutting them off.

## Frame

Every screen except "terminal too small" uses the same frame. Rows from top to bottom:

| Row | Height | Content | Widget |
|---|---|---|---|
| header | 1 | `⬢ k8rs │` cluster URL, Kubernetes version · on the right the context as a label, the words about writes, the connection state | `Line` of `Span`s |
| tabs | 1 | the tab bar (see Tab bar), selected tab highlighted | `Tabs` |
| rule | 1 | `─` across | `Block` top border |
| body | rest | the tab's blocks | `Block::bordered().border_type(Rounded)` + widget |
| rule | 1 | `─` across; in write mode it also holds the status line (section "Write dialogs") | |
| `$` line | 1 | `$ <kubectl command>` for the current view · `kubectl parity` on the right | `Line` |
| keys | 1 | key hints valid **in the current state** | `Line` |

- The name of the connected context is a label left of the connection state, drawn as the selected tab is (`accent` background), so the cluster in use is read at a glance. It is shown only there, and after a switch with `x` it names the new context at once, also while that loads or cannot be reached (user, 2026-12-30).
- At 80 columns the header drops the cluster URL and the word `kubernetes`: `⬢ k8rs │ v1.37.0`. The Overview's Cluster block still shows the URL.
- The cluster URL is shown without its user, password and query; the path stays, because Rancher and others tell clusters apart by it. When an `@` or `%40` is left after the user and password, or the scheme is not `http` or `https`, an unescaped password may have cut the address, so k8rs does not connect and says `the server address in the kubeconfig may contain a badly written password; write / ? # @ in it as %2F %3F %23 %40`, without the address (user, 2026-12-25).
- When the scope is not "all namespaces", the header says so (`ns default`, `scope: ns shop`).
- The `$` line is display text only and is never executed. It names a command that prints the same data as the view. `kubectl parity` is left out when the command needs the whole width.
- In the mockups the selected tab is written `[1 Overview]`. On screen it is `accent` background with `base` text, so the brackets are not drawn.
- The selected table row starts with `▶` and has the `selected` background. Colour is never the only signal (see Palette).
- A popup is drawn over the tab after `Clear`, centred, with `esc close` in its bottom border. The `$` line follows the popup (for example `kubectl describe pod …`).
- A table shows a `Scrollbar` on its right border only when its rows don't fit. The sample cluster's 14 pods fit at both sizes, so no mockup shows one.
- Long text is cut with `…`, never wrapped into the next column. A long line goes on in the next one only in the YAML view (section "YAML") and in some describe rows (section "Detail views").

### Tab bar

A tab's number never changes. The final bar has six tabs:

```text
  1 Overview   2 Nodes  [3 Pods]   4 Problems   5 Analysis   6 Resources
```

- The bar is 72 columns, so it fits at 80×24.
- `Tab` and `Shift+Tab` go to the next and the previous tab on the bar and wrap around.
- The mockups of the screens drawn before this section show the bar their phase had. The bar above is the final one, and each later screen box draws it.

### Header connection state

| Shown | When |
|---|---|
| `● connected` (ok) | the last API call or watch event succeeded |
| `○ not connected yet` (muted) | before the first connection attempt; only the App shell, before Phase 2 connects |
| `○ no cluster yet` (muted) | k8rs started without a current context and no context was picked yet |
| `◌ loading` (muted) | the first list for the current tab is still arriving |
| `◌ reconnecting` (warn) | a watch dropped and could not reconnect at once; it is being restored and data on screen may be stale. A drop that reconnects at once is not shown |
| `× login expired` (error) | the server refuses the login, or the login program gave none; data on screen may be stale |
| `◌ data incomplete` (warn) | the watches go on, but one object (a node, pod, Warning event, Job or HPA; on Resources also one of the open kind, on Analysis one of any list the reports read) could not be read, so it may be missing or out of date; `r` asks for a new full list, and only a full list ends this state. A denied or dropped node or pod watch is shown first, and so are the open tab's own loading and error states |
| `× unreachable` (error) | the API server cannot be reached; retried forever, never an exit |
| `× access denied` (error) | the first load got a 403 (for example on the pods of the namespace too: section "Permission denied"), or a later one on a list that was read before; the block names what Kubernetes said. A denied pod list of all namespaces and a denied node list are different: see Permission denied |
| `× not found` (error) | the API server answered 404; the address may not be a Kubernetes API server |
| `× error` (error) | any other failure, with its text |
| `read-only` (muted), left of the state | `--read-only` was given |
| `name clash` (warn), left of the state; `name clash · read-only` with `--read-only` | another kubeconfig file defines the same name differently, so this context may not be the one meant (section "Context picker") |
| `PROTECTED · writes off` / `writes ON` / `read-only` / `name clash` / `name clash · read-only`, left of the state, the whole row red | the context is marked (section "Write dialogs") |
| `× login expired` (error) | the API server answered 401; same layout as the 403 block, it says to log in again (REQUIREMENTS: a 401 is not a 403). It is tried again by itself, but only with `r` when the user is a login program (section "Login program") |

## Palette

Catppuccin, implemented in `src/theme.rs` as `Color::Rgb` constants. No other file names a colour. On a terminal without truecolor (`COLORTERM` is not `truecolor` or `24bit`), every role falls back to the terminal's own 16 colours, so the user's scheme wins.

| Role | Used for | Mocha (dark) | Latte (light) | 16-colour fallback |
|---|---|---|---|---|
| ok | Running, Ready, connected, certificate > 30 days | `#a6e3a1` green | `#40a02b` green | `Green` |
| warn | Pending, reconnecting, certificate 8–30 days | `#f9e2af` yellow | `#df8e1d` yellow | `Yellow` |
| error | failing pods, unreachable, 403/401, certificate ≤ 7 days or expired | `#f38ba8` red | `#d20f39` red | `Red` |
| muted | labels, Completed, hints, loading | `#a6adc8` subtext0 | `#6c6f85` subtext0 | `DarkGray` |
| accent | selected tab, app name | `#89b4fa` blue | `#1e66f5` blue | `Blue` |
| border | block borders, rules | `#6c7086` overlay0 | `#9ca0b0` overlay0 | `DarkGray` |
| selected | selected row background | `#313244` surface0 | `#ccd0da` surface0 | `Modifier::REVERSED` |
| popup | popup background | `#181825` mantle | `#e6e9ef` mantle | terminal default |
| text | everything else | `#cdd6f4` text | `#4c4f69` text | terminal default |

The canvas also has Frappé and Macchiato. They are dark flavours with the same roles. Their hex values, copied from the canvas, go into `theme.rs` the same way:

| Role | Frappé | Macchiato |
|---|---|---|
| ok | `#a6d189` | `#a6da95` |
| warn | `#e5c890` | `#eed49f` |
| error | `#e78284` | `#ed8796` |
| muted | `#a5adce` | `#a5adcb` |
| accent | `#8caaee` | `#8aadf4` |
| border | `#737994` | `#6e738d` |
| selected | `#414559` | `#363a4f` |
| popup | `#292c3c` | `#1e2030` |
| text | `#c6d0f5` | `#cad3f5` |

The flavour is chosen with `--theme latte|frappe|macchiato|mocha`, and the default is `mocha`. A flavour given with `--theme` is remembered in `~/.config/k8rs/theme` (decision 005), so the next plain `k8rs` opens with it.

- **Colour is never the only carrier of meaning.** Every status keeps its word (`CrashLoopBackOff`, `Pending`), and lists add a symbol: `×` failing, `◷` waiting, `✓` fine, `●` connected, `◌` in progress. The selected row has `▶` as well as its background.
- Bold is never the only signal, because each terminal renders it differently (`PRIOR-ART.md` D2).
- Glyphs: every symbol here has East Asian width N or A, so it is one column in `unicode-width`, the library ratatui measures with. None has width W. `⚠` is avoided because some terminals draw it as a two-column emoji.

## Keys

One table for every read key. A key listed under a state works only there, and a key is never bound twice in the same state. While a popup, picker or view is open only its own keys work, plus `?`, `q`, `C` and `Y`; the exceptions, text inputs and a running drain, are in "Write dialogs".

| Key | Action | Where |
|---|---|---|
| `1`–`6` | go to that tab | everywhere except with a popup, picker or view open |
| `Tab` `Shift+Tab` | next / previous tab on the bar | same |
| `j` `k` · `↑` `↓` | move the selection; scroll in a view | tables, lists, pickers, log / describe / YAML views |
| `g` `G` | first / last row; top / bottom of a view | same |
| `Enter` | open the detail popup | Nodes, Pods, Problems |
| `Enter` | open the pods of the selected node | Analysis, Drain safety |
| `←` `→` | previous / next kind | Resources |
| `←` `→` | previous / next report | Analysis |
| `Shift+←` `Shift+→` | previous / next group, at the kind last seen there | Resources |
| `Enter` | open describe where the kind has `d`, else YAML where it has `y`, else nothing; Events open the full message | Resources |
| `Enter` | choose the highlighted name | pickers: namespace, context, container |
| `Esc` | close the popup, picker or view · clear an active filter or search (a search first, then the next `Esc` closes its view) · go back from the pods of an object (its filter first) | popup, picker, view, filter, search, the pods of an object |
| `/` | filter by name, or by label (`app=web`) | Nodes, Pods, Resources, once the first load is over |
| `/` | search the text, or change the search text | log view with lines, describe or YAML view once the object is there |
| `n` `N` | next / previous line with a match | log, describe or YAML view with a search |
| `n` | pick a namespace, or all | Pods, but not over the pods of an object; Resources (namespaced kinds only; cluster-scoped kinds ignore it); both once the first load is over |
| `b` | sort by restarts, then newest first, then by name again | Pods |
| `P` | the pods of this object, in the Pods tab; `Esc` goes back | Nodes; Resources: Deployments, StatefulSets, DaemonSets, Jobs, Services, ServiceAccounts |
| `x` | pick the context | everywhere except with a popup, picker, view or the filter prompt open |
| `A` | add a kubeconfig file, or a directory of them | the context picker, unless the list of added files cannot be read |
| `D` | take the kubeconfig file of the highlighted row off the list, or its directory when that was added; the file itself stays | the context picker, on a row of an added file or directory |
| `:` | go to a kind, or to Pods or Nodes, by its name | same, once the first load is over |
| `l` | logs of the selected pod | Pods, Problems (on a row that has a pod), and their popups; never in Resources |
| `d` | describe | Pods, Nodes, Problems (pod and node rows), and their popups; the Resources kinds that have it (per-kind table of the Resources screen design) |
| `y` | YAML | same places as `d`, and the Resources kinds that have it |
| `v` | reveal hidden values (env values, commands and arguments, HTTP header values, HTTP path queries, address queries, passwords and commands in status messages, ConfigMap values, volume settings, annotation values of an Ingress, a Service, a Gateway, a GatewayClass or an HTTPRoute, those in a Gateway's `spec.infrastructure` included, or of an object made from a Gateway) | YAML views |
| `f` | follow on / off | log view |
| `p` | the previous run of the container on / off | log view |
| `c` | pick the container, init containers marked, or all of them | log view of a pod with more than one container |
| `T` | show / hide the time of each line | log view with lines |
| `S` | time window: all, the last 5m, 15m, 1h, 24h, all again | log view, but not of a container that has not run, a failed read or a deleted pod |
| `r` | try again: reconnect, resume an ended log stream, check a failed or not-installed kind again | the unreachable state, an ended log stream, a failed or not-installed kind, a report list that is denied, failed or not installed; on every tab while the header says `◌ data incomplete`: a new full list, asked for beside the running watch, which goes on if the list fails; `r try again` is then the first hint of the key line, except where the tab's own hints already name it (Drain safety without its budgets) |
| `C` | copy the whole `$` command, also what the screen cuts | everywhere `q` quits, the help and dialogs without an input included; text inside a prompt, an input (the path of an added file too) and the box of `:`; nothing while a write runs |
| `Y` | copy the name of the selected object, without namespace or kind: the highlighted row, or the object of the open view, popup or dialog (a log view: the pod; Events: the event itself) | where `C` works and there is an object; nothing on Overview, a certificate of the kubeconfig, a pile of evicted pods, in the help and in a picker |
| `?` | help popup, `?` again closes it | everywhere; text inside a prompt, the box of `:` and the box that adds a file |
| `q` | quit | everywhere; inside the filter or search prompt, the box of `:` and the box that adds a file `q` is text and `Esc` leaves first |
| `Ctrl+C` | quit | everywhere, also inside the filter prompt (raw mode turns it into a key, not a signal) |

- **Letters used by read keys:** `b c d f g j k l n p q r v x y`, `A`, `C`, `D`, `G`, `N`, `P`, `S`, `T` and `Y`. Nothing else is bound, so a new read key takes a letter outside this list.
- **A paste is never a key press.** It goes into the open `/` filter or search as one line of text: line breaks and control characters are dropped, it never counts as `Enter`, and it ends at 253 characters like typed text (1024 in a list when it holds a `=` or a `/`, for labels). It also goes into the path of "Add a kubeconfig file": line breaks and control characters are dropped, but a character that cannot be seen stays and is written out (`\u{200b}`), and a path over 400 characters is refused, not cut (**changed 2026-12-31 in an unattended run, user to review**). Everywhere else, the inputs of the write dialogs included, it does nothing. This needs a terminal with bracketed paste; one without it sends a paste as single keys, and one that does not clean the pasted text lets an end-of-paste code hidden in it (`ESC[201~`) end the paste early, so the rest arrives as keys.
- **The key line** (bottom row) lists the keys of the current state, most useful first, and always ends with `? help  q quit`. The gap is three spaces at 120 columns and two at 80. A hint that does not fit whole is left out, from the right, before `? help` and `q quit`; a hint is never cut in the middle. What is left out is still in the help popup.
- The user chose `x` and `b`, and `d` / `y` on Pods, Nodes and Problems, when approving this section (2026-12-17). The todo had only fixed `l` for Pods and Problems, and `d` / `y` for Resources.

### Write keys

For Phase 6, not offered under `--read-only`, and final since decision 014 (user, 2026-12-25). Their dialogs are in the section "Write dialogs (Phase 6)". Each takes a letter outside the read list, so none shares a letter with a read key, and none has a read meaning in any state.

| Key | Operation | Where |
|---|---|---|
| `s` | scale | Deployments, StatefulSets; a pod: its owner |
| `t` | rollout restart | Deployments, StatefulSets, DaemonSets; a pod: its owner |
| `u` | rollout undo | Deployments; Problems, on a pod of the newest revision when an older one exists |
| `Delete` | delete pod | a pod |
| `o` | cordon / uncordon | a node |
| `i` | drain | a node |
| `e` | exec | a pod |
| `w` | port-forward; again to stop it | a pod |
| `m` | edit | Deployments, StatefulSets, DaemonSets; a pod: its owner |
| `a` | approve CSR | Analysis, Certificates, on a pending request |
| `z` | suspend / resume (decision 023) | a CronJob, from the table only |
| `h` | run now (decision 023) | a CronJob, from the table only |

"A pod" is a pod row in Pods or Problems, or its open popup; "a node" is a row in Nodes, or its open popup. In the context picker `p` protects a context or removes the protection. In every dialog `Enter` confirms and `Esc` cancels.

### Go to a kind (`:`)

**Drawn 2026-12-29 in an unattended run, not yet seen by the user.** `:` opens a box on every tab once the first load is over. A name and `Enter` go to that kind, or to the Pods or the Nodes tab.

- The short name, the singular and the plural match, in any case: `pvc`, `persistentvolumeclaim`, `persistentvolumeclaims`; `po` and `no` too. A whole name comes first, then names that start with the text, then names that hold it, each in the order Pods, Nodes, sub-tabs. Without text all are listed.
- Every key but `Backspace`, `↑` `↓`, `Enter`, `Esc` and `Ctrl+C` is text or does nothing, so `q`, `?`, `r` and `1`-`6` are text. At most 63 characters. New text highlights the first row.
- The box is as high as its rows and grows downwards, so the typed text stays in its place. A list that does not fit scrolls.
- What is open already only closes the box. From another tab the kind last open keeps its `/` filter, as with `6`; another kind starts without one. The picked namespace stays.
- From the pods of an object a jump ends that view, and `:po` shows all pods, as `3` does. `Esc` in the box leaves it open.
- The `$` line stays that of the tab below.
- The help names it next to `x`; the key line does not.

```text
╭─ Go to a kind ───────────────────────────╮
│ : pv█                                    │
│▶pv    PersistentVolumes                  │
│ pvc   PersistentVolumeClaims             │
╰──────────────────────────── ⏎ open  esc ─╯
  type a kind  ↑↓ move  ⏎ open  esc close
```

Without a match, and `Enter` does nothing:

```text
╭─ Go to a kind ───────────────────────────╮
│ : pvxyz█                                 │
│ No kind is called "pvxyz".               │
╰──────────────────────────── ⏎ open  esc ─╯
```

## Overview (tab 1)

**Certificates as numbers and How full approved 2026-12-25 by the user**, as drawn. Sample data is `kind-k8rs` with `seed` + `seed-extra` on that day.

The Cluster block is key/value lines plus a `Gauge` for nodes ready. "Pods by phase" is a horizontal `BarChart` in four groups:
- **Running:** phase Running and no container failing.
- **Pending:** phase Pending, not scheduled or not started.
- **Failing:** phase Failed, or any container waiting with an error reason such as `CrashLoopBackOff` or `ImagePullBackOff`.
- **Completed:** phase Succeeded.

Kubernetes reports `CrashLoopBackOff` pods as phase Running, so the plain phase would hide them. That is why there is a Failing group. "Needs attention" lists failing and pending pods and nodes that need attention (never Jobs), each with a one-line plain-language reason. It uses the Problems tab's row wording, and shows at most its first entries; when nothing needs attention it says "Nothing needs attention · N pods running" (same as the empty Problems tab).

The 120-column layout is used only when the Needs attention block keeps at least 3 inner rows; otherwise the 80-column layout is used, so at 120×24 the block is still drawn.

- **Certificates** have no block. They are the last rows of the Cluster block: the days left, in the colour of the level (> 30 ok, 8–30 warn, ≤ 7 or expired error), and the date. At 80 columns the date is left out; Analysis, Certificates has it. A certificate that cannot be read shows its error in the same place. With none: `Certificates  none in this kubeconfig` (`none in kubeconfig` at 80 columns).
- **How full** adds up the Capacity report over all nodes: what pods reserve (their requests), not what they use. Finished pods and pods without a node are left out. One `LineGauge` each for CPU, memory and pods, ok below 90%, warn from 90%, as in Capacity. No new request to the API server.
- **More than one node:** the title names the fullest node, because the total can look empty while one node is full. The title is warn from 90%.
- **Nodes denied (403):** `Nodes ready` has `you may not list nodes` in place of the gauge, never `0 / 0`; with another failure before the first list `could not be read`. The `$` line leaves out `kubectl describe nodes`; with pods of one namespace it is `kubectl version && kubectl get pods -n <namespace>`, because `cluster-info` needs a right in kube-system (added 2026-12-31).
- **Namespaces denied (403):** `Namespaces` has `you may not list namespaces`, at 80 columns `you may not list them`; with another failure `could not be read` (added 2026-12-31).
- **States:** pods denied or limited to one namespace, or nodes denied: the missing permission in place of the bars, never a part of the sum. While the lists load: `Reading nodes and pods…`. A list that could not be read: `The pods could not be read.` and the reason. A node that reports no size: `?` for that row. Pods or nodes out of date: the bars are muted and the title says `out of date`.
- **`$` line:** `kubectl describe nodes` replaces `kubectl get nodes`, because it prints the reserved amounts too.
- **The numbers follow the cluster** (added 2026-12-31): pods and nodes come from the watched lists, so they change without a key. The namespaces are not watched; they are read again with the version of the API server, which is when Analysis opens or reads its lists again.
- Pods in the Unknown phase add a fifth row to the pods block; at 80 columns the top then takes one row from Needs attention.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
 [1 Overview]  2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 ╭─ Cluster ──────────────────────────────────────────────╮  ╭─ Pods by phase · 32 total ─────────────────────────────╮
 │                                                        │  │                                                        │
 │  Context       kind-k8rs                               │  │  Running    ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇ 17      │
 │  API server    https://127.0.0.1:45481                 │  │  Pending    ▇▇ 1                                       │
 │  Kubernetes    v1.37.0                                 │  │  Failing    ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇ 13              │
 │  Created       2026-12-16  (8 days ago)                │  │  Completed  ▇▇ 1                                       │
 │  Namespaces    8                                       │  │                                                        │
 │                                                        │  ╰────────────────────────────────────────────────────────╯
 │  Nodes ready   ████████████████████████  1 / 1  100%   │  ╭─ How full · reserved by pods ──────────────────────────╮
 │                                                        │  │                                                        │
 │  Cluster CA          3641 days left · 2036-12-13       │  │  CPU      ━──────────────  950m of 12             7%   │
 │  Client certificate   356 days left · 2027-12-16       │  │  Memory   ━──────────────  322Mi of 23.2Gi        1%   │
 │                                                        │  │  Pods     ━━━━───────────  28 of 110             25%   │
 │                                                        │  │                                                        │
 ╰────────────────────────────────────────────────────────╯  ╰────────────────────────────────────────────────────────╯

 ╭─ Needs attention · 23 ─────────────────────────────────────────────────────────────────────────────────────────────╮
 │                                                                                                                    │
 │  × demo/api                        CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before e…  │
 │  × lab/bad-config                  CreateContainerConfigError · the ConfigMap no-such-config does not exist        │
 │  × lab/bad-image                   ImagePullBackOff · the image busybox:doesnotexist could not be pulled; kubele…  │
 │  × lab/bad-name                    InvalidImageName · the image name NGINX:::latest is not valid; kubelet says: …  │
 │  × lab/clean-exit                  Completed · it ended without an error (exit code 0)                             │
 │  × lab/crash                       Error · it crashed (exit code 1)                                                │
 │  × lab/init-crash/init             Init:CrashLoopBackOff · init container init crashed (exit code 1); the app ha…  │
 │  × lab/killed                      CrashLoopBackOff · it was killed; the code does not say by whom (exit code 13…  │
 │  × lab/oom                         CrashLoopBackOff · it ran out of memory and was stopped (exit code 137); reso…  │
 │  +14 more · 4 Problems lists everything.                                                                           │
 │                                                                                                                    │
 ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl cluster-info && kubectl describe nodes && kubectl get pods -A                                 kubectl parity
  1-6 tabs   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
 [1 Overview]  2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Cluster ───────────────────────────╮  ╭─ Pods · 32 ─────────────────────────╮
│ Context     kind-k8rs               │  │ Running    ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇ 17     │
│ API         https://127.0.0.1:45481 │  │ Pending    ▇ 1                      │
│ Kubernetes  v1.37.0                 │  │ Failing    ▇▇▇▇▇▇▇▇▇▇▇▇▇ 13         │
│ Created     2026-12-16 (8 days ago) │  │ Completed  ▇ 1                      │
│ Namespaces  8                       │  ╰─────────────────────────────────────╯
│ Nodes ready ██████████ 1/1          │  ╭─ How full · reserved by pods ───────╮
│                                     │  │ CPU     ━───────── 7% of 12         │
│ Cluster CA  3641 days left          │  │ Memory  ━───────── 1% of 23.2Gi     │
│ Client cert  356 days left          │  │ Pods    ━━━─────── 25% of 110       │
╰─────────────────────────────────────╯  ╰─────────────────────────────────────╯
╭─ Needs attention · 23 · the other 8 pods are running ────────────────────────╮
│ × demo/api              CrashLoopBackOff · it crashed (exit code 1); Kubern… │
│ × lab/bad-config        CreateContainerConfigError · the ConfigMap no-such-… │
│ × lab/bad-image         ImagePullBackOff · the image busybox:doesnotexist c… │
│ × lab/bad-name          InvalidImageName · the image name NGINX:::latest is… │
│ +19 more · 4 Problems lists everything.                                      │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl cluster-info && kubectl describe nodes && kubectl get pods -A
  1-6 tabs  ? help  q quit
```

Several nodes, at 120 and at 80 columns:

```text
╭─ How full · fullest node: worker-2, memory 91% ────────╮
│                                                        │
│  CPU      ━━━━━━━━━──────  14200m of 24          59%   │
│  Memory   ━━━━━━━━━━━━───  38.1Gi of 46.4Gi      82%   │
│  Pods     ━━━────────────  61 of 330             18%   │
│                                                        │
╰────────────────────────────────────────────────────────╯
╭─ How full · worker-2: memory 91% ───╮
│ CPU     ━━━━━━──── 59% of 24        │
│ Memory  ━━━━━━━━── 82% of 46.4Gi    │
│ Pods    ━━──────── 18% of 330       │
╰─────────────────────────────────────╯
```

Pods denied:

```text
╭─ How full ─────────────────────────────────────────────╮
│                                                        │
│  Cannot be added up: 403 Forbidden                     │
│  list + watch pods in all namespaces                   │
│                                                        │
╰────────────────────────────────────────────────────────╯
```

At 80 columns, Cluster and Pods sit side by side in narrower blocks. Certificates lose their date, and each "Needs attention" entry is one line, cut with `…`. The Overview key line lists only `1-6 tabs`: it has no selection, filter or detail keys. When more pods need attention than the block has rows, its last row reads `+N more · 4 Problems lists everything.` and the "other pods are running" note is left out (the 80-column layout, also used at 120×24, keeps it in the title).

## Nodes (tab 2) and node detail popup

The table shows the `kubectl get nodes -o wide` columns, in the same order and with the same headers. Columns that don't fit are hidden from the right, and a `→` line names every hidden one and the width all of them need for the rows on screen. They are all in the detail popup. `Enter` opens the popup: conditions in plain words, capacity vs allocatable, address, taints, labels (all of them, cut with `…`), runtime and kernel. The key line lists only keys that work here: `n` is not one of them, and while the popup is open it shows `esc close`. `/` and `P` (the pods of the node) work here too; until the box "Name the new keys" only the top border names `/` (from 120 columns), and nothing names `P`.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Nodes · 1/1 ready ──────────────────────────────────────────────────────────────────────────────────────────────────╮
│ NAME               STATUS ROLES         AGE   VERSION INTERNAL-IP EXTERNAL-IP OS-IMAGE        KERNEL-VERSION         │
│▶k8rs-control-plane Ready  control-plane 5h40m v1.37.0 172.18.0.2  <none>      Debian GNU/Lin… 7.3.8-1-cachyos (amd64)│
│ → CONTAINER-RUNTIME: Enter, or a terminal 139 columns wide                                                           │
│                                                                                                                      │
│                   ╭─ Node · k8rs-control-plane ──────────────────────────────────────────────────╮                   │
│                   │  Conditions  ✓ Ready   ✓ no memory, disk or PID pressure                     │                   │
│                   │                                                                              │                   │
│                   │                capacity    allocatable                                       │                   │
│                   │  CPU           12          12                                                │                   │
│                   │  Memory        23.2 GiB    23.2 GiB                                          │                   │
│                   │  Pods          110         110                                               │                   │
│                   │                                                                              │                   │
│                   │  Address     InternalIP 172.18.0.2                                           │                   │
│                   │  Taints      none                                                            │                   │
│                   │  Labels      beta.kubernetes.io/arch=amd64  beta.kubernetes.io/os=linux  kub…│                   │
│                   │  Runtime     containerd://2.3.4 · Debian GNU/Linux 13 (trixie)               │                   │
│                   │  Kernel      7.3.8-1-cachyos (amd64)                                         │                   │
│                   ╰────────────────────────────────────────────────────────────────── esc close ─╯                   │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe node k8rs-control-plane                                                              kubectl parity
  esc close   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Nodes · 1/1 ready ──────────────────────────────────────────────────────────╮
│ NAME               STATUS ROLES         AGE   VERSION INTERNAL-IP EXTERNAL-IP│
│▶k8rs-control-plane Ready  control-plane 5h40m v1.37.0 172.18.0.2  <none>     │
│ → OS-IMAGE, KERNEL-VERSION, CONTAINER-RUNTIME: Enter, or ≥ 139 columns       │
│   ╭─ Node · k8rs-control-plane ──────────────────────────────────────────╮   │
│   │  Conditions  ✓ Ready   ✓ no memory, disk or PID pressure             │   │
│   │                                                                      │   │
│   │                capacity    allocatable                               │   │
│   │  CPU           12          12                                        │   │
│   │  Memory        23.2 GiB    23.2 GiB                                  │   │
│   │  Pods          110         110                                       │   │
│   │  Address     InternalIP 172.18.0.2                                   │   │
│   │  Taints      none                                                    │   │
│   │  Labels      beta.kubernetes.io/arch=amd64  beta.kubernetes.io/os=li…│   │
│   │  Runtime     containerd://2.3.4 · Debian GNU/Linux 13 (trixie)       │   │
│   │  Kernel      7.3.8-1-cachyos (amd64)                                 │   │
│   ╰────────────────────────────────────────────────────────── esc close ─╯   │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe node k8rs-control-plane                      kubectl parity
  esc close  ? help  q quit
```

### Nodes denied (403)

Added 2026-12-31. A user with a role in one namespace only may never list nodes. The tab says so, and the rest of the app works, so the header stays `● connected`. It is not asked again by itself; `r` asks. With another failure before the first list the tab says `The nodes could not be read.` and the reason. 80×24:

```text
 ⬢ k8rs │ v1.37.0  scope: ns shop                          viewer   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ You may not list nodes in the whole cluster ────────────────────────────────╮
│                                                                              │
│                                                                              │
│  Kubernetes answered 403 Forbidden:                                          │
│  nodes is forbidden: User "dev" cannot list resource "nodes" in API group "… │
│                                                                              │
│  Missing permission: list + watch on nodes (core), the whole cluster.        │
│  Nodes belong to no namespace; a role in one namespace does not allow it.    │
│                                                                              │
│  Check it yourself:                                                          │
│    kubectl auth can-i list nodes                                             │
│                                                                              │
│  r  try again                                                                │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl auth can-i list nodes                                 kubectl parity
  r try again  1-6 tabs  ? help  q quit
```

A node watch that is refused after its list was read keeps the rows, with the notice `live updates stopped, rows may be stale` above them.

### Filter (`/`)

**Drawn 2026-12-29 in an unattended run, not yet seen by the user.** As on Pods: part of the name, case ignored, in the last body row; `Enter` keeps it, `Esc` clears it, and it stays when the tab changes. Nodes and Pods each have their own.

- The title counts the matches; the ready number still counts every node.
- The column widths come from every node, so filtering does not move them.
- Without a match there is no row, so `Enter`, `d`, `y`, `o` and `i` do nothing, and the `→` line is left out.
- `/` does nothing before the first load.
- `kubectl … | grep` in the `$` line also leaves out the header, and also keeps a row that matches in another column, as on Pods.

While typing, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Nodes · 1 of 1 match · 1/1 ready ──────────────────────────────────────────────────────────────────────── / filter ─╮
│ NAME               STATUS ROLES         AGE VERSION INTERNAL-IP EXTERNAL-IP OS-IMAGE        KERNEL-VERSION           │
│▶k8rs-control-plane Ready  control-plane 12d v1.37.0 172.18.0.3  <none>      Debian GNU/Lin… 7.4.0-6-cachyos (amd64)  │
│ → CONTAINER-RUNTIME: Enter, or a terminal 137 columns wide                                                           │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ / k8rs█                                                                                                              │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get nodes -o wide | grep -i k8rs                                                              kubectl parity
  type to filter   ⏎ keep filter   esc clear   ↑↓ move
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Nodes · 1 of 1 match · 1/1 ready ───────────────────────────────────────────╮
│ NAME               STATUS ROLES         AGE VERSION INTERNAL-IP EXTERNAL-IP  │
│▶k8rs-control-plane Ready  control-plane 12d v1.37.0 172.18.0.3  <none>       │
│ → OS-IMAGE, KERNEL-VERSION, CONTAINER-RUNTIME: Enter, or ≥ 137 columns       │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ / k8rs█                                                                      │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get nodes -o wide | grep -i k8rs                      kubectl parity
  type to filter  ⏎ keep filter  esc clear  ↑↓ move
```

No match, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Nodes · 0 of 1 match · 1/1 ready ──────────────────────────────────────────────────────────────────────── / filter ─╮
│ NAME               STATUS ROLES         AGE VERSION INTERNAL-IP EXTERNAL-IP OS-IMAGE        KERNEL-VERSION           │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                             No node name contains "zzz".                                             │
│                                                                                                                      │
│                                                 esc  clear the filter                                                │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ / zzz█                                                                                                               │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get nodes -o wide | grep -i zzz                                                               kubectl parity
  type to filter   ⏎ keep filter   esc clear   ↑↓ move
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Nodes · 0 of 1 match · 1/1 ready ───────────────────────────────────────────╮
│ NAME               STATUS ROLES         AGE VERSION INTERNAL-IP EXTERNAL-IP  │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                         No node name contains "zzz".                         │
│                                                                              │
│                             esc  clear the filter                            │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ / zzz█                                                                       │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get nodes -o wide | grep -i zzz                       kubectl parity
  type to filter  ⏎ keep filter  esc clear  ↑↓ move
```

## Pods (tab 3)

Columns are those of `kubectl get pods -A`: NAMESPACE, NAME, READY, STATUS, RESTARTS, AGE. In a single namespace the NAMESPACE column stays, so the layout does not shift. STATUS is coloured: ok for Running, warn for Pending, error for failing statuses, muted for Completed. Rows are sorted like kubectl: namespace, then name, until `b` sorts them (Sort).

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ──────────────────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE          NAME                                       READY STATUS           RESTARTS     AGE                │
│▶demo               api                                        0/1   CrashLoopBackOff 5 (2m ago)   5m                 │
│ demo               web-b695798d4-4jqz9                        1/1   Running          0            5m                 │
│ demo               web-b695798d4-n4n96                        1/1   Running          0            5m                 │
│ kube-system        coredns-559f6c778d-czsx4                   1/1   Running          0            5m                 │
│ kube-system        coredns-559f6c778d-zdstd                   1/1   Running          0            5m                 │
│ kube-system        etcd-k8rs-control-plane                    1/1   Running          0            5m                 │
│ kube-system        kindnet-wxdz7                              1/1   Running          0            5m                 │
│ kube-system        kube-apiserver-k8rs-control-plane          1/1   Running          0            5m                 │
│ kube-system        kube-controller-manager-k8rs-control-plane 1/1   Running          0            5m                 │
│ kube-system        kube-proxy-lbcgn                           1/1   Running          0            5m                 │
│ kube-system        kube-scheduler-k8rs-control-plane          1/1   Running          0            5m                 │
│ local-path-storage local-path-provisioner-75f7fc7dc5-42ngg    1/1   Running          0            5m                 │
│ shop               migrate-rl95t                              0/1   Completed        0            5m                 │
│ shop               worker                                     0/1   Pending          0            5m                 │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                                                                   kubectl parity
  1-4 tabs   j/k move   ⏎ detail   / filter   n namespace   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ─────────────────────────────────────────────────╮
│ NAMESPACE    NAME                       READY STATUS           RESTARTS   AGE│
│▶demo         api                        0/1   CrashLoopBackOff 5 (2m ago) 5m │
│ demo         web-b695798d4-4jqz9        1/1   Running          0          5m │
│ demo         web-b695798d4-n4n96        1/1   Running          0          5m │
│ kube-system  coredns-559f6c778d-czsx4   1/1   Running          0          5m │
│ kube-system  coredns-559f6c778d-zdstd   1/1   Running          0          5m │
│ kube-system  etcd-k8rs-control-plane    1/1   Running          0          5m │
│ kube-system  kindnet-wxdz7              1/1   Running          0          5m │
│ kube-system  kube-apiserver-k8rs-contr… 1/1   Running          0          5m │
│ kube-system  kube-controller-manager-k… 1/1   Running          0          5m │
│ kube-system  kube-proxy-lbcgn           1/1   Running          0          5m │
│ kube-system  kube-scheduler-k8rs-contr… 1/1   Running          0          5m │
│ local-path-… local-path-provisioner-75… 1/1   Running          0          5m │
│ shop         migrate-rl95t              0/1   Completed        0          5m │
│ shop         worker                     0/1   Pending          0          5m │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                           kubectl parity
  1-4 tabs  j/k move  ⏎ detail  / filter  n namespace  ? help  q quit
```

### Pod detail popup

"What it means" is the `why` sentence of the rules' finding for this pod (one per finding; a container's finding starts with its name), the same text the Problems tab and Overview use. The pod of a failed Job has no row of its own in Problems, but the popup still explains it. A pod no rule flags has no "What it means" section, only its status. The popup also suggests the next `kubectl` command to learn. The command is shown, never run.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ──────────────────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE          NAME                                       READY STATUS           RESTARTS     AGE                │
│▶demo               api                                        0/1   CrashLoopBackOff 5 (2m ago)   5m                 │
│ demo               web-b695798d4-4jqz9                        1/1   Running          0            5m                 │
│ demo               web-b695798d4-n4n96                        1/1   Running          0            5m                 │
│ kube-system        c╭─ Pod · demo/api ─────────────────────────────────────────────────────────╮  5m                 │
│ kube-system        c│                                                                          │  5m                 │
│ kube-system        e│  Status    CrashLoopBackOff                                              │  5m                 │
│ kube-system        k│  What it means                                                           │  5m                 │
│ kube-system        k│    It crashed (exit code 1); Kubernetes waits longer before each restart │  5m                 │
│ kube-system        k│                                                                          │  5m                 │
│ kube-system        k│  Container  api   busybox:1.36.1                                         │  5m                 │
│ local-path-storage l│    restarts 5   last run Terminated · Error · exit code 1                │  5m                 │
│ shop               m│    ready    no                                                           │  5m                 │
│ shop               w│                                                                          │  5m                 │
│                     │  Where      node k8rs-control-plane   pod IP 10.244.0.7                  │                     │
│                     │                                                                          │                     │
│                     │  Next step to learn                                                      │                     │
│                     │    $ kubectl logs api -n demo --previous                                 │                     │
│                     │    shows why the last run crashed                                        │                     │
│                     │                                                                          │                     │
│                     ╰────────────────────────────────────────────────────────────── esc close ─╯                     │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod api -n demo                                                                      kubectl parity
  1-4 tabs   j/k move   ⏎ detail   / filter   n namespace   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ─────────────────────────────────────────────────╮
│ NA╭─ Pod · demo/api ─────────────────────────────────────────────────────╮AGE│
│▶de│  Status    CrashLoopBackOff                                          │5m │
│ de│  What it means                                                       │5m │
│ de│    It crashed (exit code 1); Kubernetes waits longer before each     │5m │
│ ku│    restart                                                           │5m │
│ ku│                                                                      │5m │
│ ku│  Container  api   busybox:1.36.1                                     │5m │
│ ku│    restarts 5   last run Terminated · Error · exit code 1            │5m │
│ ku│    ready    no                                                       │5m │
│ ku│                                                                      │5m │
│ ku│  Where      node k8rs-control-plane   pod IP 10.244.0.7              │5m │
│ ku│                                                                      │5m │
│ lo│  Next step to learn                                                  │5m │
│ sh│    $ kubectl logs api -n demo --previous                             │5m │
│ sh│    shows why the last run crashed                                    │5m │
│   ╰────────────────────────────────────────────────────────── esc close ─╯   │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod api -n demo                              kubectl parity
  1-4 tabs  j/k move  ⏎ detail  / filter  n namespace  ? help  q quit
```

### Filter (`/`) and namespace picker (`n`)

The filter prompt takes the last body row. It matches on name as the user types, and the title counts matches. The namespace picker is a centred `List` popup, with "all namespaces" first. For a user who may read the pods of one namespace only (section "Permission denied"), "all namespaces" picks that namespace on Pods, so title, header and `$` line keep it (added 2026-12-31). On Resources it asks for all namespaces, because only the pods were refused: a kind the user may not list there says so in its own block. Both look the same at 120 columns, only centred in the wider table.

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 2 of 14 match ──────────────────────────────────────╮
│ NAMESPACE    NAME                       READY STATUS           RESTARTS   AGE│
│▶demo         web-b695798d4-4jqz9        1/1   Running          0          5m │
│ demo         web-b695798d4-n4n96        1/1   Running          0          5m │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ / web█                                                                       │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A | grep -i web                             kubectl parity
  type to filter   ⏎ keep filter   esc clear   ↑↓ move
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ─────────────────────────────────────────────────╮
│ NAMESPACE    NAME                       READY STATUS           RESTARTS   AGE│
│▶demo         api                        0/1   CrashLoopBackOff 5 (2m ago) 5m │
│ demo         web-b695╭─ Namespace ────────────────────╮        0          5m │
│ demo         web-b695│                                │        0          5m │
│ kube-system  coredns-│▶ all namespaces                │        0          5m │
│ kube-system  coredns-│  default                       │        0          5m │
│ kube-system  etcd-k8r│  demo                          │        0          5m │
│ kube-system  kindnet-│  kube-node-lease               │        0          5m │
│ kube-system  kube-api│  kube-public                   │        0          5m │
│ kube-system  kube-con│  kube-system                   │        0          5m │
│ kube-system  kube-pro│  local-path-storage            │        0          5m │
│ kube-system  kube-sch│  shop                          │        0          5m │
│ local-path-… local-pa│                                │        0          5m │
│ shop         migrate-╰────────────────── ⏎ pick  esc ─╯        0          5m │
│ shop         worker                     0/1   Pending          0          5m │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get namespaces                                        kubectl parity
  j/k move   ⏎ pick   esc close   q quit
```

### Filter by label (`/` with a `=`)

**Drawn 2026-12-29 in an unattended run, not yet seen by the user.** The same prompt on Pods and Nodes: a text with a `=` is a label filter, any other text stays a part of the name. A pod or node name cannot hold a `=`.

- `app=web`, `app==web` and `app!=web`; a comma means "and". Whole key and value, case counts, as in `kubectl -l`; `app!=web` also takes the rows without `app`.
- The `$` line has `-l` with the labels written the short way: no spaces, no `==`, no comma at the end.
- A comma at the end is ignored. `=web`, a part without a `=` (`app=web,tier`) and a `!=` that no label can hold show no row and `Write a label as key=value.`; the `$` line keeps `| grep`, which finds nothing either.
- `No pod has the label app=we.` is for one `=`; two labels or a `!=` read `No pod matches app!=web,tier=x.` On Nodes: `No node …`. The line about the whole value is left out when every part is a `!=`.
- A text longer than the row shows its end while it is typed (`…` in front) and its start once `Enter` keeps it; the searches of a view do the same.
- The prompt says what it takes while it is empty: ` / █ a name, or a label: app=web` (muted).

Pods, 120×36 (rows of empty space are drawn as one, here and below):

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 4 of 33 match ───────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE          NAME                                       READY STATUS                     RESTARTS        AGE   │
│▶demo               web-55f4595f4b-jwhqn                       1/1   Running                    3 (4h3m ago)    2d21h │
│ demo               web-55f4595f4b-zj4rx                       1/1   Running                    3 (4h3m ago)    2d21h │
│ lab                web-694d96cbdc-54k2b                       1/1   Running                    1 (4h3m ago)    17h   │
│ lab                web-694d96cbdc-87lkf                       1/1   Running                    1 (4h3m ago)    17h   │
│                                                                                                                      │
│ / app=web█                                                                                                           │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A -l app=web                                                                        kubectl parity
  type to filter   ⏎ keep filter   esc clear   ↑↓ move
```

Nodes, 80×24:

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Nodes · 1 of 1 match · 1/1 ready ───────────────────────────────────────────╮
│ NAME               STATUS ROLES         AGE VERSION INTERNAL-IP EXTERNAL-IP  │
│▶k8rs-control-plane Ready  control-plane 12d v1.37.0 172.18.0.3  <none>       │
│ → OS-IMAGE, KERNEL-VERSION, CONTAINER-RUNTIME: Enter, or ≥ 137 columns       │
│                                                                              │
│ / kubernetes.io/os=linux█                                                    │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get nodes -o wide -l kubernetes.io/os=linux           kubectl parity
  type to filter  ⏎ keep filter  esc clear  ↑↓ move
```

No pod has the label, and a text without a key, 80×24:

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 0 of 33 match ──────────────────────────────────────╮
│ NAMESPACE    NAME       READY STATUS                    RESTARTS        AGE  │
│                                                                              │
│                         No pod has the label app=we.                         │
│                    A label needs its whole value: app=web.                   │
│                                                                              │
│                             esc  clear the filter                            │
│                                                                              │
│ / app=we█                                                                    │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A -l app=we                                 kubectl parity
  type to filter  ⏎ keep filter  esc clear  ↑↓ move
```

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 0 of 33 match ──────────────────────────────────────╮
│ NAMESPACE    NAME       READY STATUS                    RESTARTS        AGE  │
│                                                                              │
│                          Write a label as key=value.                         │
│                                                                              │
│                             esc  clear the filter                            │
│                                                                              │
│ / =web█                                                                      │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A | grep -i '=web'                          kubectl parity
  type to filter  ⏎ keep filter  esc clear  ↑↓ move
```

### Sort (`b`)

**Drawn 2026-12-29 in an unattended run, not yet seen by the user.** `b` goes round on Pods: by restarts, newest first, by name again. The title names the order, and nothing for the name.

- By restarts: the most first, then the latest restart, then namespace and name. Newest first: by creation time, a pod without one last, then namespace and name.
- `b` does nothing while the table has no row (user, 2026-12-29).
- `b` goes to the first row. After that the selected pod stays selected, wherever an update moves it.
- The order stays when the tab, the namespace or the filter changes; a context switch takes it back to the name.
- A title too long for the table is cut with `…` before `/ filter · n namespace`.
- The `$` line sorts by the same field, but **kubectl sorts the other way round**: fewest restarts first, oldest first. It has no option for the reverse. Pods that are equal come in no fixed order there.
- **By restarts kubectl counts the first container only**, and no init container; k8rs sorts by the number in RESTARTS. So `lab/init-crash` (817 restarts of its init container) stands among the pods with 0 in kubectl (checked on `kind-k8rs`, 2026-12-29).
- A pod without `containerStatuses`, such as `shop/worker`, which waits for a node, is no error in kubectl (exit code 0): it comes first, before the pods with 0, also when it is the only one in the list.
- At 80 columns the command by restarts fills the `$` line, so the filter after it is cut off.

By restarts, 120×36 (the rows below are left out here) and 80×24:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 33 · by restarts ────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE          NAME                                       READY STATUS                     RESTARTS         AGE  ▲
│▶demo               api                                        0/1   CrashLoopBackOff           1644 (2m21s ago) 12d  █
│ lab                unhealthy                                  0/1   CrashLoopBackOff           1408 (52s ago)   4d17h█
│ lab                killed                                     0/1   CrashLoopBackOff           869 (3m42s ago)  4d17h█
│ lab                clean-exit                                 0/1   CrashLoopBackOff           867 (4m13s ago)  4d17h█
│ lab                stopped                                    0/1   Error                      867 (5m25s ago)  4d17h█
│ lab                oom                                        0/1   CrashLoopBackOff           865 (3m52s ago)  4d17h█
│ lab                init-crash                                 0/1   Init:CrashLoopBackOff      817 (2m30s ago)  4d17h█
│ lab                crash                                      0/1   CrashLoopBackOff           285 (4m12s ago)  2d16h█
│ local-path-storage local-path-provisioner-75f7fc7dc5-nhzbc    1/1   Running                    15 (4h29m ago)   12d  █
│ kube-system        coredns-559f6c778d-5rd7p                   1/1   Running                    11 (4h29m ago)   12d  █
│ kube-system        coredns-559f6c778d-m6j58                   1/1   Running                    11 (4h29m ago)   12d  █
│ kube-system        kindnet-447qh                              1/1   Running                    11 (4h29m ago)   12d  █
│ kube-system        kube-controller-manager-k8rs-control-plane 1/1   Running                    11 (4h29m ago)   12d  ║
│ kube-system        kube-proxy-svrhq                           1/1   Running                    11 (4h29m ago)   12d  ║
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A --sort-by='.status.containerStatuses[0].restartCount'                             kubectl parity
  l logs   d describe   y YAML   ⏎ detail   / filter   n namespace   j/k move   b sort   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 33 · by restarts ───────────────────────────────────╮
│ NAMESPACE    NAME       READY STATUS                   RESTARTS         AGE  ▲
│▶demo         api        0/1   CrashLoopBackOff         1644 (2m21s ago) 12d  █
│ lab          unhealthy  0/1   CrashLoopBackOff         1408 (52s ago)   4d17h█
│ lab          killed     0/1   CrashLoopBackOff         869 (3m42s ago)  4d17h█
│ lab          clean-exit 0/1   CrashLoopBackOff         867 (4m13s ago)  4d17h█
│ lab          stopped    0/1   Error                    867 (5m25s ago)  4d17h█
│ lab          oom        0/1   CrashLoopBackOff         865 (3m52s ago)  4d17h║
│ lab          init-crash 0/1   Init:CrashLoopBackOff    817 (2m30s ago)  4d17h║
│ lab          crash      0/1   CrashLoopBackOff         285 (4m12s ago)  2d16h║
│ local-path-… local-pat… 1/1   Running                  15 (4h29m ago)   12d  ║
│ kube-system  coredns-5… 1/1   Running                  11 (4h29m ago)   12d  ║
│ kube-system  coredns-5… 1/1   Running                  11 (4h29m ago)   12d  ║
│ kube-system  kindnet-4… 1/1   Running                  11 (4h29m ago)   12d  ║
│ kube-system  kube-cont… 1/1   Running                  11 (4h29m ago)   12d  ║
│ kube-system  kube-prox… 1/1   Running                  11 (4h29m ago)   12d  ║
│ kube-system  kube-sche… 1/1   Running                  11 (4h29m ago)   2d16h▼
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A --sort-by='.status.containerStatuses[0].restartCount'
  l logs  d describe  y YAML  ⏎ detail  / filter  n namespace  ? help  q quit
```

Newest first, the same two sizes:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 33 · newest first ───────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE          NAME                                       READY STATUS                     RESTARTS         AGE  ▲
│▶lab                web-694d96cbdc-54k2b                       1/1   Running                    1 (4h29m ago)    17h  █
│ lab                web-694d96cbdc-87lkf                       1/1   Running                    1 (4h29m ago)    17h  █
│ kube-system        etcd-k8rs-control-plane                    1/1   Running                    1 (4h29m ago)    17h  █
│ kube-system        kube-apiserver-k8rs-control-plane          1/1   Running                    1 (4h29m ago)    17h  █
│ kube-system        kube-scheduler-k8rs-control-plane          1/1   Running                    11 (4h29m ago)   2d16h█
│ lab                crash                                      0/1   CrashLoopBackOff           285 (4m13s ago)  2d16h█
│ lab                db-0                                       1/1   Running                    3 (4h29m ago)    2d20h█
│ lab                bad-volume                                 0/1   ContainerCreating          0                2d21h█
│ demo               web-55f4595f4b-zj4rx                       1/1   Running                    3 (4h29m ago)    2d22h█
│ demo               web-55f4595f4b-jwhqn                       1/1   Running                    3 (4h29m ago)    2d22h█
│ lab                with-volume                                1/1   Running                    5 (4h29m ago)    4d17h█
│ lab                broken-job-svvrd                           0/1   Error                      0                4d17h█
│ lab                bad-config                                 0/1   CreateContainerConfigError 0                4d17h║
│ lab                bad-image                                  0/1   ImagePullBackOff           0                4d17h║
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A --sort-by=.metadata.creationTimestamp                                             kubectl parity
  l logs   d describe   y YAML   ⏎ detail   / filter   n namespace   j/k move   b sort   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 33 · newest first ──────────────────────────────────╮
│ NAMESPACE    NAME       READY STATUS                   RESTARTS         AGE  ▲
│▶lab          web-694d9… 1/1   Running                  1 (4h29m ago)    17h  █
│ lab          web-694d9… 1/1   Running                  1 (4h29m ago)    17h  █
│ kube-system  etcd-k8rs… 1/1   Running                  1 (4h29m ago)    17h  █
│ kube-system  kube-apis… 1/1   Running                  1 (4h29m ago)    17h  █
│ kube-system  kube-sche… 1/1   Running                  11 (4h29m ago)   2d16h█
│ lab          crash      0/1   CrashLoopBackOff         285 (4m13s ago)  2d16h║
│ lab          db-0       1/1   Running                  3 (4h29m ago)    2d20h║
│ lab          bad-volume 0/1   ContainerCreating        0                2d21h║
│ demo         web-55f45… 1/1   Running                  3 (4h29m ago)    2d22h║
│ demo         web-55f45… 1/1   Running                  3 (4h29m ago)    2d22h║
│ lab          with-volu… 1/1   Running                  5 (4h29m ago)    4d17h║
│ lab          broken-jo… 0/1   Error                    0                4d17h║
│ lab          bad-config 0/1   CreateContainerConfigErr 0                4d17h║
│ lab          bad-image  0/1   ImagePullBackOff         0                4d17h║
│ lab          bad-name   0/1   InvalidImageName         0                4d17h▼
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A --sort-by=.metadata.creationTimestamp     kubectl parity
  l logs  d describe  y YAML  ⏎ detail  / filter  n namespace  ? help  q quit
```

### The pods of an object (`P`)

**Drawn 2026-12-29 in an unattended run, not yet seen by the user.** `P` on a Deployment, StatefulSet, DaemonSet, Job or Service in Resources opens the Pods tab with the pods its selector matches, in the namespace of the object, whatever namespace is picked.

- Every key of Pods works on the highlighted pod, the write keys too. Only `n` does nothing. The sort (`b`) applies.
- `/` has a text of its own here. The filter and the namespace of Pods are not touched and are back afterwards.
- `Esc` clears the `/` text first, then goes back to the same kind, filter and row of Resources. If the object is gone, the nearest row is selected.
- `1`–`6`, `Tab`, `Shift+Tab` and a context switch end it too. `3` shows all pods, although the tab is already Pods.
- By labels, as `kubectl get pods -l`: pods of another workload with the same labels are in the list, and the title says whose labels they are. Finished pods are listed, so there can be more than the `Pods` number of a Service, which leaves them out.
- A `/` text with a `=` joins the selector in one `-l`, because kubectl reads only the last `-l`. `-l` stands before `--sort-by`.
- `P` is not offered without a selector, with an empty one, with more than 64 labels and values, with an operator k8rs does not know, for an `ExternalName` Service, and while the pod list cannot speak for the namespace (not read yet, refused, or of another namespace).
- The key line and the top border say `esc back` where Pods says `n namespace`, and `esc clear` while there is a `/` text. In Resources `P pods` is the last hint and the first to go.
- The columns are as wide as the pods of the object need, not all pods.

The pods of `lab/web`, captured on `kind-k8rs`, 80×24 and 120×36 (empty rows left out):

```text
 ⬢ k8rs │ v1.37.0  ns lab                   kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · of Deployment lab/web · 2 ───────────────────────────────────────────╮
│ NAMESPACE NAME                 READY STATUS  RESTARTS      AGE               │
│▶lab       web-694d96cbdc-54k2b 1/1   Running 1 (4h44m ago) 17h               │
│ lab       web-694d96cbdc-87lkf 1/1   Running 1 (4h44m ago) 17h               │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n lab -l app=web                            kubectl parity
  l logs  d describe  y YAML  ⏎ detail  / filter  esc back  ? help  q quit
```

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0  ns lab               kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · of Deployment lab/web · 2 ───────────────────────────────────────────────────────────── / filter · esc back ─╮
│ NAMESPACE NAME                 READY STATUS  RESTARTS      AGE                                                       │
│▶lab       web-694d96cbdc-54k2b 1/1   Running 1 (4h44m ago) 17h                                                       │
│ lab       web-694d96cbdc-87lkf 1/1   Running 1 (4h44m ago) 17h                                                       │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n lab -l app=web                                                                    kubectl parity
  l logs   d describe   y YAML   ⏎ detail   / filter   esc back   j/k move   b sort   ? help   q quit
```

The help over them, 80×24:

```text
 ⬢ k8rs │ v1.37.0  ns lab                   kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · of Deployment lab/web · 2 ───────────────────────────────────────────╮
│ NAMESPACE NAME                 READY STATUS  RESTARTS      AGE               │
│▶lab       w╭─ Keys ─────────────────────────────────────────────╮            │
│ lab       w│  Everywhere                                        │            │
│            │  1-6 · Tab         switch tab                      │            │
│            │  j k · ↑ ↓ · g G   move · first / last row         │            │
│            │  x · :             switch context · go to a kind   │            │
│            │  r · C · Y         try again · copy $ line · name  │            │
│            │  ? · q             help · quit                     │            │
│            │  On Pods                                           │            │
│            │  Enter             open detail                     │            │
│            │  Esc               clear filter / back             │            │
│            │  /                 filter by name or label         │            │
│            │  b                 sort by restarts or age         │            │
│            │  l                 logs of the selected pod        │            │
│            │  d · y             describe · YAML                 │            │
│            ╰────────────────────────────────────────────────────╯            │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n lab -l app=web                            kubectl parity
  ? close help  q quit
```

Without a pod the block says `No pod matches Deployment lab/web.` and `esc  go back`; while the pod list is out of date also `The pod list is out of date, so one may be missing.` The key line of Resources at 120 columns, on a Deployment:

```text
  ←/→ kind   ⇧←/→ group   j/k move   d describe   y YAML   / filter   n namespace   esc clear filter   ? help   q quit
```

### The pods of a node or a ServiceAccount (`P`)

**Drawn 2026-12-29 in an unattended run, not yet seen by the user.** The same view as above, with the same ways out, opened from a row of Nodes or of ServiceAccounts.

- A node: its pods in every namespace, whatever namespace is picked, or in the one k8rs may read. The title says which. A pod that no node has taken yet is on no node.
- A ServiceAccount: the pods of its namespace that run as it. Kubernetes writes `default` into a pod that names none; a static pod runs as none, so it is on no ServiceAccount.
- `Esc` goes back to the same node and keeps the `/` text of Nodes. If the node is gone, the nearest one is selected.
- `P` does nothing in the node popup, and while the pod list cannot speak for the namespace.
- `P pods` is the last hint of the key line, and the help names `P`, only where it works.
- A `/` text with a `=` becomes a `-l` next to the `--field-selector`.

Captured on `kind-k8rs`, 80×24 (empty rows and most pods left out):

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · on node k8rs-control-plane · all namespaces · 32 ────────────────────╮
│ NAMESPACE    NAME       READY STATUS                   RESTARTS         AGE  ▲
│▶demo         api        0/1   CrashLoopBackOff         1649 (2m23s ago) 12d  █
│ demo         web-55f45… 1/1   Running                  3 (4h55m ago)    2d22h█
│ kube-system  coredns-5… 1/1   Running                  11 (4h55m ago)   12d  ║
│ lab          bad-config 0/1   CreateContainerConfigErr 0                4d18h▼
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A --field-selector spec.nodeName=k8rs-control-plane
  l logs  d describe  y YAML  ⏎ detail  / filter  esc back  ? help  q quit
```

```text
 ⬢ k8rs │ v1.37.0  ns lab                   kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · run as ServiceAccount lab/limited · 0 ───────────────────────────────╮
│ NAMESPACE NAME READY STATUS RESTARTS AGE                                     │
│                                                                              │
│                      No pod runs as this ServiceAccount.                     │
│                                                                              │
│                                 esc  go back                                 │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n lab --field-selector spec.serviceAccountName=limited
  l logs  d describe  y YAML  ⏎ detail  / filter  esc back  ? help  q quit
```

A node without a pod says `No pod runs on this node.`, or `No pod of namespace lab runs on this node.` when k8rs may read only that namespace.

## Problems (tab 4)

Everything the rules flag, and nothing healthy, in one list. The rules are the ones in `src/rules.rs`; this file fixes only how they look. A row is `× namespace/pod[/container]  STATUS · one-line why`:
- `×` is an error, `◷` a warning (waiting or stuck). Rows are sorted errors first, then warnings, then namespace/name.
- `/container` is shown for init containers and for pods with more than one container.
- STATUS is the word kubectl shows. The sentence after `·` is plain language and is cut with `…` when the row is too long; the popup has the whole text. A message of the server is kept up to 400 characters; a longer one ends in `…` in the popup too.
- A row of an init container that keeps the app from starting has kubectl's `Init:` status (`Init:CrashLoopBackOff`, `Init:Error`, `Init:0/2`) and says so: `init container setup crashed (exit code 1); the app has not started`, or `init container setup: the command was not found (exit code 127); the app has not started`. An image or a ConfigMap that is missing keeps its own sentence. The pod's popup leaves out the `setup: ` before such a sentence, because the name is in it. A sidecar that crashes after the app started reads like any other container.
- The title counts findings. The list is always cluster-wide: `n` (namespace) and `/` (filter) are not offered here, and are left out of the key hints.
- The `$` line follows the selected row: the first command of its finding (`kubectl logs … --previous`, `kubectl describe pod …`), or `kubectl get pods -A` when the list is empty.
- A waiting reason the rules have no sentence for (for example `CreateContainerError`) reads `it cannot start (<reason>); kubelet says: <message>`. The message is the kubelet's own text, cut with `…` like any other. Only `ContainerCreating` and `PodInitializing` are left out for the first 10 minutes: those are normal starting up, not a problem. Example row (not in the sample data below):
  `× lab/broken  CreateContainerError · it cannot start (CreateContainerError); kubelet says: failed to create c…`
- The pods of a Job that ended have no rows: a failed Job has its own, and one that succeeded got over its failed tries. A pod that does not go away when it is deleted keeps its row. The Overview still counts a failed try under Failing, because its phase is `Failed`, as it does with an evicted pod. A container that ended with 0 is a problem only where it is started again (`restartPolicy: Always`, of the container when it has one of its own, else of the pod).
- A container whose program could not be run (`StartError`, `ContainerCannotRun`) reads `it could not be started; kubelet says: <message>`, and its command is `kubectl describe pod`: it never ran, so it has no log. Of runc's message only what follows `unable to start container process: ` is shown, so that the cause fits the popup at 80×24. The popup of the pod gives the same command, and describe leaves out `ran …` in "last run".
- In a kubelet message and a probe failure, what follows the `?` of an `http://` or `https://` address, or of the path in `HTTP lifecycle hook (<path>)`, is always replaced by `…`, in the row and the popup: a token can be written there (user, 2026-12-24). The same holds for a `?` written `%3F` in such an address, and for a redirect address after `Location header` or `parse`. Example: `Readiness probe failed: Get "http://10.244.0.25:81/health?…": dial tcp …`. A command the message repeats is replaced by `…` as a whole, the program name included, because a password can be written there: between the brackets of `Exec lifecycle hook ([…])`, and in `command '…' exited with`, `command timed out: "…"`, `command "…" timed out`, `exec: "…"`, the path after it in `exec: "…": stat …: no such file or directory`, and crun's ``executable file `…` not found``. One with no visible end is hidden to the end of the message. Example: `exec: "…": executable file not found in $PATH`. The user and password of an address, whatever its scheme, are replaced the same way: `https://…@nas.example/share`. Where a `?` before the `@` makes it unclear where the password ends, the host is hidden too (`https://…`). So is an address that ends inside its password. What Go repeats of a badly written one is hidden too (`invalid port "…"`). Windows repeats the command and environment of a container that did not start after `extra info: {`; that is hidden to the end of the message. The server's own message in an error screen, a write dialog, the status line and the audit log follows all of these rules, a webhook's denial included. There is no `v` here; the YAML view shows the command with `v`.
- When a pod failed for a reason of its own, such as `DeadlineExceeded`, the row of its container has the pod's message: `it was stopped (exit code 137): Pod was active on the node longer than the specified deadline`, or after what the container did by itself or before the others ended: `it crashed (exit code 1); Pod was …`. Not for an evicted pod or one of a node that shut down.
- A probe failure reads `startup probe failing (5x); <message>`, with the kind the message starts with. When more than one kind failed, all are named (`liveness/readiness`), because the count is that of all.
  A pod that is Ready again has the row only when its probe failed at least 3 times in the last hour, in the past: `readiness probe failed 8x · ready now; <message>`. A slow start is left out: startup failures, and readiness failures that all came within 5 minutes after the container started. Liveness failures always count, because each can stop the container.
- Node findings (not ready, pressure) and probe failures from events use the same row, with `Node` or the pod name. The sample below has none of them: probe failures arrive with the events box, and `lab/unhealthy` joins the list then.
- A pod that has not started because a volume is missing is an error row, from its events `FailedMount`, `FailedMapVolume` and `FailedAttachVolume`. STATUS is the event's reason, as `kubectl describe` shows it. It replaces the pod's other findings from the rules, and goes away when the pod starts. A pod that runs has no such row, although the kubelet goes on to report a Secret that was deleted under it. A failure the kubelet has not repeated for 10 minutes is taken as solved; Multi-Attach is reported once and stays. The pod's describe view says the same in "What it means". The cause comes before the node, so that a narrow screen cuts the node first:
  `× lab/bad-volume  FailedMount · the volume settings cannot be mounted: the Secret no-such-secret does not exist (node k8rs-control-plane)`
  `× lab/db-0  FailedAttachVolume · the volume pvc-1a2b is still attached to another node; node worker-2 waits for it: Volume is already used by pod(s) db-1`
  `× lab/db-0  FailedAttachVolume · the volume pvc-1a2b cannot be attached: <message> (node worker-2)`
  For a claim, Kubernetes names the PersistentVolume and not the claim. A message that names no volume reads `a volume cannot be mounted: <message> (node …)`.
- A pod that is still starting after 10 minutes, without such an event, is a warning row. STATUS is `ContainerCreating` or `PodInitializing`:
  `◷ lab/slow  ContainerCreating · it has been starting for over 10 minutes; its volumes or its network are not ready yet`
  When these are ready (condition `PodReadyToStartContainers`) the end reads `; its image may still be downloading`; when Kubernetes does not say, or a sidecar has not started, there is no such end.
- A pod that failed without a container to blame, most often because the node rejected it (`OutOfcpu`, `OutOfmemory`, `NodeAffinity`, `UnexpectedAdmissionError`), is an error row. STATUS is the pod's own reason, the sentence is the server's message; without one it reads `the pod failed; Kubernetes gives no message`. The pod's popup and describe view say the same in "What it means". An evicted pod has no such row: Analysis tells of them, from five in a namespace on. Neither has a pod that the kubelet stopped because its node shut down (reason `Terminated`): it stays behind after its replacement runs.
  `× lab/greedy  OutOfcpu · Pod was rejected: Node didn't have enough resource: cpu, requested: 1000000, used: 950, capacity: 12000`
  A failed pod of a Deployment (or of a ReplicaSet alone) has no row once a pod of the same Deployment runs that was created when it failed or later, also one of a newer version. A pod without a controller keeps its row until it is deleted.
- A failed Job (a `Failed=True` condition) is an error row `× lab/broken-job  BackoffLimitExceeded · the Job failed and will not run again; <condition message>`. STATUS is the condition's own reason. Its pods get no row of their own, and Jobs never reach the Overview.
- A workload whose pods the API server refuses (a missing service account, a quota, a policy) has no pod, so its controller's event is the row (added 2026-12-31, decision 030):
  `× lab/web-85c8d9dcb6  FailedCreate · the ReplicaSet cannot create its pods: error looking up service account lab/nobody: serviceaccount "nobody" not found`
  What Kubernetes puts before a message once many are alike, `(combined from similar events): `, is left out, here and in the rows of a probe or a volume. So is `pods "…" is forbidden: ` before the cause: a narrow row would end there, and no such pod exists.
  Also for a StatefulSet, DaemonSet, Job and ReplicationController. The name is that of the ReplicaSet, for `kubectl describe replicaset`. The row goes when a pod of it (or of a corrected version of its Deployment) was made since, when the Job ended, or 20 minutes after the last event; so it stays that long for one that was deleted, scaled to 0 or rolled back. Like a Job it never reaches the Overview, and its popup has no Container and no Where.
- An HPA whose `ScalingActive` condition is `False` is a warning row `◷ lab/web  FailedGetResourceMetric · metrics not available, the HPA does nothing: <condition message>`. STATUS is the condition's own reason. A reason that starts `FailedGet` and ends `Metric` reads "metrics not available, the HPA does nothing: "; any other reason (for example `InvalidSelector`) reads "the HPA is not scaling: ". `ScalingDisabled` (the target is scaled to 0) is not a problem and has no row. `AbleToScale` being `False` is the same kind of row (approved 2026-12-24 by the user): `FailedGetScale` (for example a deleted target) reads "the HPA cannot read its target, so it does nothing: ", `FailedUpdateScale` reads "the HPA cannot change its target's pod count: ", any other reason "the HPA is not scaling: ". An HPA has one row: `AbleToScale` wins, because Kubernetes leaves the old `ScalingActive` in place when it cannot read the target. The popup has no Container and no Where; its command is `kubectl describe hpa web -n lab`. HPAs never reach the Overview.
- Sample data: kind with `seed` + `seed-extra` (13 findings: the 10 `lab` problem pods other than `unhealthy` and `bad-volume`, `broken-job`, `demo/api` and `shop/worker`).

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 13 · 11 errors · 2 warnings ─────────────────────────────────────────────────────────────────────────────╮
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart      │
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-config does not exist                      │
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could not be pulled                             │
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is not valid                                 │
│ × lab/broken-job       BackoffLimitExceeded · the Job failed and will not run again; Job has reached the specified b…│
│ × lab/clean-exit       CrashLoopBackOff · it ended without an error (exit code 0) and is started again               │
│ × lab/crash            CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart      │
│ × lab/init-crash/init  Init:CrashLoopBackOff · init container init crashed (exit code 1); the app has not started    │
│ × lab/killed           CrashLoopBackOff · it was killed (exit code 137); the code does not say by whom               │
│ × lab/oom              OOMKilled · it used more memory than its limit (32Mi) and was stopped                         │
│ × lab/stopped          CrashLoopBackOff · it was stopped (exit code 143)                                             │
│ ◷ lab/stuck            Terminating · still shutting down after its grace period; finalizer k8rs.test/hold holds it   │
│ ◷ shop/worker          Pending · no node can accept it: Insufficient cpu                                             │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                                                                   kubectl parity
  1-4 tabs   j/k move   ⏎ detail   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 13 ──────────────────────────────────────────────────────────────╮
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernet…│
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-co…│
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could n…│
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is n…│
│ × lab/broken-job       BackoffLimitExceeded · the Job failed and will not ru…│
│ × lab/clean-exit       CrashLoopBackOff · it ended without an error (exit co…│
│ × lab/crash            CrashLoopBackOff · it crashed (exit code 1); Kubernet…│
│ × lab/init-crash/init  Init:CrashLoopBackOff · init container init crashed (…│
│ × lab/killed           CrashLoopBackOff · it was killed (exit code 137); the…│
│ × lab/oom              OOMKilled · it used more memory than its limit (32Mi)…│
│ × lab/stopped          CrashLoopBackOff · it was stopped (exit code 143)     │
│ ◷ lab/stuck            Terminating · still shutting down after its grace per…│
│ ◷ shop/worker          Pending · no node can accept it: Insufficient cpu     │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                           kubectl parity
  1-4 tabs  j/k move  ⏎ detail  ? help  q quit
```

### Problem detail popup

`Enter` opens the full explanation: severity and status, what it means, the container that failed, where it runs, and the commands to learn more (every command comes from the finding). The popup covers the table's width because the rows are long. A Job finding has no Container or Where section: Status, What it means and the commands (`kubectl describe job <job> -n <ns>`, `kubectl logs job/<job> -n <ns>`). The sample is `lab/oom`. At 80 columns the "Where" line is dropped. The first row of the table stays visible above the popup; where the notes leave too little room for both, the popup covers that row and the notes, but never the first row of the body (2026-12-31).

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 13 · 11 errors · 2 warnings ─────────────────────────────────────────────────────────────────────────────╮
│ × demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart      │
│╭─ Problem · lab/oom ────────────────────────────────────────────────────────────────────────────────────────────────╮│
││                                                                                                                    ││
││  Status      × error · OOMKilled                                                                                   ││
││                                                                                                                    ││
││  What it means                                                                                                     ││
││    The container used more memory than its limit (32Mi) and Kubernetes                                             ││
││    stopped it. The limit is set in resources.limits.memory.                                                        ││
││                                                                                                                    ││
││  Container   oom   busybox:1.36.1                                                                                  ││
││    restarts 3   last run Terminated · OOMKilled · exit code 137                                                    ││
││                                                                                                                    ││
││  Where       node k8rs-control-plane   pod IP 10.244.0.12                                                          ││
││                                                                                                                    ││
││  Next step to learn                                                                                                ││
││    $ kubectl logs oom -n lab --previous                                                                            ││
││    shows the output of the run that was stopped                                                                    ││
││                                                                                                                    ││
│╰──────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯│
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs oom -n lab --previous                                                                    kubectl parity
  esc close   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 13 ──────────────────────────────────────────────────────────────╮
│╭─ Problem · lab/oom ────────────────────────────────────────────────────────╮│
││                                                                            ││
││  Status     × error · OOMKilled                                            ││
││                                                                            ││
││  What it means                                                             ││
││    It used more memory than its limit (32Mi) and was stopped.              ││
││    The limit is set in resources.limits.memory.                            ││
││                                                                            ││
││  Container  oom   busybox:1.36.1                                           ││
││    restarts 3   last run Terminated · OOMKilled · exit code 137            ││
││                                                                            ││
││  Next step to learn                                                        ││
││    $ kubectl logs oom -n lab --previous                                    ││
││    shows the output of the run that was stopped                            ││
│╰──────────────────────────────────────────────────────────────── esc close ─╯│
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs oom -n lab --previous                            kubectl parity
  esc close  ? help  q quit
```

### Problems states

- **Loading:** the block says what is being read. It is not the empty state: nothing is claimed until the first pods list has arrived.
- **Empty:** shown only after pods (and nodes) have loaded and nothing is flagged: `✓ Nothing needs attention · N pods running`.
- **Events denied (403):** (both watches of events are, and it is said once) one `Note` line at the top of the block that names the missing permission (user, 2026-12-24); pod and node findings still show, and what only events tell (probe failures, why a volume is missing) is absent: `some problems`, so that the line fits 80 columns. No retry loop.
- **Nodes denied (403):** the first `Note` line, `Nodes are denied (403: list + watch), so node problems are not shown.` (added 2026-12-31).
- **Jobs denied (403):** a second `Note` line, `Jobs are denied (403: list + watch), so failed Jobs are not shown.`; other findings still show. No retry loop.
- **Jobs unreadable (any other failure):** `Jobs could not be read (<reason>), so failed Jobs may be missing.` It goes away with the next full list, not with a change to one object. With events denied too, each source has its own Note line.
- **HorizontalPodAutoscalers denied (403):** a `Note` line, `HPAs are denied (403: list + watch), so stuck HPAs are not shown.` (the short name, so it fits 80 columns; user, 2026-12-24); other findings still show. No retry loop.
- **HorizontalPodAutoscalers unreadable (any other failure):** `HPAs could not be read (<reason>), so stuck HPAs may be missing.` It goes away with the next full list, not with a change to one object. Each source has its own Note line.
- **Events unreadable (any other failure):** the same `Note` line, `Events could not be read (<reason>), so some problems may be missing.` It goes away with the next full list, not with a change to one object.

Loading, 120×36 and 80×24:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                     kind-k8rs   ◌ loading
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems ───────────────────────────────────────────────────────────────────────────────────────────────────────────╮
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                               Reading pods and nodes…                                                │
│                                                                                                                      │
│                           Nothing is wrong until this finishes; the list is not empty yet.                           │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                                                                   kubectl parity
  1-4 tabs   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                         kind-k8rs   ◌ loading
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems ───────────────────────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                           Reading pods and nodes…                            │
│                                                                              │
│       Nothing is wrong until this finishes; the list is not empty yet.       │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                           kubectl parity
  1-4 tabs   ? help   q quit
```

Empty:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 0 ───────────────────────────────────────────────────────────────────────────────────────────────────────╮
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                     ✓ Nothing needs attention · 14 pods running                                      │
│                                                                                                                      │
│                           Pods and nodes were checked; none is failing, waiting or stuck.                            │
│                                              3 Pods lists all of them.                                               │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                                                                   kubectl parity
  1-4 tabs   j/k move   ⏎ detail   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 0 ───────────────────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                 ✓ Nothing needs attention · 14 pods running                  │
│                                                                              │
│       Pods and nodes were checked; none is failing, waiting or stuck.        │
│                          3 Pods lists all of them.                           │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                           kubectl parity
  1-4 tabs  j/k move  ⏎ detail  ? help  q quit
```

Events denied (403):

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 13 · 11 errors · 2 warnings ─────────────────────────────────────────────────────────────────────────────╮
│ Note  Events are denied (403: list + watch), so some problems are not shown.                                         │
│                                                                                                                      │
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart      │
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-config does not exist                      │
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could not be pulled                             │
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is not valid                                 │
│ × lab/broken-job       BackoffLimitExceeded · the Job failed and will not run again; Job has reached the specified b…│
│ × lab/clean-exit       CrashLoopBackOff · it ended without an error (exit code 0) and is started again               │
│ × lab/crash            CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart      │
│ × lab/init-crash/init  Init:CrashLoopBackOff · init container init crashed (exit code 1); the app has not started    │
│ × lab/killed           CrashLoopBackOff · it was killed (exit code 137); the code does not say by whom               │
│ × lab/oom              OOMKilled · it used more memory than its limit (32Mi) and was stopped                         │
│ × lab/stopped          CrashLoopBackOff · it was stopped (exit code 143)                                             │
│ ◷ lab/stuck            Terminating · still shutting down after its grace period; finalizer k8rs.test/hold holds it   │
│ ◷ shop/worker          Pending · no node can accept it: Insufficient cpu                                             │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                                                                   kubectl parity
  1-4 tabs   j/k move   ⏎ detail   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 13 ──────────────────────────────────────────────────────────────╮
│ Note  Events are denied (403: list + watch), so some problems are not shown. │
│                                                                              │
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernet…│
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-co…│
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could n…│
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is n…│
│ × lab/broken-job       BackoffLimitExceeded · the Job failed and will not ru…│
│ × lab/clean-exit       CrashLoopBackOff · it ended without an error (exit co…│
│ × lab/crash            CrashLoopBackOff · it crashed (exit code 1); Kubernet…│
│ × lab/init-crash/init  Init:CrashLoopBackOff · init container init crashed (…│
│ × lab/killed           CrashLoopBackOff · it was killed (exit code 137); the…│
│ × lab/oom              OOMKilled · it used more memory than its limit (32Mi)…│
│ × lab/stopped          CrashLoopBackOff · it was stopped (exit code 143)     │
│ ◷ lab/stuck            Terminating · still shutting down after its grace per…│
│ ◷ shop/worker          Pending · no node can accept it: Insufficient cpu     │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                           kubectl parity
  1-4 tabs  j/k move  ⏎ detail  ? help  q quit
```

## Help popup (`?`)

The popup groups the keys by where they work: **Everywhere** first, then one group named after the screen underneath (`On Pods`, `On Problems`, `On Resources`, `In a log view`, …). It lists only keys that work there, so it is short enough for 80×24 without scrolling. With more than 9 own keys `/` and `n` share a row, then in Resources `← →` and `Shift+← →`, then on Pods `l` and `d · y`. With the popup open the key line shows `? close help   q quit`. At 80×24 the blank lines and the closing note are left out; at 120×36 they are kept. Like a dialog it may cover the notice above the body, such as `Login needed`, so that no key is cut. The write keys and the closing lines of each mode are in "Write dialogs".

A key that cannot work on the screen underneath is left out, from **Everywhere** too: Overview has no `j k`, and a view, popup or picker has no `1-6`, `x`, `:` or `r` there, but a row of its own for `C · Y` (`copy $ line · name`) before `? · q`; so has a dialog, unless it has an input or its write runs. On the tabs `C` and `Y` share the row of `r`. `Y` is left out where no object is selected or its name is not one that `Y` copies (`r · C`, `try again · copy $ line`); `:` is also left out before the first load. A table without rows names no key that needs a row (`j k`, `Enter`, `l`, `d · y`), and before the first load or while disconnected there is no own group. The groups:

| Underneath | Own keys |
|---|---|
| Overview | no own group |
| `On Nodes` | `Enter` open detail · `Esc` close popup / clear filter · `/` · `d · y` describe · YAML · `P` pods of this object, where it works; with a filter that hides every node only `Esc` and `/` |
| `On Problems` | `Enter` open detail · `Esc` close popup · `d · y` describe · YAML, on a pod or a node · `l`, on a pod |
| `On Pods` | `Enter` · `Esc` · `/` · `n` · `b` sort by restarts or age · `l` · `d · y`; only `Esc`, `/` and `n` without a row |
| `On Resources` | `← →` previous / next kind · `Shift+← →` previous / next group · `Enter` open describe, open YAML or open the full message · `Esc` clear filter · `/` · `n` (namespaced kinds) · `d · y`, or `y` alone, where the kind has them (`Enter`, `/`, `d` and `y` not while a failure stands in place of the table) · `P` pods of this object, where it works |
| `On Pods`, over the pods of an object | the keys of Pods without `n`; `Esc` clear filter / back |
| `On Analysis` | `← →` previous / next report, once there are two · `Enter` open the pods of the node (Drain safety) |
| `In a node's pods` | `Esc` back to the nodes |
| `In a log view` | `Esc` close view · `/` search, once there are lines · `n · N` next / previous match, with a search · `f` follow on / off · `p` previous run on / off · `T · S` time stamps · time window, or the one of them that works · `c` pick container · `r` try again, or resume the log; each only when it works now |
| `In a describe view` | `Esc` close view · `/` search, once there is text · `n · N` next / previous match, with a search |
| `In a YAML view` | `Esc` close view · `v` show / hide values, when something is hidden · `/` search, once there is text · `n · N` next / previous match, with a search |
| Any of these three, with a search | `Esc` clear search / close view: the first `Esc` only clears the search |
| `In a popup` | `Esc` close popup · `d · y` describe · YAML on a pod or a node; a pod also `l` |
| `In a picker` | `Enter` pick the highlighted name · `Esc` close popup; the context picker also `p` protect / unprotect · `A` add a kubeconfig file · `D` take the file off the list, on a row of an added file |

Shown over Pods, which has the most keys of the screens that exist today:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ──────────────────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE          NAME                                       READY STATUS           RESTARTS     AGE                │
│▶demo               api                                        0/1   CrashLoopBackOff 5 (2m ago)   5m                 │
│ demo               web-b695798d4-4jqz9                        1/1   Running          0            5m                 │
│ demo               web-b695798d╭─ Keys ─────────────────────────────────────────────╮0            5m                 │
│ kube-system        coredns-559f│                                                    │0            5m                 │
│ kube-system        coredns-559f│  Everywhere                                        │0            5m                 │
│ kube-system        etcd-k8rs-co│  1-6 · Tab         switch tab                      │0            5m                 │
│ kube-system        kindnet-wxdz│  j k · ↑ ↓ · g G   move · first / last row         │0            5m                 │
│ kube-system        kube-apiserv│  x · :             switch context · go to a kind   │0            5m                 │
│ kube-system        kube-control│  r · C · Y         try again · copy $ line · name  │0            5m                 │
│ kube-system        kube-proxy-l│  ? · q             help · quit                     │0            5m                 │
│ kube-system        kube-schedul│                                                    │0            5m                 │
│ local-path-storage local-path-p│  On Pods                                           │0            5m                 │
│ shop               migrate-rl95│  Enter             open detail                     │0            5m                 │
│ shop               worker      │  Esc               close popup / clear filter      │0            5m                 │
│                                │  /                 filter by name or label         │                                │
│                                │  n                 pick namespace, or all          │                                │
│                                │  b                 sort by restarts or age         │                                │
│                                │  l                 logs of the selected pod        │                                │
│                                │  d · y             describe · YAML                 │                                │
│                                │                                                    │                                │
│                                │  k8rs only reads. It never changes your cluster.   │                                │
│                                │  The $ line shows the same view as kubectl.        │                                │
│                                │                                                    │                                │
│                                ╰────────────────────────────────────────────────────╯                                │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                                                                   kubectl parity
  ? close help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ─────────────────────────────────────────────────╮
│ NAMESPACE  ╭─ Keys ─────────────────────────────────────────────╮STARTS   AGE│
│▶demo       │  Everywhere                                        │(2m ago) 5m │
│ demo       │  1-6 · Tab         switch tab                      │         5m │
│ demo       │  j k · ↑ ↓ · g G   move · first / last row         │         5m │
│ kube-system│  x · :             switch context · go to a kind   │         5m │
│ kube-system│  r · C · Y         try again · copy $ line · name  │         5m │
│ kube-system│  ? · q             help · quit                     │         5m │
│ kube-system│  On Pods                                           │         5m │
│ kube-system│  Enter             open detail                     │         5m │
│ kube-system│  Esc               close popup / clear filter      │         5m │
│ kube-system│  /                 filter by name or label         │         5m │
│ kube-system│  n                 pick namespace, or all          │         5m │
│ local-path-│  b                 sort by restarts or age         │         5m │
│ shop       │  l                 logs of the selected pod        │         5m │
│ shop       │  d · y             describe · YAML                 │         5m │
│            ╰────────────────────────────────────────────────────╯            │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                           kubectl parity
  ? close help   q quit
```

## Analysis (tab 5)

**Drawn 2026-12-25 in an unattended run, approved by the user the same day.** The choices behind it are listed under this box in `docs/todo.md`. Sample data is `kind-k8rs` with `seed` + `seed-extra` on 2026-12-25; certificate dates are examples, as on Overview.

Five reports about the whole cluster, one at a time, on a row of sub-tabs like the kinds of Resources: Drain safety, Capacity, Waste, Versions, Certificates. A report has its sub-tab only once its box has landed; the mockups show the final row.

### Rules

- **Watched, not fetched.** The reports read the pod and node stores that are always on, plus lists of their own: PodDisruptionBudgets, Services, PersistentVolumeClaims, Ingresses, CertificateSigningRequests and cert-manager Certificates. Those are watched while the Analysis tab is open and dropped when it is left or the context changes, so moving between reports is instant and a report never compares a fresh list with an old one. There is no "as of" time and no refresh key.
- **Scope.** Reports are cluster-wide, like Problems: `n` and `/` are not offered, and a namespace chosen on Pods changes nothing here. The lists have the scope of the pod store: when pods are denied cluster-wide and k8rs fell back to one namespace, Waste says `namespace shop` in its title and judges only that namespace.
- **Table and box.** One table per report; every row names its object, and the `$` line follows the selected row with the command that shows the same object. Under it is the row summary box of Resources, with the same heights: a mark, one sentence, and up to four facts when there is room.
- **Marks and order.** The marks of Resources (`✓` `◷` `×` `·`). Rows are sorted `×`, `◷`, `✓`, `·`, then by namespace and name.
- **Columns that do not fit** are hidden from the right and named on a `→` line, as in Resources. A WHY column takes the spare width and is cut with `…`; the box has the sentence.
- **Text from the API** goes through `strip_control` and `bounded`. No Secret is ever read.

| Report | Mark and sentence | `$` line |
|---|---|---|
| Drain safety, a node | `×` Not safe to drain now: 16 of its 31 pods block it. · `◷` Nothing blocks a drain, but no other node can take its pods. · `✓` Nothing blocks a drain. · `·` Cannot tell: budgets could not be checked. (budgets not readable, and nothing else blocks) · `·` Cannot tell: the pods or nodes are out of date. (their watch is failing, and nothing blocks) | `kubectl drain <node> --ignore-daemonsets --dry-run=client` |
| Drain safety, a pod of the node | in WHY: `blocked` no controller: nothing starts it again · `blocked` budget lab/web allows no eviction right now · `blocked` its emptyDir data would be lost · `can move` its controller starts a new one · `waits` no other node can take its new pod · `not known` budgets could not be checked · `stays` run by a DaemonSet: the drain leaves it · `stays` static pod: the node itself runs it · `removed` finished: the drain deletes it and its logs · `blocked` 2 budgets match it, so Kubernetes refuses to evict it: lab/a, lab/b (from 5 on: `more than 4 budgets match it, …`, with the first 4 names) | `kubectl describe pdb <budget> -n <ns>` when a budget blocks (up to 4 are named when more than one matches), or `kubectl get pdb -n <ns>` when one of those names was written out or cut for the screen (user, 2026-12-29; a hidden character is written out as `lab/good\u{200b}`), else `kubectl describe pod <pod> -n <ns>` |
| Capacity | `✓` Room left: 11050m CPU, 22.8Gi of memory and 82 pods. · `◷` Almost full: 94% of its CPU is requested. (from 90% of CPU, memory or pods; the fullest one is named: `CPU is requested`, `memory is requested`, `pod slots are taken`; from 100% on it starts with `Full:`) · `·` Cannot tell: the node reports no capacity. · `·` Cannot tell: the pods or nodes are out of date. (their watch is failing) | `kubectl describe node <node>` |
| Waste | `×` a claim whose disk is gone (`Lost`, as in Resources), an Ingress path to a Service that does not exist · `◷` a Service that matches no pod and an Ingress path to it (its workload may be scaled to 0 on purpose, which k8rs does not read; user, 2027-01-01), a claim that is not bound, a namespace with 5 or more evicted pods (`7 evicted pods are still listed`) | `kubectl describe service/pvc/ingress <name> -n <ns>`; evicted pods: `kubectl get pods -n <ns> --field-selector=status.phase=Failed` |
| Versions | `✓` Same version as the API server. · `✓` Same minor version as the API server, which is supported. · `✓` 1 minor version older than the API server, which is supported. · `×` 4 minor versions older than the API server, which is not supported. · `×` Newer than the API server, which is not supported. · `·` Cannot compare these versions. · `·` Cannot tell: the nodes are out of date. (their watch is failing) | `kubectl version && kubectl get nodes` |
| Certificates | CSR: `◷` Waiting for approval: … · `◷` Approved, but no certificate was issued yet. · `✓` Approved, and the certificate was issued. · `×` Denied. · `×` The signer could not issue the certificate. (`Approved,Failed`) · kubeconfig and cert-manager: `✓` `◷` `×` by the days left, with the limits of Overview; a cert-manager certificate that is not ready is `×`, and `·` when that is not known | `kubectl describe csr <name>`, or `kubectl get csr` when the name was cleaned or cut for the screen, because it could be the name of another request (user, 2026-12-29) · `kubectl config view --minify` · `kubectl describe certificate <name> -n <ns>` |

- **Drain safety.** The first table has one row per node. `Enter` opens the pods of that node, one row per pod; `Esc` goes back to the node. PODS is BLOCKED + CAN MOVE + FINISHED + STAY, except when no other node can take the pods: CAN MOVE is then 0, the pods that nothing blocks are `◷ waits`, and the title of the node's pods counts them as `6 wait`. Another node can take them when it is Ready and not cordoned (user, 2026-12-25). The report does not check whether the pods fit there: free CPU and memory, taints, affinity and volumes bound to a node are not looked at, so a tainted control-plane node counts too. A finished pod never blocks, but `kubectl drain` evicts it, and its logs go with it (tried on `kind-k8rs`). That includes a finished pod of a DaemonSet (read in kubectl v1.37.0, `daemonSetFilter`), but not a static one. A pod with more than one reason to block shows the budget first. `kubectl drain --dry-run=client` does not check budgets (tried on `kind-k8rs`: it "evicts" both `lab/web` pods, whose budget allows none), so this report can say `×` where that command passes. Kubernetes never evicts a pod that two or more budgets match, whatever they allow; WHY says that instead of `allows no eviction right now`.
- **Capacity** counts the pods and requests `kubectl describe node` counts, so finished pods are left out. The CPU limits are `n/a` when a container on the node has no CPU limit, the memory limits when one has no memory limit: kubectl adds up only the limits that are set, so its sum is lower than what the pods may use. The box has them as `12 CPU (100%) · 5Gi of memory (21%)`, or with one missing `5Gi of memory (21%) · CPU n/a: some containers have no limit`. Resources set on the pod itself and the runtime's overhead count, as in kubectl. Only the pod specs are read, as for kubectl's totals, so while a pod is being resized the scheduler may hold more than is shown. The budgets are not read, so their Note is not shown here. On a narrow terminal the two limit columns are hidden first, then a long node name is cut with `…`, so the figures stay.
- **Waste.** A Service is judged as in Resources: finished pods do not count, and a Service without a selector or of type ExternalName is skipped. Evicted pods are one row per namespace, KIND `Pods`, NAME `–`, and their box is titled `Pods · shop`. What to do, by row: a Service as drawn below · `Pending`: `The command below shows the events that say why. Remove the claim if nothing uses it.` · `Lost`: `The volume it was bound to was deleted. Remove the claim if nothing uses it.` · evicted: `kubectl describe pod says why each one was evicted. After that they can be deleted.` While the pods are out of date, a Service without a pod is `·`, `no pod matched it when the pods were last read`, with `Nothing yet: k8rs judges it once the pods can be read again.` Nodes are not read, so neither their Note nor their 403 is shown here. An Ingress has one row per backend that leads nowhere, with what is wrong before its host and path, so a long path is what gets cut: `Service api does not exist; shop.example/api sends traffic to it`, or `…; the default backend sends traffic to it` (user, 2026-12-25). The same path to the same Service is one row. A backend that is not a Service is skipped, and so is one with the port name `use-annotation`: there the AWS load balancer controller names an action from an annotation. What to do: `Point it at a Service that has pods, or remove it if nothing uses it.` When the Service exists and has no pod: `Nothing if scaled to 0. Else point it at a Service that has pods.` While the pods are out of date, a backend whose Service has no pod is `·`, `Service api matched no pod when the pods were last read; …`, with the same `Nothing yet` text; one whose Service does not exist stays `×`. While the Services cannot be read, the Ingresses have no rows and are not counted as checked.
- **Versions** compares minor versions, by the rule of <https://kubernetes.io/releases/version-skew-policy/#kubelet> (read 2026-12-25): a kubelet is never newer than the API server and at most 3 minor versions older, or 2 when the kubelet is below 1.25; then the Rule line says `a kubelet below 1.25 may be up to 2 minor versions older …`. COMPARED is `same`, `same minor` (only the patch or the vendor's suffix differs), `1 older`, `2 newer` or `–`; SUPPORTED is `yes`, `no`, or `–` when it cannot be told. A version that is not `v<major>.<minor>.<patch>`, or has another major version, is not compared. The API server's version, here, in the header and in Overview, is read when k8rs connects, each time Analysis is opened, and when a kubelet version is newer than it: at most 3 times for each such version, 30 seconds apart, until it is not newer any more. When a read fails, the last known version stays (user, 2026-12-25). Pods are not read, so neither their Note nor their 403 is shown here.
- **Certificates.** STATE is kubectl's CONDITION for a CSR and the days left for a certificate. For a signer other than `kubernetes.io/kube-apiserver-client` the sentence reads `Waiting for approval: <requester> asks <signer> for a certificate.` A requester with a character that is not seen is written out, here and under `Requester`, as in the approval dialog: `helpdesk\u{200b}` (**added 2026-12-30 in an unattended run, user to review**). The kubeconfig rows have no kubectl command that prints their dates; `kubectl config view --minify` shows which entries they come from, with the certificate data left out. `--raw` is never suggested, because it prints the private key. A kubeconfig certificate that cannot be read is `×`, `not readable`, `Could not be read: <reason>`. A dated one says `352 days left; it expires on 2027-12-13.`, or `expired` and `Expired on 2026-12-01.` A cert-manager certificate has its namespace in NAME (`shop/web-tls`). Not ready: `not ready`, `Not ready: cert-manager has no valid certificate for it right now.` Not known: `cert-manager has not said yet whether it is ready.`, or, ready without a date, `cert-manager says it is ready, but not until when.` When k8rs is limited to one namespace, the title says so: `Certificates · 3 · cert-manager in namespace shop` (user, 2026-12-25). The lines about kubeadm are fixed text and are left out when they do not fit under the rows. Without any row: `No certificate to show.` and `This kubeconfig names none.` Neither nodes nor pods are read, so neither their Note nor their 403 is shown here.

### Keys

`←` `→` go to the previous / next report and stop at the first and last. `j` `k` `g` `G` move in the table. While there is only one report, `←` `→` do nothing and the key line leaves them out. `Enter` opens the pods of a node, in Drain safety only; there `←` `→`, `1`–`6`, `x` and `r` do nothing, as in any view, and `Esc` goes back to the node. `r` checks a denied, failed or not-installed list again, and is in the key line only while a list that the open report reads is denied or failed, or any report list could not read one object.

### States

- **Loading.** Until every list a report needs has answered, its block says what is being read; it never says that nothing was found. Drain safety: `Reading nodes, pods and budgets…` and `No node is called safe until this finishes.`, with `kubectl get nodes,pdb,pods -A` on the `$` line. Capacity: `Reading nodes and pods…` and `Nothing is added up until this finishes.`, with `kubectl get nodes,pods -A`. Versions: `Reading nodes…` and `No version is compared until this finishes.` Certificates: `Reading certificates…` and `The list is not complete until this finishes.`, with `kubectl get csr`. Other reports that have their lists are shown.
- **Denied (403)** on one of the report lists: a `Note` line at the top of the reports that need it, and what depends on it is `–` or `·`, never `✓`. Nothing else changes and the header stays `● connected`. No retry on its own.
- **Failed** (any other error): the same `Note` line, `PDBs could not be read (<reason>), so budgets are not checked.` It goes away with the next full list, not with a change to one object. When one object could not be read, the header says `◌ data incomplete`, and `r` asks only for that list, beside its running watch; a list that is denied at the same time is asked again after that (user, 2026-12-25, decision 013). Pods or nodes that stop updating: `Pods could not be read (<reason>), so this may be out of date.` over the last known rows (`blocked`, `can move` and `waits` too), and no node is `✓` or `◷`. If they were never read, the block says `The pods could not be read.` and the reason.
- **Notes**, one per list: `PDBs …, so budgets are not checked.` · `Services …, so Services and Ingresses are not checked.` · `Claims …, so they are not checked.` · `Ingresses …, so they are not checked.` · `CSRs …, so requests are not shown.` · `cert-manager Certificates …` (each `are denied (403: list + watch)` or `could not be read (<reason>)`). With Services unreadable, no Ingress path is called dead.
- **cert-manager not installed** is the normal muted line `· cert-manager is not installed`, not a Note and not an error. A user who may not list its certificates gets a 403 whether it is installed or not (tried on `kind-k8rs`), so then the denied Note is shown instead.
- **Nodes denied, or pods denied outside one namespace:** Drain safety and Capacity show the Permission denied block in place of the table, because a node cannot be judged by a part of its pods. The block names the missing permission, says why the report needs it, and gives `kubectl auth can-i list pods --all-namespaces` (or `list nodes`), which is the `$` line too. Waste does so only when the pods it may read are denied too (`A Service is judged by the pods behind it, so this report needs the pods.`); limited to one namespace, its commands say `-n shop`. Versions needs only the nodes (`Each node says which version it runs, so this report needs the nodes.`). Certificates needs neither.
- **Unreachable and login expired** replace the body, as on every tab.

### Mockups

Drain safety, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 ‹Drain safety›  Capacity   Waste   Versions   Certificates
╭─ Drain safety · 1 node ──────────────────────────────────────────────────────────────────────────────────────────────╮
│   NODE               PODS BLOCKED CAN MOVE FINISHED STAY                                                             │
│▶× k8rs-control-plane 31   16      0        3        6                                                                │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────────────────────────────────────────────╮
│  × Not safe to drain now: 16 of its 31 pods block it.                                                                │
│                                                                                                                      │
│  Budgets       lab/web allows no eviction right now (2 pods)                                                         │
│  On their own  14 pods have no controller: demo/api, lab/bad-config, lab/bad-image, lab/bad-name and 10 more         │
│  Local data    none                                                                                                  │
│  Stay          2 from DaemonSets · 4 static; the drain removes 3 finished pods                                       │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl drain k8rs-control-plane --ignore-daemonsets --dry-run=client                                 kubectl parity
  ←/→ report   j/k move   ⏎ pods   ? help   q quit
```

Drain safety, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
 ‹Drain safety›  Capacity   Waste   Versions   Certificates
╭─ Drain safety · 1 node ──────────────────────────────────────────────────────╮
│   NODE               PODS BLOCKED CAN MOVE FINISHED STAY                     │
│▶× k8rs-control-plane 31   16      0        3        6                        │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────╮
│  × Not safe to drain now: 16 of its 31 pods block it.                        │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl drain k8rs-control-plane --ignore-daemonsets --dry-run=client
  ←/→ report  j/k move  ⏎ pods  ? help  q quit
```

The pods of a node (`Enter`), 120×36. The selected row is a pod that a budget holds:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 ‹Drain safety›  Capacity   Waste   Versions   Certificates
╭─ Drain safety · k8rs-control-plane · 16 blocked · 6 wait · 3 finished · 6 stay ──────────────────────────────────────╮
│   NAMESPACE          NAME                                       DRAIN   WHY                                          ▲
│ × demo               api                                        blocked no controller: nothing starts it again       █
│ × lab                bad-config                                 blocked no controller: nothing starts it again       █
│ × lab                bad-image                                  blocked no controller: nothing starts it again       █
│ × lab                bad-name                                   blocked no controller: nothing starts it again       █
│ × lab                chatty                                     blocked no controller: nothing starts it again       █
│ × lab                clean-exit                                 blocked no controller: nothing starts it again       █
│ × lab                crash                                      blocked no controller: nothing starts it again       █
│ × lab                http                                       blocked no controller: nothing starts it again       █
│ × lab                init-crash                                 blocked no controller: nothing starts it again       █
│ × lab                killed                                     blocked no controller: nothing starts it again       █
│ × lab                oom                                        blocked no controller: nothing starts it again       █
│ × lab                stopped                                    blocked no controller: nothing starts it again       █
│ × lab                unhealthy                                  blocked no controller: nothing starts it again       █
│▶× lab                web-55ff88695f-l9gft                       blocked budget lab/web allows no eviction right now  █
│ × lab                web-55ff88695f-xdqzr                       blocked budget lab/web allows no eviction right now  █
│ × lab                with-volume                                blocked no controller: nothing starts it again       █
│ ◷ demo               web-b695798d4-25xqp                        waits   no other node can take its new pod           █
│ ◷ demo               web-b695798d4-scmv5                        waits   no other node can take its new pod           █
│ ◷ kube-system        coredns-559f6c778d-5rd7p                   waits   no other node can take its new pod           █
│ ◷ kube-system        coredns-559f6c778d-m6j58                   waits   no other node can take its new pod           █
│ ◷ lab                db-0                                       waits   no other node can take its new pod           █
│ ◷ local-path-storage local-path-provisioner-75f7fc7dc5-nhzbc    waits   no other node can take its new pod           █
│ · kube-system        etcd-k8rs-control-plane                    stays   static pod: the node itself runs it          ║
│ · kube-system        kindnet-447qh                              stays   run by a DaemonSet: the drain leaves it      ║
│ · kube-system        kube-apiserver-k8rs-control-plane          stays   static pod: the node itself runs it          ║
│ · kube-system        kube-controller-manager-k8rs-control-plane stays   static pod: the node itself runs it          ▼
╰─────────────────────────────────────────────────────────────────────────────────────────────────────────── esc back ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pdb web -n lab                                                                       kubectl parity
  j/k move   g/G first / last   esc back   ? help   q quit
```

The pods of a node (`Enter`), 80×24. The selected row is a pod that a budget holds:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
 ‹Drain safety›  Capacity   Waste   Versions   Certificates
╭─ Drain safety · k8rs-control-plane · 16 blocked ─────────────────────────────╮
│   NAMESPACE          NAME                      DRAIN   WHY                   ▲
│ × demo               api                       blocked no controller: nothin…█
│ × lab                bad-config                blocked no controller: nothin…█
│ × lab                bad-image                 blocked no controller: nothin…█
│ × lab                bad-name                  blocked no controller: nothin…█
│ × lab                chatty                    blocked no controller: nothin…█
│ × lab                clean-exit                blocked no controller: nothin…█
│ × lab                crash                     blocked no controller: nothin…█
│ × lab                http                      blocked no controller: nothin…║
│ × lab                init-crash                blocked no controller: nothin…║
│ × lab                killed                    blocked no controller: nothin…║
│ × lab                oom                       blocked no controller: nothin…║
│ × lab                stopped                   blocked no controller: nothin…║
│ × lab                unhealthy                 blocked no controller: nothin…║
│▶× lab                web-55ff88695f-l9gft      blocked budget lab/web allows…▼
╰─────────────────────────────────────────────────────────────────── esc back ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pdb web -n lab                               kubectl parity
  j/k move  g/G first / last  esc back  ? help  q quit
```

Capacity, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
  Drain safety  ‹Capacity›  Waste   Versions   Certificates
╭─ Capacity · requested / allocatable · 1 node ────────────────────────────────────────────────────────────────────────╮
│   NODE               CPU     CPU% MEMORY       MEM% PODS   CPU LIMITS MEMORY LIMITS                                  │
│▶✓ k8rs-control-plane 950m/12 7%   322Mi/23.2Gi 1%   28/110 n/a        n/a                                            │
│                                                                                                                      │
│   Requested is what pods reserve, not what they use.                                                                 │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────────────────────────────────────────────╮
│  ✓ Room left: 11050m CPU, 22.8Gi of memory and 82 pods.                                                              │
│                                                                                                                      │
│  CPU         █░░░░░░░░░░░░░░░░░░░░░░░  950m / 12 · 7%                                                                │
│  Memory      ░░░░░░░░░░░░░░░░░░░░░░░░  322Mi / 23.2Gi · 1%                                                           │
│  Pods        ██████░░░░░░░░░░░░░░░░░░  28 / 110 · 25%                                                                │
│  Limits      n/a: some containers have no limit, so a sum would say too little                                       │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe node k8rs-control-plane                                                              kubectl parity
  ←/→ report   j/k move   ? help   q quit
```

Capacity, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
  Drain safety  ‹Capacity›  Waste   Versions   Certificates
╭─ Capacity · requested / allocatable · 1 node ────────────────────────────────╮
│   NODE               CPU     CPU% MEMORY       MEM% PODS   CPU LIMITS        │
│▶✓ k8rs-control-plane 950m/12 7%   322Mi/23.2Gi 1%   28/110 n/a               │
│ → MEMORY LIMITS: a wider terminal shows them (≥ 86 columns)                  │
│                                                                              │
│   Requested is what pods reserve, not what they use.                         │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────╮
│  ✓ Room left: 11050m CPU, 22.8Gi of memory and 82 pods.                      │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe node k8rs-control-plane                      kubectl parity
  ←/→ report  j/k move  ? help  q quit
```

Waste, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity  ‹Waste›  Versions   Certificates
╭─ Waste · all namespaces · 4 ─────────────────────────────────────────────────────────────────────────────────────────╮
│   KIND    NAMESPACE NAME     WHY                                                                                     │
│ × Ingress lab       dead-end Service nothing-here does not exist; /missing sends traffic to it                       │
│ ◷ Ingress lab       dead-end Service orphan matches no pod; /orphan sends traffic to it                              │
│▶◷ Service lab       orphan   no pod matches it, so traffic sent to it goes nowhere                                   │
│ ◷ PVC     lab       unbound  no disk yet (Pending)                                                                   │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ Service · lab/orphan ───────────────────────────────────────────────────────────────────────────────────────────────╮
│  ◷ No pod matches it, so traffic sent to it goes nowhere.                                                            │
│                                                                                                                      │
│  What to do  Nothing if scaled to 0. Else fix its selector, or remove it.                                            │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe service orphan -n lab                                                                kubectl parity
  ←/→ report   j/k move   ? help   q quit
```

Waste, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity  ‹Waste›  Versions   Certificates
╭─ Waste · all namespaces · 4 ─────────────────────────────────────────────────╮
│   KIND    NAMESPACE NAME     WHY                                             │
│ × Ingress lab       dead-end Service nothing-here does not exist; /missing s…│
│ ◷ Ingress lab       dead-end Service orphan matches no pod; /orphan sends tr…│
│▶◷ Service lab       orphan   no pod matches it, so traffic sent to it goes n…│
│ ◷ PVC     lab       unbound  no disk yet (Pending)                           │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ Service · lab/orphan ───────────────────────────────────────────────────────╮
│  ◷ No pod matches it, so traffic sent to it goes nowhere.                    │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe service orphan -n lab                        kubectl parity
  ←/→ report  j/k move  ? help  q quit
```

Versions, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity   Waste  ‹Versions›  Certificates
╭─ Versions · API server v1.37.0 · 1 node ─────────────────────────────────────────────────────────────────────────────╮
│   NODE               KUBELET COMPARED SUPPORTED                                                                      │
│▶✓ k8rs-control-plane v1.37.0 same     yes                                                                            │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────────────────────────────────────────────╮
│  ✓ Same version as the API server.                                                                                   │
│                                                                                                                      │
│  API server  v1.37.0                                                                                                 │
│  Kubelet     v1.37.0                                                                                                 │
│  Rule        a kubelet may be up to 3 minor versions older than the API server, never newer                          │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl version && kubectl get nodes                                                                  kubectl parity
  ←/→ report   j/k move   ? help   q quit
```

Versions, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity   Waste  ‹Versions›  Certificates
╭─ Versions · API server v1.37.0 · 1 node ─────────────────────────────────────╮
│   NODE               KUBELET COMPARED SUPPORTED                              │
│▶✓ k8rs-control-plane v1.37.0 same     yes                                    │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────╮
│  ✓ Same version as the API server.                                           │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl version && kubectl get nodes                          kubectl parity
  ←/→ report  j/k move  ? help  q quit
```

Certificates, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity   Waste   Versions  ‹Certificates›
╭─ Certificates · 3 ───────────────────────────────────────────────────────────────────────────────────────────────────╮
│   SOURCE     NAME               STATE          EXPIRES    AGE                                                        │
│▶◷ CSR        k8rs-pending       Pending        –          5h38m                                                      │
│ ✓ kubeconfig client certificate 352 days left  2027-12-13 –                                                          │
│ ✓ kubeconfig cluster CA         3638 days left 2036-12-11 –                                                          │
│ · cert-manager is not installed                                                                                      │
│                                                                                                                      │
│   Control-plane certificates (kubeadm) are files on the control-plane node, not reachable over the API.              │
│   Check them with kubeadm certs check-expiration and renew them with kubeadm certs renew all, on that node.          │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ CSR · k8rs-pending ─────────────────────────────────────────────────────────────────────────────────────────────────╮
│  ◷ Waiting for approval: kubernetes-admin asks for a client certificate.                                             │
│                                                                                                                      │
│  Requester   kubernetes-admin                                                                                        │
│  Signer      kubernetes.io/kube-apiserver-client                                                                     │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe csr k8rs-pending                                                                     kubectl parity
  ←/→ report   j/k move   ? help   q quit
```

Certificates, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity   Waste   Versions  ‹Certificates›
╭─ Certificates · 3 ───────────────────────────────────────────────────────────╮
│   SOURCE     NAME               STATE          EXPIRES    AGE                │
│▶◷ CSR        k8rs-pending       Pending        –          5h38m              │
│ ✓ kubeconfig client certificate 352 days left  2027-12-13 –                  │
│ ✓ kubeconfig cluster CA         3638 days left 2036-12-11 –                  │
│ · cert-manager is not installed                                              │
│                                                                              │
│   Control-plane certificates (kubeadm) are files on the control-plane node,  │
│   not reachable over the API. Check them with                                │
│   kubeadm certs check-expiration and renew them with                         │
│   kubeadm certs renew all, on that node.                                     │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ CSR · k8rs-pending ─────────────────────────────────────────────────────────╮
│  ◷ Waiting for approval: kubernetes-admin asks for a client certificate.     │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe csr k8rs-pending                             kubectl parity
  ←/→ report  j/k move  ? help  q quit
```

Denied (403) on one list, 120×36. The report keeps what it can still say, and the other reports are untouched:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 ‹Drain safety›  Capacity   Waste   Versions   Certificates
╭─ Drain safety · 1 node ──────────────────────────────────────────────────────────────────────────────────────────────╮
│ Note  PDBs are denied (403: list + watch), so budgets are not checked.                                               │
│   NODE               PODS BLOCKED CAN MOVE FINISHED STAY                                                             │
│▶× k8rs-control-plane 31   14      –        3        6                                                                │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────────────────────────────────────────────╮
│  × Not safe to drain now: at least 14 of its 31 pods block it.                                                       │
│                                                                                                                      │
│  Budgets       not checked: you may not list poddisruptionbudgets                                                    │
│  On their own  14 pods have no controller: demo/api, lab/bad-config, lab/bad-image, lab/bad-name and 10 more         │
│  Local data    none                                                                                                  │
│  Stay          2 from DaemonSets · 4 static; the drain removes 3 finished pods                                       │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl drain k8rs-control-plane --ignore-daemonsets --dry-run=client                                 kubectl parity
  ←/→ report   j/k move   ⏎ pods   r try again   ? help   q quit
```

Denied (403) on one list, 80×24. The report keeps what it can still say, and the other reports are untouched:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
 ‹Drain safety›  Capacity   Waste   Versions   Certificates
╭─ Drain safety · 1 node ──────────────────────────────────────────────────────╮
│ Note  PDBs are denied (403: list + watch), so budgets are not checked.       │
│   NODE               PODS BLOCKED CAN MOVE FINISHED STAY                     │
│▶× k8rs-control-plane 31   14      –        3        6                        │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ k8rs-control-plane ─────────────────────────────────────────────────────────╮
│  × Not safe to drain now: at least 14 of its 31 pods block it.               │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl drain k8rs-control-plane --ignore-daemonsets --dry-run=client
  ←/→ report  j/k move  ⏎ pods  r try again  ? help  q quit
```

Certificates with both lists denied, 80×24. k8rs does not say "not installed" here, because a 403 hides whether it is:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity   Waste   Versions  ‹Certificates›
╭─ Certificates · 2 ───────────────────────────────────────────────────────────╮
│ Note  cert-manager Certificates are denied (403: list + watch).              │
│ Note  CSRs are denied (403: list + watch), so requests are not shown.        │
│   SOURCE     NAME               STATE          EXPIRES    AGE                │
│▶✓ kubeconfig client certificate 352 days left  2027-12-13 –                  │
│ ✓ kubeconfig cluster CA         3638 days left 2036-12-11 –                  │
│                                                                              │
│   Control-plane certificates (kubeadm) are files on the control-plane node,  │
│   not reachable over the API. Check them with                                │
│   kubeadm certs check-expiration and renew them with                         │
│   kubeadm certs renew all, on that node.                                     │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ kubeconfig · client certificate ────────────────────────────────────────────╮
│  ✓ 352 days left; it expires on 2027-12-13.                                  │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl config view --minify                                  kubectl parity
  ←/→ report  j/k move  r try again  ? help  q quit
```

Loading, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                         kind-k8rs   ◌ loading
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity  ‹Waste›  Versions   Certificates
╭─ Waste ──────────────────────────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                Reading services, claims, ingresses and pods…                 │
│                                                                              │
│   Nothing is called wasted until this finishes; the list is not empty yet.   │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services,pvc,ingress,pods -A                      kubectl parity
  ←/→ report  1-6 tabs  ? help  q quit
```

Empty, 80×24. Only Waste can be empty in a healthy cluster. While Services, claims, Ingresses or pods could not be read it says `Nothing found in what could be checked.` instead, without a `✓`, and under it only the lists that were read (`1 claim checked.`), or `Only evicted pods were looked for.`:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [5 Analysis]  6 Resources
────────────────────────────────────────────────────────────────────────────────
  Drain safety   Capacity  ‹Waste›  Versions   Certificates
╭─ Waste · all namespaces · 0 ─────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                            ✓ Nothing looks wasted                            │
│                                                                              │
│                 2 Services, 1 claim and 0 Ingresses checked.                 │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services,pvc,ingress,pods -A                      kubectl parity
  ←/→ report  1-6 tabs  ? help  q quit
```

## Resources (tab 6)

**Approved 2026-12-17:** the user left the choice to Claude, who approved it, and chose to keep `AGE` and hide the other columns from the right. One tab holds the extra kinds. Its first layout (A, a kind list on the left) was replaced on 2026-12-23 by the one below. Sample data is `kind-k8rs` seeded by `scripts/cluster.sh seed` on 2026-12-17.

### Second layout: sub-tabs, marks and a row summary

**Approved 2026-12-23 by the user**, after trying a throwaway prototype with sample data. It replaces layout A (the kind list on the left). The sub-tabs, the marks and the row summary are in the app. Sample data is `kind-k8rs` on 2026-12-23.

The screen answers three questions: where am I (sub-tabs), is something wrong (marks), what does this object do (row summary).

Services, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   NetworkPolicies   GatewayClasses   Gateways   HTTPRoutes
╭─ Services · svc · all namespaces · 3 ─────────────────────────────────────────────────────── / filter · n namespace ─╮
│   NAMESPACE   NAME       TYPE      CLUSTER-IP  EXTERNAL-IP PORT(S)                AGE                                │
│ · default     kubernetes ClusterIP 10.96.0.1   <none>      443/TCP                6d22h                              │
│ ✓ kube-system kube-dns   ClusterIP 10.96.0.10  <none>      53/UDP,53/TCP,9153/TCP 6d22h                              │
│▶◷ lab         orphan     ClusterIP 10.96.231.7 <none>      80/TCP                 3d11h                              │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ lab/orphan ─────────────────────────────────────────────────────────────────────────────────────────────────────────╮
│  ◷ No pod matches this Service, so traffic sent to it goes nowhere.                                                  │
│                                                                                                                      │
│  Selector    app=nothing                                                                                             │
│  Pods        0 match                                                                                                 │
│  Ports       80/TCP → pod port 80                                                                                    │
│  Type        ClusterIP · reachable only inside the cluster                                                           │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services -A                                                                               kubectl parity
  ←/→ kind   ⇧←/→ group   j/k move   d describe   y YAML   / filter   n namespace   ? help   q quit
```

Deployments, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 [Workloads]  Network   Storage   Config   Access   Events
 ‹Deployments›  StatefulSets   DaemonSets   Jobs   CronJobs   HorizontalPodAutoscalers
╭─ Deployments · deploy · all namespaces · 4 ───────────────────────────────────────────────── / filter · n namespace ─╮
│   NAMESPACE          NAME                   READY UP-TO-DATE AVAILABLE AGE                                           │
│ ✓ demo               web                    2/2   2          2         6d22h                                         │
│ ✓ kube-system        coredns                2/2   2          2         6d22h                                         │
│▶✓ lab                web                    2/2   2          2         3d11h                                         │
│ ✓ local-path-storage local-path-provisioner 1/1   1          1         6d22h                                         │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ lab/web ────────────────────────────────────────────────────────────────────────────────────────────────────────────╮
│  ✓ All 2 pods are ready.                                                                                             │
│                                                                                                                      │
│  Ready       ████████████████████████  2 / 2                                                                         │
│  Image       busybox:1.36.1                                                                                          │
│  Strategy    RollingUpdate · max surge 25% · max unavailable 25%                                                     │
│  Selector    app=web                                                                                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get deployments -A                                                                            kubectl parity
  ←/→ kind   ⇧←/→ group   j/k move   d describe   y YAML   / filter   n namespace   ? help   q quit
```

Services, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   netpol   gc   Gateways   HTTPRoutes
╭─ Services · svc · all namespaces · 3 ────────────────────────────────────────╮
│   NAMESPACE   NAME       TYPE      CLUSTER-IP  EXTERNAL-IP AGE               │
│ · default     kubernetes ClusterIP 10.96.0.1   <none>      6d22h             │
│ ✓ kube-system kube-dns   ClusterIP 10.96.0.10  <none>      6d22h             │
│▶◷ lab         orphan     ClusterIP 10.96.231.7 <none>      3d11h             │
│                                                                              │
│ → PORT(S): a wider terminal shows them (≥ 90 columns)                        │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ lab/orphan ─────────────────────────────────────────────────────────────────╮
│  ◷ No pod matches this Service, so traffic sent to it goes nowhere.          │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services -A                                       kubectl parity
  ←/→ kind  j/k move  d describe  y YAML  / filter  n namespace  ? help  q quit
```

Deployments, 80×24. The longest kind name gives way to its short one:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
 [Workloads]  Network   Storage   Config   Access   Events
 ‹Deployments›  StatefulSets   DaemonSets   Jobs   CronJobs   hpa
╭─ Deployments · deploy · all namespaces · 4 ──────────────────────────────────╮
│   NAMESPACE          NAME                   READY UP-TO-DATE AVAILABLE AGE   │
│ ✓ demo               web                    2/2   2          2         6d22h │
│ ✓ kube-system        coredns                2/2   2          2         6d22h │
│▶✓ lab                web                    2/2   2          2         3d11h │
│ ✓ local-path-storage local-path-provisioner 1/1   1          1         6d22h │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ lab/web ────────────────────────────────────────────────────────────────────╮
│  ✓ All 2 pods are ready.                                                     │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get deployments -A                                    kubectl parity
  ←/→ kind  j/k move  d describe  y YAML  / filter  n namespace  ? help  q quit
```

An empty kind, 80×24. No row, so no summary:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
  Services   Ingresses  ‹IngressClasses›  netpol   gc   Gateways   HTTPRoutes
╭─ IngressClasses · cluster-wide · 0 ──────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                      No ingressclasses in this cluster.                      │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get ingressclasses                                    kubectl parity
  ←/→ kind  ⇧←/→ group  / filter  ? help  q quit
```

#### Sub-tabs

- The first row is the groups, the second the kinds of the chosen group. The chosen group is drawn like the chosen main tab (reversed accent, `[ ]` in the mockups). The chosen kind is accent text between real `‹ ›` characters, so it is told apart without colour.
- `←` `→` step through the kinds in registry order and go on into the next group at the end of one; they stop at the first and last kind. `Shift+←` `Shift+→` go to the previous / next group and open the kind last seen there, or its first. The last kind of each group is forgotten on a context switch.
- `j` `k` `g` `G` always move in the table. `Tab` and `1`–`6` stay with the main tabs.
- A kind row that is too wide swaps names for short names, longest first, until it fits. A kind without a short name keeps its full one.
- Gone with the kind list: `b`, the `▷` marker, the `/` filter over kind names, and `Esc` back to the list. `/` filters object names; `Esc` clears that filter.
- The table title is `Kind · short · scope · count`: `Services · svc · all namespaces · 3`.
- The key line starts with `←/→ kind   ⇧←/→ group` in every state but an expired login, so a kind that cannot be read is never a dead end (user, 2026-12-23). When the line does not fit, the group hint goes first, then hints from the right.

#### Marks

One column before the first header, in the colours of the Problems tab: `✓` ok, `◷` warn, `×` error, `·` muted for "nothing to judge". The `READY` and `STATUS` cells take the colour of the mark; every other cell keeps its present colour rule. An object that is being deleted has `◷` and the sentence "Being deleted.", whatever its kind.

#### Row summary

- A box under the table for the selected row, titled `namespace/name`. Its first line is the mark and one plain sentence, then a blank line and up to four facts. It follows `j` / `k`.
- When the table and the box share at least 24 rows, the box is 8 rows high. Below that it is 3 rows: the sentence alone.
- No selected row (loading, empty, no filter match, denied, failed) means no box; the table takes the room.
- Each line is one row and is cut with `…`. All text goes through `strip_control` and `bounded`. No env value, ConfigMap value or annotation is ever shown here.
- The sentences for states the first table did not name were approved by the user on 2026-12-24. A Service's `Pods` is `0 match`, `1 matches · 1 ready` or `2 match · 1 ready`, and is left out when k8rs cannot tell. A pod that has finished (`Succeeded`, `Failed`) is not counted and a pod being deleted is not ready, as in the Service's endpoints.
- A Service's `Type` is `ClusterIP · reachable only inside the cluster`, `NodePort · reachable on a port of every node`, `LoadBalancer · reachable through a load balancer` or, without an address, `LoadBalancer · no address yet` (user, 2026-12-24).
- It is built from the object the watch already delivers. Only Services need more: the pod store.

| Kind | Mark and sentence | Facts |
|---|---|---|
| Deployments, StatefulSets | `✓` All 2 pods are ready. (one pod: The one pod is ready.) · `◷` 1 of 2 pods is ready. (2 of 3 pods are ready.) · `×` None of the 2 pods is ready. (one pod: The one pod is not ready.) · `×` No pod is running or starting; 3 are wanted. (one pod: 1 is wanted. The API server refused them, or they failed; Problems says why) · `·` Scaled to zero: it runs no pods. | Ready (gauge), Image, Strategy, Selector; StatefulSets have Service instead of Strategy |
| DaemonSets | `✓` Ready on all 3 nodes it should run on. (one node: Ready on the one node it should run on.) · `◷` Ready on 1 of 3 nodes. · `×` Ready on none of the 3 nodes. (one node: Not ready on the one node it should run on.) · `·` No node matches it. | Ready (gauge), Image, Node selector, Strategy |
| Jobs | `✓` Finished in 17s. · `◷` Running: 0 of 1 done. (a work queue, `parallelism` without `completions`: Running: 2 done so far., and `Done` has no gauge) · `◷` Suspended: it starts no pods. · `◷` Finishing: its pods are being stopped. · `◷` Failing: its pods are being stopped. · `×` Failed; it will not run again. | Done (gauge), Image, Started, Retries allowed |
| CronJobs | `✓` Last started a Job 5m ago. · `·` It has not started a Job yet. · `◷` Suspended: it starts no new Jobs. | Schedule, Time zone, Running now, Image |
| HorizontalPodAutoscalers | `✓` Scaling works: 2 pods now, between 1 and 10. · `◷` the `why` text its Problems row has · `·` Scaling is off: its target is scaled to zero. · `·` Cannot tell whether scaling works; d shows its conditions. | Target, Metrics, Pods |
| Services | `✓` 2 ready pods answer for it. (one pod: 1 ready pod answers for it.) · `◷` 1 of 2 matching pods is ready. (2 of 3 matching pods are ready.) · `×` 2 pods match, but none is ready. (one pod: 1 pod matches, but it is not ready.) · `×` 2 ready pods match, but none has a TCP port named web. (its target port is a name; one pod: 1 ready pod matches, but it has no TCP port named web. `◷` when another port of the Service leads to a pod; not said of a headless Service, whose name leads to the pods themselves) · `◷` No pod matches this Service, so traffic sent to it goes nowhere. · `✓` 3 pods answer for it, ready or not. (`publishNotReadyAddresses`; one pod: 1 pod answers for it, ready or not.) · `·` It has no selector: something else decides where its traffic goes. · `·` Another name for db.example.com. (ExternalName) · `·` Cannot tell which pods answer: k8rs has no pod list for this namespace. (also when nothing matches while the pod watch is reconnecting) · `·` Cannot tell which pods answer: its selector is too long to check. (more than 64 labels) | Selector, Pods, Ports, Type |
| Ingresses | `✓` Reachable at 10.0.0.5. · `◷` No address yet. | Class, Hosts, Sends to, TLS |
| IngressClasses | `·` Ingresses of this class are handled by k8s.io/ingress-nginx. | Controller, Parameters, Default |
| NetworkPolicies | `·` Applies to pods with app=web. · `·` Applies to every pod in its namespace. | Incoming, Outgoing (each: not limited by this policy / this policy allows nothing / 1 rule) |
| GatewayClasses | `✓` Gateways of this class are handled by example.com/gateway. · `◷` No controller has taken it yet, so its Gateways do nothing. · `×` Its controller refused it: <message>. · `◷` Changed since its controller last answered. (all three kinds) | Controller, Parameters, Description (`none` when missing) |
| Gateways | `✓` Takes traffic at 10.0.0.5. (without an address: Ready for traffic.) · `◷` Takes traffic at 10.0.0.5, but 1 of its 2 listeners has a problem. (one listener: but its only listener has a problem.) · `◷` Something it points to does not work: <message>. · `◷` No controller has taken it yet. · `◷` Accepted, but not set up yet. · `◷` Waiting for an address: <message>. · `×` Its controller refused it: <message>. · `×` Not ready for traffic: <message>. | Class, Address, Listeners (`http · HTTP on port 80`) |
| HTTPRoutes | `✓` Accepted by Gateway lab/front. (several: Accepted by Gateway lab/front and 1 more.) · `◷` Gateway lab/front has not taken it yet. · `×` Gateway lab/front refused it: <message>. · `×` Something it points to does not work: <message>. · `◷` Part of it is not valid: <message>. · `·` It names no Gateway, so it gets no traffic. | Hostnames (`any` when none), Attached to, Sends to |
| PersistentVolumeClaims | `✓` It has a disk. · `◷` Waiting for a disk; d shows the events that say why. · `×` Its disk is gone. · `·` It has no state yet. | Size, Access, Class, Volume |
| PersistentVolumes | `✓` Used by lab/data. · `·` Free: no claim uses it. · `◷` Its claim was deleted; the disk is not reused by itself. · `×` Cleaning it up failed. · `◷` Not ready to use yet. (`Pending`) · `·` It has no state yet. | Size, Access, Class, When released |
| StorageClasses | `·` Makes disks with rancher.io/local-path when a pod first needs one. · `·` Makes disks with rancher.io/local-path as soon as they are claimed. | Provisioner, When released, Can grow, Default |
| ConfigMaps | `·` Holds 2 keys; their values stay hidden. (one key: Holds 1 key; its value stays hidden.) · `·` It is empty: it has no keys. | Keys (names), Size (all values, in bytes), Can change (`no` when `immutable`) |
| ServiceAccounts | `·` Pods that run as it get an API token, unless the pod says no. · `·` Pods that run as it get no API token, unless the pod asks for one. (`automountServiceAccountToken: false`) | Pull secrets (names, or `none`), Secrets (how many it lists, or `none`; no Secret is read) |
| Roles | `·` Allows get, list on pods. (one rule; limited to some objects: Allows get on configmaps named kube-proxy.) · `·` Its 2 rules cover secrets, events, events.events.k8s.io. · `·` Allows nothing: it has no rules. | Rule 1 to Rule 4 (`update on configmaps named cluster-info`); with more than four, Rule 1 to Rule 3 and More (`2 more rules`) |
| RoleBindings | `·` lab/limited gets what Role pod-reader allows, in this namespace only. · `·` group system:nodes and 1 more get what Role kubeadm:kubelet-config allows, in this namespace only. · `·` Gives nothing to anyone: it names no account, user or group. | Role (`Role/pod-reader`), Service accounts, Users, Groups (names, or `none`) |
| ClusterRoles | as Roles, and for addresses: `·` Allows get on /healthz, /livez, /readyz, /version, /version/. · `·` Its 2 rules cover every resource, every URL. | as Roles |
| ClusterRoleBindings | `·` lab/limited gets what ClusterRole limited allows, in the whole cluster. · `·` group system:authenticated and 1 more get what ClusterRole system:public-info-viewer allows, in the whole cluster. · `·` Gives nothing to anyone: it names no account, user or group. | as RoleBindings |
| Events | `◷` Warning · `·` Normal, each with the message as the sentence | Object, Reason, Count, Source |

In the sentence and the facts of a binding, a character that is not seen in the name of an account, user, group or role is written out: `Users: helpdesk\u{200b}`. The ROLE column keeps the cleaned name.

The same in the title of the box, `lab/good\u{200b}`, and for the objects a rule of a role is limited to: `Allows get on pods named good\u{200b}.` The NAME column keeps the cleaned name. A name in a title ends in `…` at 400 characters, on a terminal wide enough to show that many. So does every sentence and fact of a box, and the ROLE column. The NAME column stops at 400 characters without a `…`, because the row is known by that text.

The same for the verbs, groups, resources and addresses of a rule, `Allows get on pods\u{200b}.`, and for the pull secrets of a ServiceAccount, `Pull secrets: regcred\u{200b}`. Only a `*` alone is put in words: `*\u{200b}` allows nothing more than its own name, so it reads `*\u{200b}`. A long list of pull secrets ends in `…`, as the other lists do.

The same for every other object that a sentence or a fact names and whose name the API does not check: the target of an HPA (`Target: Deployment/web\u{200b}`), the volume of a claim, the claim of a volume, the class of either when it stands in the old annotation, a backend of an Ingress that is not a Service, the parameters of an IngressClass or GatewayClass, the class of a Gateway, the Gateways and targets of a route, and the object of an event. The columns keep the cleaned names. **Added 2026-12-30, user to review.**

The kind and the name in such a pair are quoted each on its own, so neither reads as a group, a namespace or a second object: the kind for a space, a comma, a `"`, a `/`, a `:` or a `.`, the name for the same without the `.`. `Parameters: "Bucket.a.io"/x` is a kind with a dot, `Bucket.a.io/x` the kind `Bucket` of the group `a.io`; `Target: "Deployment.apps"/web`; `Object: pod/"a/web"`; the claim of a volume reads `Used by a/"b/c".`. The row `Reference` of an HPA does the same. The API server takes all of these (server dry-run on `kind-k8rs`, 2026-12-30). In a GatewayClass it refuses such a kind but takes such a name: `Parameters: Bucket.a.io/"x, Bucket.a.io/y"`. The popup of an event has the same `Object` as the box under the table. The group of the target of an HPA and of the object of an event is not shown, as in kubectl. Neither is the namespace of the parameters of an IngressClass. **Added 2026-12-30, user to review.**

The same for an image, wherever it is named outside a describe view: the fact `Image`, the row `Container` of a pod, the sentence in Problems (`the image name nginx\u{200b} is not valid`), and the key and the dialog of going back. There `a:1\u{200b} → a:1` is a change, not `a:1 in both`. **Added 2026-12-30, user to review.**

The describe views (`d`) write the same names out the same way, so a row there and the box under the table never disagree: `Reference  Deployment/web\u{200b}` of an HPA, `Volume` and `StorageClass` of a claim (the class also when it stands in the old annotation), `Backend` and the rules of an Ingress, `Parameters` of a GatewayClass, `Class` of a Gateway, the Gateways and targets of a route, and the image of every container row (`Container   c   nginx\u{200b}`, and `c   nginx\u{200b}   requests …` of a pod). The row `Annotation` is no name and stays cleaned. **Added 2026-12-30, user to review.**

The same holds for the two other names the API server takes with a hidden character (server dry-run on `kind-k8rs`, 2026-12-30): the resource of an HPA metric, in the row `Metrics` of the describe view and in the fact `Metrics` of the box under the table (`cpu\u{200b}: <unknown>/50%`), and the certificate of a Gateway listener (`certificate cert\u{200b}`). The cell TARGETS stays as kubectl prints it. A metric with a space, a comma or a `"` in its name is in quotes in both, so it never reads as two: `"cpu: 10%/50%, memory": <unknown>/80%` (**added 2026-12-30, user to review**). The row `Metrics` of the describe view has one metric a line. A line that does not fit goes on two columns deeper, broken by width alone and not at a space, so its end never reads as the next metric and no space of a name is lost (the API server takes a space in the name too; server dry-run on `kind-k8rs`, 2026-12-30). A resource name past 400 characters ends in `…` and its value still follows (`…\u{2…: <unknown>/50%`), so neither the value nor the next metric is pushed out. After 20 metrics the row ends in `+N more`, as `Used by` does. The fact `Metrics` is one line, cut with `…` at the width of the box, where a long name still takes the place of the values (box "The fact `Metrics` under the table keeps the values when a name is long"). The Secret of an Ingress `tls` entry, the Service of a StatefulSet and the resource and container of a container metric are checked by the API server and need nothing. **Added 2026-12-30, user to review.**

#### Keys and help

`←` `→` (previous / next kind) and `Shift+←` `Shift+→` (previous / next group) work in Resources only. `Enter` opens describe, else YAML, else nothing (user, 2026-12-23); on Events it opens the full message.

### Kinds

A kind has its sub-tab only once its box has landed; there are no "coming soon" rows. `kubectl` short names were read from `kubectl api-resources` on `kind-k8rs`, the three Gateway API kinds after `seed-extra`.

| Group | Kind | Short | Scope | Keys |
|---|---|---|---|---|
| Workloads | Deployments | `deploy` | namespaced | `d` `y` |
| Workloads | StatefulSets | `sts` | namespaced | `d` `y` |
| Workloads | DaemonSets | `ds` | namespaced | `d` `y` |
| Workloads | Jobs | – | namespaced | `d` `y` |
| Workloads | CronJobs | `cj` | namespaced | `d` `y` |
| Workloads | HorizontalPodAutoscalers | `hpa` | namespaced | `d` `y` |
| Network | Services | `svc` | namespaced | `d` `y` |
| Network | Ingresses | `ing` | namespaced | `d` `y` |
| Network | IngressClasses | – | cluster-wide | `y` |
| Network | NetworkPolicies | `netpol` | namespaced | `d` `y` |
| Network | GatewayClasses | `gc` | cluster-wide | `d` `y` |
| Network | Gateways | `gtw` | namespaced | `d` `y` |
| Network | HTTPRoutes | – | namespaced | `d` `y` |
| Storage | PersistentVolumeClaims | `pvc` | namespaced | `d` `y` |
| Storage | PersistentVolumes | `pv` | cluster-wide | `y` |
| Storage | StorageClasses | `sc` | cluster-wide | `y` |
| Config | ConfigMaps | `cm` | namespaced | `d` `y` `v` |
| Access | ServiceAccounts | `sa` | namespaced | list only |
| Access | Roles | – | namespaced | list only |
| Access | RoleBindings | – | namespaced | list only |
| Access | ClusterRoles | – | cluster-wide | list only |
| Access | ClusterRoleBindings | – | cluster-wide | list only |
| Events | Events | `ev` | namespaced | `Enter` opens the full message |

### Rules

- **One watch.** Only the selected kind is watched; moving to another kind drops the old watch. The sub-tabs show no counts.
- **Filter.** `/` filters by object name, or by label with a `=`, as on Pods (Filter by label); a kind or group change drops the filter. The prompt takes the last row of the table while a filter is typed or kept (over a denied, not installed, login expired or failed state only while typing: the text there can need every row), and the title counts `1 of 3 match` once the kind is listed (Filter prompt, below). On Events the labels are those of the event, not of its object. An RBAC name may hold a `=`: such a name is found by its other parts only.
- **Title.** `Kind · short · scope · count`, where scope is `all namespaces`, `namespace shop`, or `cluster-wide`. A cluster-scoped kind ignores `n` and has no `ns` in the header. For a namespaced kind with one namespace chosen, the header says `ns shop`, as on Pods.
- **Columns.** Those of `kubectl get <kind> -A`, in kubectl's order. Columns that do not fit are hidden from the right, but `AGE` is always kept; a `→` line under the rows names every hidden column and that a wider terminal shows them. Each kind box adds only its own columns, states and `$` line.
- **Key line.** `←/→ kind` and `⇧←/→ group` first, then the keys of the row, only the detail keys the kind has, `? help  q quit` last; a hint that does not fit is dropped as under Sub-tabs.

### In-table states

Loading and empty keep the table's title. The error states replace the title with a plain sentence, like the Pods 403 block. Only the table changes: the sub-tabs, the tab bar and the other kinds keep working.

| State | Header | Retry | Key line |
|---|---|---|---|
| loading | `◌ loading` | – | the kind's keys |
| empty | `● connected` | – | the kind's keys |
| denied (403) | `● connected` (one kind is denied, not the tool) | none on its own; `r`, or `n` to try one namespace | `n` `r` |
| login expired (401) | `× login expired` | every 30 s, and `r`; with a login program only `r` | `r` |
| not installed | `● connected` | none on its own; `r` checks again | `r` |
| failed | `× error` | every 30 s, and `r` | `n` `r` |
| one object unreadable | `◌ data incomplete` | none on its own; `r` asks for a new full list beside the running watch | `r` first, then the kind's keys |

After one unreadable object the table stays and keeps changing; only the count in its title is left out, because one may be missing (user, 2026-12-25, decision 013).

At 120 columns the title's `/ filter · n namespace` is left out in a denied, not installed, login expired or failed state, where `/` does nothing (user, 2026-12-24); the help popup leaves it out there too. `Enter`, `d`, `y` and the moving keys do nothing in these four states either, and the help leaves them out: the rows listed before are kept, but nobody sees them. The selected row stays selected if the same watch lists again; after `r` and the retry after 30 s it is selected again too, also when more than one retry was needed. If the new list does not have it, the table starts at the first row (Events at the newest). A moving key while the list loads, a changed filter, or another kind, tab, namespace or context forgets it. A filter typed before the failure stays, and `Esc` clears it; a prompt that is open when the failure comes stays open until `Enter` or `Esc`. Empty is shown only after the list has loaded with zero items. "Not installed" is a kind whose API group the server does not serve (Gateway API), and it is not an error. The wording of the 401 block is the one in `src/ui/failure.rs`.

In-table state **loading**, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                         kind-k8rs   ◌ loading
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   netpol   gc   Gateways   HTTPRoutes
╭─ Services · svc · all namespaces ────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                             ◌ Loading services…                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services -A                                       kubectl parity
  ←/→ kind  ⇧←/→ group  / filter  n namespace  ? help  q quit
```

**Empty** is drawn above (IngressClasses).

**Filter prompt** (drawn 2026-12-29 in an unattended run, not yet seen by the user). As on Pods, in the last row of the table and above the row summary; the note of hidden columns stays under the rows. `Enter` keeps the text without its cursor, `Esc` takes the row away. Rows of empty space are drawn as one.

While typing, 80×24:

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
  Workloads   Network   Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   netpol   gc   Gateways   HTTPRoutes
╭─ Services · svc · all namespaces · 1 of 3 match ─────────────────────────────╮
│   NAMESPACE   NAME       TYPE      CLUSTER-IP   EXTERNAL-IP AGE              │
│▶✓ kube-system kube-dns   ClusterIP 10.96.0.10   <none>      12d              │
│                                                                              │
│ → PORT(S): a wider terminal shows them (≥ 91 columns)                        │
│                                                                              │
│ / k8s-app=kube-dns,█                                                         │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ kube-system/kube-dns ───────────────────────────────────────────────────────╮
│  ✓ 2 ready pods answer for it.                                               │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services -A -l k8s-app=kube-dns                   kubectl parity
  type to filter  ⏎ keep filter  esc clear  ↑↓ move
```

While typing, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
  Workloads   Network   Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   NetworkPolicies   GatewayClasses   Gateways   HTTPRoutes
╭─ Services · svc · all namespaces · 1 of 3 match ──────────────────────────────────────────── / filter · n namespace ─╮
│   NAMESPACE   NAME       TYPE      CLUSTER-IP   EXTERNAL-IP PORT(S)                AGE                               │
│▶✓ kube-system kube-dns   ClusterIP 10.96.0.10   <none>      53/UDP,53/TCP,9153/TCP 12d                               │
│                                                                                                                      │
│ / k8s-app=kube-dns,█                                                                                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ kube-system/kube-dns ───────────────────────────────────────────────────────────────────────────────────────────────╮
│  ✓ 2 ready pods answer for it.                                                                                       │
│                                                                                                                      │
│  Selector    k8s-app=kube-dns                                                                                        │
│  Pods        2 match · 2 ready                                                                                       │
│  Ports       53/UDP → pod port 53, 53/TCP → pod port 53, 9153/TCP → pod port 9153                                    │
│  Type        ClusterIP · reachable only inside the cluster                                                           │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services -A -l k8s-app=kube-dns                                                           kubectl parity
  type to filter   ⏎ keep filter   esc clear   ↑↓ move
```

**No row has the label** (drawn 2026-12-29 in an unattended run, not yet seen by the user), 80×24. `=web` reads `Write a label as key=value.` in its place, and the `$` line then keeps `| grep`. For Events `-l` stands before `--sort-by`: `$ kubectl get events -A -l app=web --sort-by=.lastTimestamp`.

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
  Workloads   Network   Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   netpol   gc   Gateways   HTTPRoutes
╭─ Services · svc · all namespaces · 0 of 3 match ─────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                         No row has the label app=we.                         │
│                    A label needs its whole value: app=web.                   │
│                                                                              │
│                             esc  clear the filter                            │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ / app=we█                                                                    │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services -A -l app=we                             kubectl parity
  type to filter  ⏎ keep filter  esc clear  ↑↓ move
```

**Denied (403)**: the block names the verb and the resource; the rest of the app keeps working, so the header stays connected. 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
  Services  ‹Ingresses›  IngressClasses   netpol   gc   Gateways   HTTPRoutes
╭─ You may not list ingresses in all namespaces ───────────────────────────────╮
│                                                                              │
│                                                                              │
│  Kubernetes answered 403 Forbidden:                                          │
│  ingresses.networking.k8s.io is forbidden: User "dev" cannot list resource … │
│                                                                              │
│  Missing permission: list + watch on ingresses (networking.k8s.io), all      │
│  namespaces.                                                                 │
│                                                                              │
│  Check it yourself:                                                          │
│    kubectl auth can-i list ingresses -A                                      │
│                                                                              │
│  n  try one namespace   r  try again                                         │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl auth can-i list ingresses -A                          kubectl parity
  ←/→ kind  ⇧←/→ group  n namespace  r try again  ? help  q quit
```

**Login expired (401)**, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                   kind-k8rs   × login expired
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   netpol   gc   Gateways   HTTPRoutes
╭─ Your login has expired ─────────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│  https://127.0.0.1:34263 did not accept the credentials of context kind-k8rs.│
│                                                                              │
│  Log in again the way you normally do for this cluster (your cloud CLI or    │
│  kubelogin), then press r.                                                   │
│                                                                              │
│  Check it yourself:  kubectl get nodes                                       │
│                                                                              │
│  Retrying every 30 s                                                         │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get nodes                                             kubectl parity
  r try again  ? help  q quit
```

**Not installed**, 80×24 (generic: the title names the kind, the body its API group):

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
  Services   Ingresses   IngressClasses   netpol  ‹gc›  Gateways   HTTPRoutes
╭─ GatewayClasses is not served by this cluster ───────────────────────────────╮
│                                                                              │
│                                                                              │
│  This cluster does not serve the API group gateway.networking.k8s.io, so     │
│  there are no gatewayclasses to list. Nothing is wrong.                      │
│                                                                              │
│  Check it yourself:                                                          │
│    kubectl api-resources --api-group=gateway.networking.k8s.io               │
│                                                                              │
│  Installed it just now?  r checks again.                                     │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get gatewayclasses                                    kubectl parity
  ←/→ kind  ⇧←/→ group  r check again  ? help  q quit
```

**Failed** (any other error), 80×24:

```text
 ⬢ k8rs │ v1.37.0                                           kind-k8rs   × error
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
 ‹Services›  Ingresses   IngressClasses   netpol   gc   Gateways   HTTPRoutes
╭─ Services could not be read ─────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│  Something went wrong talking to the cluster:                                │
│  error trying to connect: Connection reset by peer (os error 104)            │
│                                                                              │
│  The other kinds keep their own lists; only this one is stale.               │
│                                                                              │
│  Retrying every 30 s                                                         │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get services -A                                       kubectl parity
  ←/→ kind  ⇧←/→ group  n namespace  r try again  ? help  q quit
```

### Workloads: Deployments and StatefulSets

**Approved 2026-12-19** (user). Sample data is `kind-k8rs` seeded by `scripts/cluster.sh seed`, read on 2026-12-19.

| Kind | Columns, as `kubectl get <kind> -A` | `$` line |
|---|---|---|
| Deployments | `NAMESPACE` `NAME` `READY` `UP-TO-DATE` `AVAILABLE` `AGE` | `kubectl get deployments -A` |
| StatefulSets | `NAMESPACE` `NAME` `READY` `AGE` | `kubectl get statefulsets -A` |

- `READY` is `ready/desired` (`0/2` when none of two replicas is ready), the text kubectl prints; its colour is the mark's.
- `AGE` comes from `creationTimestamp` and is counted at draw time, like Pods. The rows are sorted by namespace, then name.
- States are the shared In-table states; these kinds add none. Both have `d` and `y`. Narrow terminals hide columns from the right under the Rules above. Deployments is drawn under Second layout.

### Workloads: DaemonSets, and Network: Services

**Approved 2026-12-19** (user; the Services frames are the ones approved above). Sample data is `kind-k8rs` seeded by `scripts/cluster.sh seed`, read on 2026-12-19.

| Kind | Columns, as `kubectl get <kind> -A` | `$` line |
|---|---|---|
| DaemonSets | `NAMESPACE` `NAME` `DESIRED` `CURRENT` `READY` `UP-TO-DATE` `AVAILABLE` `NODE SELECTOR` `AGE` | `kubectl get daemonsets -A` |
| Services | `NAMESPACE` `NAME` `TYPE` `CLUSTER-IP` `EXTERNAL-IP` `PORT(S)` `AGE` | `kubectl get services -A` |

- A DaemonSet's `READY` is the plain number kubectl prints, not a fraction; its colour is the mark's. `NODE SELECTOR` is the `key=value` pairs of `spec.template.spec.nodeSelector` joined with `,`, or `<none>`.
- A Service's `EXTERNAL-IP` is the load-balancer ingress IPs or hostnames, then `externalIPs`, joined with `,`; `<pending>` for a `LoadBalancer` without one, `<none>` otherwise (an `ExternalName` Service shows its name). `PORT(S)` is `port/protocol` joined with `,` (`80:30080/TCP` for a node port). The `CLUSTER-IP` of a headless Service is `None`.
- Both have `d` and `y`; the states are the shared In-table states. At 120×36 every column fits; at 80×24 columns are hidden from the right and the `→` line names them.

### Workloads: Jobs and CronJobs

**Approved 2026-12-20:** the user left the choice to Claude, who approved it and chose live `DURATION` and `LAST SCHEDULE` cells. Headers and sample data read from `kubectl --context kind-k8rs get jobs,cronjobs -A` on 2026-12-20; STATUS strings from kubectl v1.37.0 `pkg/printers/internalversion/printers.go` (`printJob` line 1293, `printCronJob` line 1357).

| Kind | Columns, as `kubectl get <kind> -A` | `$` line |
|---|---|---|
| Jobs | `NAMESPACE` `NAME` `STATUS` `COMPLETIONS` `DURATION` `AGE` | `kubectl get jobs -A` |
| CronJobs | `NAMESPACE` `NAME` `SCHEDULE` `TIMEZONE` `SUSPEND` `ACTIVE` `LAST SCHEDULE` `AGE` | `kubectl get cronjobs -A` |

- Job `STATUS` is the first that holds, a condition counting only when its status is `True`: `Complete`, `Failed`, `Terminating` (the object has a deletion timestamp), `Suspended`, `FailureTarget`, `SuccessCriteriaMet`, else `Running`. Its colour is the mark's.
- `COMPLETIONS` is `succeeded/completions`; with no `completions` set, `succeeded/1`, or `succeeded/1 of N` when `parallelism` is above 1.
- `DURATION` is empty until the Job has started, then `completionTime − startTime`, or `now − startTime` while there is no completion time. A Failed Job has none, so `lab/broken-job` keeps counting, exactly as kubectl shows it.
- CronJob `TIMEZONE` is `spec.timeZone` or `<none>`; `SUSPEND` is `True`, `False` or `<unset>`; `ACTIVE` is the number of running Jobs; `LAST SCHEDULE` is the age of `status.lastScheduleTime`, or `<none>`. A suspended CronJob has its `SUSPEND` cell in the warn colour.
- **Live cells.** `DURATION` (while it has no completion time) and `LAST SCHEDULE` are ages, so like `AGE` they are drawn from a timestamp at draw time and never go stale between watch events.
- Both have `d` and `y`. Their `$` lines in the detail views are `kubectl describe job <name> -n <ns>` / `kubectl get job <name> -n <ns> -o yaml` and the CronJob equivalents. The Jobs table's `$` line is `kubectl get jobs -A`; `l` is not offered (see Detail views).
- At 120×36 every column fits. At 80×24 columns that do not fit are hidden from the right, and the `→` line names them.

### Workloads: HorizontalPodAutoscalers

**Approved 2026-12-20:** the user approved the text. Headers and sample data read from `kubectl --context kind-k8rs get hpa -A` on 2026-12-20; the `TARGETS` format from kubectl v1.37.0 `pkg/printers/internalversion/printers.go` (`formatHPAMetrics` line 2543, `printHorizontalPodAutoscaler` line 2644).

| Kind | Columns, as `kubectl get horizontalpodautoscalers -A` | `$` line |
|---|---|---|
| HorizontalPodAutoscalers | `NAMESPACE` `NAME` `REFERENCE` `TARGETS` `MINPODS` `MAXPODS` `REPLICAS` `AGE` | `kubectl get horizontalpodautoscalers -A` |

- `REFERENCE` is the scale target's `kind/name`. `MINPODS` is `<unset>` when `minReplicas` is missing. `REPLICAS` is `status.currentReplicas`.
- `TARGETS` is built as kubectl does, one entry per metric: a `Resource` metric prints `cpu: <current>/<target>`, with `<current>` as `<unknown>` until the status has it and the target as `50%`, `<auto>` when no utilization is set, or the average value (`cpu: 100m/200m`). At most two entries, then `+ N more...`; no metrics prints `<none>`. `Pods`, `Object` and `External` print no name: `50m/100m`, and `50m/100m (avg)` for an `Object` or `External` metric with an average target. `<nil>` stands for a current value that the status lacks although it has the metric, as kubectl prints it (`<nil>/2k`); a metric type this version does not know prints `<unknown type>`.
- A `TARGETS` cell that contains `<unknown>` or `<nil>` is in the warn colour: `lab/web` shows it, because kind has no metrics server.
- Both `d` and `y`. `$` lines in the detail views: `kubectl describe horizontalpodautoscaler <name> -n <ns>` / `kubectl get horizontalpodautoscaler <name> -n <ns> -o yaml`.
- Describe rows: `Reference`, `Metrics` (current / target, one metric a line), `Min replicas`, `Max replicas`, `Replicas` (current · desired); sections `Conditions` (`ScalingActive=False` is `×`, but `·` when the target is scaled to zero; `ScalingLimited=True` is `×` at the maximum, and `·` at the minimum and while it scales in steps; `AbleToScale=True` is `✓`) and Events.
- At 120×36 every column fits. At 80×24 columns are hidden from the right, never `AGE`, and the `→` line names them.

### Storage: PersistentVolumeClaims, PersistentVolumes, StorageClasses

**Approved 2026-12-23:** the user approved the text, with every annotated default StorageClass marked and `Used By` left out. Headers and sample data read from `kubectl --context kind-k8rs get pvc -A`, `get pv` and `get storageclass` on 2026-12-23; the cell rules from kubectl v1.37.0 `pkg/printers/internalversion/printers.go` (`printPersistentVolume` line 2130, `printPersistentVolumeClaim` line 2180, `printStorageClassInternal` line 2719).

| Kind | Columns, as `kubectl get <kind>` | `$` line |
|---|---|---|
| PersistentVolumeClaims | `NAMESPACE` `NAME` `STATUS` `VOLUME` `CAPACITY` `ACCESS MODES` `STORAGECLASS` `VOLUMEATTRIBUTESCLASS` `AGE` | `kubectl get persistentvolumeclaims -A` |
| PersistentVolumes | `NAME` `CAPACITY` `ACCESS MODES` `RECLAIM POLICY` `STATUS` `CLAIM` `STORAGECLASS` `VOLUMEATTRIBUTESCLASS` `REASON` `AGE` | `kubectl get persistentvolumes` |
| StorageClasses | `NAME` `PROVISIONER` `RECLAIMPOLICY` `VOLUMEBINDINGMODE` `ALLOWVOLUMEEXPANSION` `AGE` | `kubectl get storageclasses` |

- `STATUS` is the phase, or `Terminating` when the object has a deletion timestamp. Its colour is the mark's; a volume still `Pending` is `◷` like a claim.
- `ACCESS MODES` are the short forms `RWO` `ROX` `RWX` `RWOP`, in that order, without duplicates, joined with `,`. A claim's `CAPACITY` and `ACCESS MODES` come from its status and are empty until it has a volume.
- `CLAIM` is `namespace/name`, empty without a claim. `STORAGECLASS` is the `volume.beta.kubernetes.io/storage-class` annotation when present, else the spec's class. `VOLUMEATTRIBUTESCLASS` is `<unset>` when missing.
- A StorageClass annotated as the default has ` (default)` after its name. With more than one annotated, kubectl marks only the newest; k8rs marks each, so a doubled default is visible. Missing fields read as kubectl prints them: `Delete`, `Immediate`, `false`.
- PersistentVolumeClaims have `d` and `y`; PersistentVolumes and StorageClasses are cluster-wide and have `y` only, so `Enter` opens the YAML, `d` does nothing and the key line leaves it out.
- Describe rows for a claim: `StorageClass`, `Status`, `Volume`, `Capacity`, `Access modes`, `Volume mode`; sections `Conditions` and Events. `Unused` is `✓` when `False` and `·` when no pod uses the claim (user, 2027-01-01). `FileSystemResizePending` (a pod must be restarted), `ControllerResizeError`, `NodeResizeError` and `ModifyVolumeError` are `×` when `True` and `✓` when `False`; every other condition, such as `Resizing`, has the neutral mark (see Pod sections). Before Events stands `Used by`, as under ConfigMaps below; `kubectl describe pvc` prints the same pods as `Used By` (read live, client v1.37.4, 2026-12-29).
- Columns that do not fit are hidden from the right, never `AGE`, and the `→` line names them.

### Network: Ingresses and IngressClasses

**Approved 2026-12-23:** the user approved the text, with `ADDRESS` shown whole and `Backend` as the describe label. Headers and sample data read from `kubectl --context kind-k8rs get ingress -A` and `get ingressclass` on 2026-12-23; the cell rules from kubectl v1.37.0 `pkg/printers/internalversion/printers.go` (`formatHosts` line 1492, `formatPorts` line 1514, `printIngress` line 1521, `printIngressClass` line 1569).

| Kind | Columns, as `kubectl get <kind>` | `$` line |
|---|---|---|
| Ingresses | `NAMESPACE` `NAME` `CLASS` `HOSTS` `ADDRESS` `PORTS` `AGE` | `kubectl get ingresses -A` |
| IngressClasses | `NAME` `CONTROLLER` `PARAMETERS` `AGE` | `kubectl get ingressclasses` |

- `CLASS` is `spec.ingressClassName`, or `<none>`. `HOSTS` is the first three rule hosts joined with `,`, then ` + N more...` as kubectl counts it, or `*` when no rule names a host. `PORTS` is `80`, or `80, 443` when the Ingress has a TLS entry; kubectl does not look further, and neither does k8rs.
- `ADDRESS` is the load balancer's IPs or hostnames, sorted, without duplicates, joined with `,`; it stays empty until a controller sets it, as on kind. kubectl cuts it at 16 characters; k8rs shows it whole, as it does a Service's `EXTERNAL-IP`.
- `PARAMETERS` is `Kind.group/name` (`Kind/name` without a group), or `<none>`. An IngressClass annotated as the default has ` (default)` after its name, every one of them when there is more than one, as with StorageClasses.
- Ingresses have `d` and `y`; IngressClasses are cluster-wide and have `y` only, so `Enter` opens the YAML and `d` does nothing there. kind has no IngressClass, so its table shows the empty state: `No ingressclasses in this cluster.`
- Describe rows for an Ingress: `Class`, `Address`, `Backend` (the default backend), each `none` when missing; sections `Rules` (one line per host and path, `host/path → service:port`, `*` for no host; a resource backend reads `Kind/name`, or `Kind.group/name` outside the core group; a path with a space, a `"` or a `→` is in quotes, so it never reads as a target, and one too long for the line ends in `…` before the `→`: `a.example"/a → web:80, x" → real:80`, **added 2026-12-30, user to review**), `TLS` (`secret name → hosts`, only when set) and Events. Only the Secret's name is shown; no Secret is read. kubectl also looks up each Service and prints `not found`; k8rs leaves that to the Waste report (Phase 5).
- Columns that do not fit are hidden from the right, never `AGE`, and the `→` line names them.

Describe of `lab/dead-end`:

```text
╭─ Ingress · lab/dead-end · describe ──────────────────────────────────────────────────────────────────────────────────╮
│  Name          dead-end                                                                                              │
│  Namespace     lab                                                                                                   │
│  Created       2026-12-20 09:37 UTC (3d10h ago)                                                                      │
│  Class         none                                                                                                  │
│  Address       none                                                                                                  │
│  Backend       none                                                                                                  │
│                                                                                                                      │
│  Rules                                                                                                               │
│    */missing → nothing-here:80                                                                                       │
│    */orphan → orphan:80                                                                                              │
│                                                                                                                      │
│  Events  none                                                                                                        │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 $ kubectl describe ingress dead-end -n lab                                                              kubectl parity
```

### Network: NetworkPolicies

**Approved 2026-12-23:** the user approved the text as drafted. Header and sample row read from `kubectl --context kind-k8rs get networkpolicy -A` on 2026-12-23; the cell rule from kubectl v1.37.0 `pkg/printers/internalversion/printers.go` (`printNetworkPolicy` line 2695), the describe facts from `kubectl/pkg/describe/describe.go` (`describeNetworkPolicySpec` line 4401).

| Kind | Columns, as `kubectl get <kind>` | `$` line |
|---|---|---|
| NetworkPolicies | `NAMESPACE` `NAME` `POD-SELECTOR` `AGE` | `kubectl get networkpolicies -A` |

- `POD-SELECTOR` is the selector as kubectl prints it. An empty selector prints `<none>`, although it selects every pod in the namespace; the describe view says so in words.
- NetworkPolicies have `d` and `y`; the states are the shared In-table states (`No networkpolicies in any namespace.`).
- Describe rows: `Applies to` (`pods <selector>`, or `all pods in the namespace`) and `Policy types`. A policy without `policyTypes` gets the API's default: Ingress, plus Egress when it has egress rules.
- Two sections, always both: `Ingress (incoming)` and `Egress (outgoing)`. A direction that is not in the policy types reads `not affected by this policy`; one that is, but has no rule, reads `this policy allows nothing`. The text never says "blocked", because another policy may allow the same traffic.
- One line per source or destination, `from <peer> · <ports>` or `to <peer> · <ports>`; lines are alternatives. A line that does not fit 80 columns goes on in a deeper line, at any terminal width, so its ports are not cut off; past 400 characters it ends in `…` and `y` shows the whole rule. A peer is `anywhere`, `pods <selector> in the namespace`, `all pods in namespaces <selector>`, `pods <selector> in namespaces <selector>` (both must match; an empty selector reads `all pods` / `all namespaces`), or `<cidr>` with `except <cidr>, …`.
- Ports are `port/protocol`, `from-to/protocol` for a range, the name for a named port, `all TCP ports` for a protocol without a port, and `all ports` when the rule names none. The protocol is TCP when missing.

Describe of `lab/web-allow-all`:

```text
╭─ NetworkPolicy · lab/web-allow-all · describe ───────────────────────────────────────────────────────────────────────╮
│  Name          web-allow-all                                                                                         │
│  Namespace     lab                                                                                                   │
│  Created       2026-12-20 09:37 UTC (3d10h ago)                                                                      │
│  Applies to    pods app=web                                                                                          │
│  Policy types  Ingress                                                                                               │
│                                                                                                                      │
│  Ingress (incoming)                                                                                                  │
│    from anywhere · all ports                                                                                         │
│                                                                                                                      │
│  Egress (outgoing)                                                                                                   │
│    not affected by this policy                                                                                       │
│                                                                                                                      │
│  Events  none                                                                                                        │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 $ kubectl describe networkpolicy web-allow-all -n lab                                                  kubectl parity
```

Describe of a policy with the other line forms (made-up sample):

```text
╭─ NetworkPolicy · shop/api · describe ────────────────────────────────────────────────────────────────────────────────╮
│  Name          api                                                                                                   │
│  Namespace     shop                                                                                                  │
│  Created       2026-12-20 09:37 UTC (3d10h ago)                                                                      │
│  Applies to    all pods in the namespace                                                                             │
│  Policy types  Ingress, Egress                                                                                       │
│                                                                                                                      │
│  Ingress (incoming)                                                                                                  │
│    this policy allows nothing                                                                                        │
│                                                                                                                      │
│  Egress (outgoing)                                                                                                   │
│    to pods app=db in the namespace · 5432/TCP                                                                        │
│    to all pods in namespaces team=data · 8000-8100/TCP, http/TCP                                                     │
│    to pods k8s-app=kube-dns in all namespaces · 53/UDP, 53/TCP                                                       │
│    to 10.0.0.0/8 except 10.1.0.0/16, 10.2.0.0/16 · all TCP ports                                                     │
│                                                                                                                      │
│  Events  none                                                                                                        │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 $ kubectl describe networkpolicy api -n shop                                                           kubectl parity
```

A rule wider than 80 columns (80×24, made-up sample):

```text
│  Egress (outgoing)                                                           │
│    to pods k8s-app=kube-dns in namespaces                                    │
│      kubernetes.io/metadata.name=kube-system · 53/UDP, 53/TCP                │
```

### Network: GatewayClasses, Gateways and HTTPRoutes

**Approved 2026-12-24:** the user approved the text. Columns read from the CRDs' printer columns (Gateway API v1.7.1) and from `kubectl --context kind-k8rs get gatewayclass`, `get gateway -A` and `get httproute -A` on 2026-12-24, with filled cells from a temporary Gateway and HTTPRoute.

| Kind | Columns, as `kubectl get <kind>` | `$` line |
|---|---|---|
| GatewayClasses | `NAME` `CONTROLLER` `ACCEPTED` `AGE` | `kubectl get gatewayclasses` |
| Gateways | `NAMESPACE` `NAME` `CLASS` `ADDRESS` `PROGRAMMED` `AGE` | `kubectl get gateways -A` |
| HTTPRoutes | `NAMESPACE` `NAME` `HOSTNAMES` `AGE` | `kubectl get httproutes -A` |

- `ACCEPTED` and `PROGRAMMED` are `True`, `False` or `Unknown`, in the colour of the mark, and empty when the object has no such condition. A new object is `Unknown` until a controller answers; `kind-k8rs` has no controller, so it stays so there.
- `HOSTNAMES` is the list as kubectl prints it, `["shop.example.com","www.example.com"]`, and empty without one. `ADDRESS` has every address joined with `,`; kubectl shows only the first.
- At 80 columns the Network sub-tabs read `Services Ingresses IngressClasses netpol gc Gateways HTTPRoutes`; the table title still has the full name.
- A cluster without Gateway API shows the shared "Not installed" block.
- `Waiting for an address` is `Programmed=False` with the reason `AddressNotAssigned`; any other `False` is `×`. A message is the controller's own text, else the reason. An HTTPRoute takes the worst answer of the Gateways it names. One that has more than one parent is named by the first and `and 1 more`.
- The user left the choice of these to Claude (2026-12-24): what still works in part is `◷`, not `✓`. An answer whose `observedGeneration` is older than the object's `generation` is "Changed since its controller last answered."; its line in the describe view ends in `(before the last change)`, and the table cell stays as kubectl prints it. `PartiallyInvalid` is "Part of it is not valid", because a controller either drops some rules or goes on with the last good version.
- `useDefaultGateways` (experimental channel only) is not read: a route that relies on it reads as naming no Gateway.
- All three have `d` and `y`. In Conditions, `Unknown` is `◷`, not `×`; a type that is not known has the neutral mark. A listener's own conditions are shown under it only when something is wrong or the type is not known.
- A certificate is shown by its Secret's name; no Secret is read. One in another namespace than the Gateway's is written with it, and one that is no Secret with its kind, as the targets of a route are: `certificate own-tls, shop/web-tls, Cert issued` (**added 2026-12-30 in an unattended run, user to review**). A certificate or a route target of another API group than the core one is written with its kind and the group, as kubectl names a kind of a group, also when the kind is the usual one or is left out: `certificate Secret.example.io web-tls`, `Service.example.io shop/web:80`, in the describe rows and under `Sends to` (user, 2026-12-30; **the wording here was added 2026-12-30 in an unattended run, user to review**). With no group or an empty one nothing changes. The API server checks the group, so it holds no hidden character (server dry-run on `kind-k8rs`, 2026-12-30). A parent of a route of another API group than the Gateway API's is written the same way, under `Attached to`, in the describe rows and in the sentence: `Gateway.networking.istio.io lab/front`, so a route that names it and the Gateway `lab/front` shows both. One of the Gateway API group, of the core group (`Service lab/web`) or with no group is written without it (user, 2026-12-30; **the wording here was added 2026-12-30 in an unattended run, user to review**). k8rs does not check that the Gateway or Service a route names exists.
- The name of a certificate, a target or a parent with a space, a comma, a `"`, a `/` or a `:` is in quotes, and so is the one of an Ingress backend, so it never reads as a second one or as one of another namespace, kind, group or port: `certificate "infra/web-tls"` is a Secret of the Gateway's own namespace, `Sends to: "a, web:80"` is one target, `Bucket/"a, web:80"` one backend. The group of such a backend stands behind its kind, `Bucket.example.io/a`, so those of two groups are two. A space at an end of the name is written out after its namespace or kind too: `infra/\u{20}web-tls`. **Added 2026-12-30, user to review.**
- An HTTPRoute can hold header values, a token among them. The describe view names only the header or the query parameter, never its value. The YAML view hides the values matched on and the values that filters set or add, until `v`. So does what follows the `?` of a path that a redirect or rewrite sets, and the values of a listener's TLS options.
- An HTTPRoute rule is one line per match: method, path (`/api and below`, `exactly /login`, `matching <regex>`; in quotes with a space, a `"` or a `→`, as for an Ingress; a name in quotes that fits in a line is never broken, a longer one goes on two columns deeper, broken by width alone), headers and query parameters, then `→` and where it goes; a weight is shown when there is more than one target, or when it is 0 (then the target gets no traffic and is not under `Sends to`); filters are named after `·`. A Service in another namespace is written `shop/web:80`.

Describe of the GatewayClass `k8rs-none`:

```text
╭─ GatewayClass · k8rs-none · describe ────────────────────────────────────────────────────────────────────────────────╮
│  Name          k8rs-none                                                                                             │
│  Created       2026-12-20 09:37 UTC (4d2h ago)                                                                       │
│  Controller    k8rs.test/no-controller                                                                               │
│  Parameters    none                                                                                                  │
│                                                                                                                      │
│  Conditions                                                                                                          │
│    ◷ Accepted  Waiting for controller                                                                                │
│                                                                                                                      │
│  Events  none                                                                                                        │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 $ kubectl describe gatewayclass k8rs-none                                                                kubectl parity
```

Describe of the Gateway `lab/front`:

```text
╭─ Gateway · lab/front · describe ─────────────────────────────────────────────────────────────────────────────────────╮
│  Name          front                                                                                                 │
│  Namespace     lab                                                                                                   │
│  Created       2026-12-20 09:37 UTC (4d2h ago)                                                                       │
│  Class         k8rs-none                                                                                             │
│  Address       none                                                                                                  │
│                                                                                                                      │
│  Listeners                                                                                                           │
│    http · HTTP on port 80 · any host · routes from its own namespace                                                 │
│                                                                                                                      │
│  Conditions                                                                                                          │
│    ◷ Accepted    Waiting for controller                                                                              │
│    ◷ Programmed  Waiting for controller                                                                              │
│                                                                                                                      │
│  Events  none                                                                                                        │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 $ kubectl describe gateway front -n lab                                                                  kubectl parity
```

Describe of an HTTPRoute with the other line forms (made-up sample; `lab/front` has one rule, `/ and below → orphan:80`, and `no answer yet` under Attached to):

```text
╭─ HTTPRoute · shop/web · describe ────────────────────────────────────────────────────────────────────────────────────╮
│  Name          web                                                                                                   │
│  Namespace     shop                                                                                                  │
│  Created       2026-12-20 09:37 UTC (4d2h ago)                                                                       │
│  Hostnames     shop.example.com, www.example.com                                                                     │
│                                                                                                                      │
│  Attached to                                                                                                         │
│    Gateway infra/public · listener https                                                                             │
│      ✓ Accepted                                                                                                      │
│      × ResolvedRefs  backend Service web-v2 not found                                                                │
│    Gateway infra/internal                                                                                            │
│      ◷ no answer yet                                                                                                 │
│                                                                                                                      │
│  Rules                                                                                                               │
│    GET exactly /login · header x-env → login:80                                                                      │
│    /api and below → web:80 (weight 9), web-v2:80 (weight 1)                                                          │
│    /old and below → no target · RequestRedirect                                                                      │
│                                                                                                                      │
│  Events  none                                                                                                        │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 $ kubectl describe httproute web -n shop                                                                 kubectl parity
```

### Config: ConfigMaps

**Approved 2026-12-24:** the user approved the text. Header and sample row read from `kubectl --context kind-k8rs get cm -n lab`, the order of the keys from `kubectl describe cm`.

| Kind | Columns, as `kubectl get <kind>` | `$` line |
|---|---|---|
| ConfigMaps | `NAMESPACE` `NAME` `DATA` `AGE` | `kubectl get configmaps -A` |

- `DATA` is the number of keys, `data` and `binaryData` together. ConfigMaps have `d` and `y`; `v` works in the YAML view.
- Describe rows: `Can change` (`no` when the ConfigMap is `immutable`); sections `Data`, `Used by` and Events. `Data` has one line per key with its size in bytes (`1 byte`), ` · binary` after a `binaryData` key, whose size is that of the decoded value; a key name longer than 50 characters ends in `…`, so its size stays on the line; without a key it reads `no keys`. kubectl prints the values here; k8rs never does, and the open view does not hold them.
- `Used by` (ConfigMaps and PersistentVolumeClaims) names the pods of the namespace that use the object, in order, at most 20, then `+12 more`; without one it reads `no pod right now`. Finished pods count, a workload scaled to zero does not. A ConfigMap is used through a volume, a projected volume, `envFrom` or `env`, in any container; a claim through a volume, also the one Kubernetes makes for a generic ephemeral volume. The section is left out while the pod list cannot speak for the namespace, and when nothing matches while that list is out of date. `kubectl describe configmap` has no such list (read live, 2026-12-29).

Describe of `lab/app-settings`:

```text
╭─ ConfigMap · lab/app-settings · describe ────────────────────────────────────────────────────────────────────────────╮
│  Name          app-settings                                                                                          │
│  Namespace     lab                                                                                                   │
│  Created       2026-12-20 09:37 UTC (3d20h ago)                                                                      │
│  Can change    yes                                                                                                   │
│                                                                                                                      │
│  Data                                                                                                                │
│    greeting  16 bytes                                                                                                │
│                                                                                                                      │
│  Used by                                                                                                             │
│    no pod right now                                                                                                  │
│                                                                                                                      │
│  Events  none                                                                                                        │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 $ kubectl describe configmap app-settings -n lab                                                       kubectl parity
```

### Access: ServiceAccounts

**Approved 2026-12-24:** the user approved the text. Header read from `kubectl --context kind-k8rs get sa -A` (client v1.37.4, server v1.37.0) on 2026-12-24.

| Kind | Columns, as `kubectl get <kind>` | `$` line |
|---|---|---|
| ServiceAccounts | `NAMESPACE` `NAME` `AGE` | `kubectl get serviceaccounts -A` |

- There is no `SECRETS` column: kubectl no longer prints one. The number is a fact of the row summary.
- List only: `d`, `y` and `Enter` do nothing and the key line names none of them. `n` and `/` work.
- What an account may do is not shown: asking the API server for it is a create call.

### Access: Roles and RoleBindings

**Approved 2026-12-24:** the user approved the text. Headers read from `kubectl --context kind-k8rs get role -A` and `get rolebinding -A` (server v1.37.0) on 2026-12-24.

| Kind | Columns, as `kubectl get <kind> -A` | `$` line |
|---|---|---|
| Roles | `NAMESPACE` `NAME` `CREATED AT` | `kubectl get roles -A` |
| RoleBindings | `NAMESPACE` `NAME` `ROLE` `AGE` | `kubectl get rolebindings -A` |

- `CREATED AT` is the creation time as kubectl prints it (`2026-12-20T09:37:49Z`): kubectl has no `AGE` for Roles. It is the last column, so it is always kept, as `AGE` is.
- `ROLE` is `Role/<name>` or `ClusterRole/<name>`. Where it does not fit it is hidden, and the sentence still names the role. In the sentence and in the row `Role` under it a name ends in `…` at about 120 characters.
- A rule reads `<verbs> on <resources>`, then ` named <names>` when it is limited to some objects. A resource outside the core group is written `leases.coordination.k8s.io`, and a part of one `deployments.apps/scale`, as `kubectl describe role` does. The verb `*` reads `every action`; the resource `*` reads `every resource`, with ` in <group>` unless the group is `*` (`in the core group` for the empty one).
- A verb, group, resource, address or object name with a space, a comma or a `"` is in quotes, so it never reads as the words for a wildcard, as a list or as a limit: `Allows "every action" on "every resource".`, `get on pods named "a, b"`. A resource and its part are quoted each on its own, and a group also for a `/` or a `:`: `deployments."apps/scale"`. A quoted name that is cut ends in `…"`. In quotes a `"` is written `\"` and a `\` `\\`; no real name has any of these. **Added 2026-12-30, user to review.**
- A list of verbs, resources, object names or accounts stops at about 120 characters with `, …`, so a long one never pushes ` named <names>` out of the text.
- An account in a sentence is `lab/limited`, a user `user jane`, a group `group system:nodes`. With several, the sentence names the first in the object's order and counts the rest.
- The name of a user, group, account or role of a binding with a space, a comma or a `"` is in quotes, in the sentence and in the facts, so it never reads as several or as words of ours: `group "Domain Admins" gets what Role r allows`, `Users: "jane, bob"`. An account and its namespace are quoted each on its own, also for a `/` or a `:`. The pull secrets of a ServiceAccount are the same: `Pull secrets: "a, b", c`. A user, a group or a pull secret named `none` reads `"none"`, so it is not taken for an empty list. **Approved 2026-12-30:** the user chose quotes everywhere, also for a real group with a space.
- A resource with a `.` in its own name, or one that starts with `/`, is in quotes: `"deployments.apps"` is a resource of the core group and allows nothing real, `deployments.apps` are the Deployments; `"/healthz"` is a resource, `/healthz` an address. **Added 2026-12-30, user to review.**
- k8rs does not check that the role a binding names exists.
- List only: `d`, `y` and `Enter` do nothing and the key line names none of them. `n` and `/` work.

### Access: ClusterRoles and ClusterRoleBindings

**Approved 2026-12-24:** the user approved the text. Headers read from `kubectl --context kind-k8rs get clusterrole` and `get clusterrolebinding` (server v1.37.0) on 2026-12-24.

| Kind | Columns, as `kubectl get <kind>` | `$` line |
|---|---|---|
| ClusterRoles | `NAME` `CREATED AT` | `kubectl get clusterroles` |
| ClusterRoleBindings | `NAME` `ROLE` `AGE` | `kubectl get clusterrolebindings` |

- Both are cluster-wide. Rules, accounts and `CREATED AT` read as under Roles and RoleBindings.
- A ClusterRole can also allow addresses of the API server (`nonResourceURLs`). They are listed as they are, `/api/*` included; `*` alone reads `every URL`. One that does not start with `/`, or that is in quotes, has the word before it, so it never reads as a resource: `URL secrets`, `URL "/a b"` (**added 2026-12-30, user to review**).
- `ROLE` is hidden below 162 columns on `kind-k8rs`, where a name takes up to 69 characters and a role up to 81; the sentence and the Role fact name the role.
- That `admin`, `edit` and `view` collect their rules from other ClusterRoles (`aggregationRule`) is not shown; the collected rules are.
- List only: `n`, `d`, `y` and `Enter` do nothing and the key line names none of them. `/` works.

### Events: the full list

**Approved 2026-12-20:** the user chose kubectl's order for events without `lastTimestamp` and approved the rest. Headers and rows read from `kubectl --context kind-k8rs get events -A --sort-by=.lastTimestamp` on 2026-12-20.

| Kind | Columns, as `kubectl get events -A` | `$` line |
|---|---|---|
| Events | `NAMESPACE` `LAST SEEN` `TYPE` `REASON` `OBJECT` `MESSAGE` | `kubectl get events -A --sort-by=.lastTimestamp`, or `-n <ns>` |

- **Order.** Oldest first, as kubectl prints it, and the table opens with the last row selected, so the newest events are on screen. `LAST SEEN` is the age of the event's last time (`event_time`), drawn at draw time like `AGE`.
- **Events without `lastTimestamp`.** Events from newer emitters (`eventTime` only) have no `lastTimestamp`. kubectl sorts them first and does not look at `eventTime`, and their order among themselves is not defined (checked on kind-k8rs: no event without one comes after one with); k8rs puts them first too, by namespace and name. On `kind-k8rs` that is most events: they come before the ones with a `lastTimestamp`, and their `LAST SEEN` still shows their real age.
- **Rows.** `OBJECT` is `kind/name` in lower case (`pod/crash`), cut at 30 characters with `…`. `Warning` is in the warn colour, the word always there. `MESSAGE` is its first line; it takes the room the other columns leave and is cut with `…`. Columns that do not fit are hidden from the right as everywhere, so at 80×24 `OBJECT` is hidden; the `→` line names it. What follows the `?` of an address in the message, and a command it repeats, is always `…`, as in every message in Problems and in the sentence of an HPA, here, in the sentence of the row and in the popup (user, 2026-12-24).
- **The watch.** All event types, opened only while Events is the selected kind, the newest 1000 kept. The Problems tab's Warning watch is separate.
- **`Enter`** opens a popup with the whole message, control characters stripped and cut at 4096 bytes with `…`, plus namespace, last seen, type, reason, object, count and source (`reportingComponent`, else `source.component`). It may cover the sub-tab rows, so a long message has room at 80×24. `Esc` closes it.
- Denied (403): the shared block under In-table states (`You may not list events in all namespaces`), as the other kinds.

The popup (`Enter`), 80×24. Its lines break at the width, also inside a word. A long value above the message goes on under itself, 11 columns in, so its next line never reads as another field (**added 2026-12-30, user to review**). The message keeps the full width, under a row `Message` of its own: what stands below that row is the message, also a line that looks like a field (user, 2026-12-30):

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
  Workloads   Network   Storage   Config   Access   Events
 ‹Events›
╭─ Events · ev · all namespaces · 27 ──────────────────────────────────────────╮
│ ╭─ Event · init-crash.18f430e859ed7f8f ────────────────────────────────────╮ ▲
│ │Namespace  lab                                                            │…║
│ │Last seen  0s                                                             │f║
│ │Type       Warning                                                        │…║
│ │Reason     BackOff                                                        │…║
│ │Object     pod/init-crash                                                 │…║
│ │Count      256                                                            │…║
│ │From       kubelet                                                        │…█
│ │Message                                                                   │…█
│▶│Back-off restarting failed container init in pod init-crash_lab(054787fc-4│…█
│ │524-41f6-8543-02cbdc482ea2)                                               │ ▼
╰─╰────────────────────────────────────────────────────────────── esc close ─╯─╯
╭─ lab/init-crash.18f430e859ed7f8f ────────────────────────────────────────────╮
│  ◷ Back-off restarting failed container init in pod init-crash_lab(054787f…  │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get events -A --sort-by=.lastTimestamp                kubectl parity
  esc close  ? help  q quit
```

### Detail views (`d`, `y`)

`d` (describe) and `y` (YAML) replace the body under the tab bar; the tab bar, the `$` line and the key line stay. `Enter` in a Resources table does the same as `d` where the kind has `d`, else `y` where it has `y`, else nothing. `Esc` closes the view only and returns to the table with the same row selected; an active table filter stays as it was. `l` is never offered in Resources: a Job's describe names its pods, and its `$` line shows `kubectl logs job/<j>`. The list watch keeps running underneath. If the object is deleted, the view keeps its last content and the title ends with `· deleted`. A hint is drawn only for keys the kind has. `Enter` on Nodes and Pods still opens the popup.

The describe text is k8rs's own, in plain language: facts first, conditions with `✓` / `×`, then events. It is not `kubectl describe`'s output, but the `$` line names that command.

What each describe shows, after the name, namespace, created time and labels (**approved 2026-12-19**: a Deployment has no ReplicaSet row, because that needs a second watch per Deployment):

| Kind | Rows | Sections |
|---|---|---|
| Deployment | `Selector`, `Replicas` (wanted · updated · ready · available), `Strategy` | `Pod template`, `Conditions` (`ReplicaFailure` is `×` when true; a paused rollout is `· Progressing  Unknown · Deployment is paused`), Events |
| StatefulSet | `Selector`, `Replicas` (wanted · current · updated · ready), `Strategy`, `Service` | `Pod template`, `Conditions` when the object has them, Events |
| DaemonSet | `Selector`, `Nodes` (wanted · running · ready · updated · available), `Misscheduled` only when above 0, `Node selector`, `Strategy` | `Pod template`, `Conditions` when the object has them, Events |
| Job | `Selector`, `Completions` (succeeded · wanted), `Parallelism`, `Backoff limit`, `Pods` (active · succeeded · failed), `Suspended` only when true | `Pods` (the names of the Job's pods from the pod watch, found by controller owner uid, or `none`; the section is left out when the pod list cannot say), `Pod template`, `Conditions` (`Failed` and `FailureTarget` are `×` when true), Events |
| CronJob | `Schedule`, `Time zone` when set, `Suspended`, `Concurrency`, `Active jobs` (names), `Last schedule`, `History kept` (successful · failed) | `Pod template` (the Job template's), `Conditions` when the object has them, Events |
| Service | `Type`, `Selector`, `Cluster IP`, `External IP`, `Affinity` | `Ports` (`name   port/protocol → target port`, with `node port N` when set), Events |

**Long describe text** (user, 2026-12-24; the two lines marked † were added by Claude). In every describe view, pods and nodes included:

- A condition that does not fit 80 columns goes on in lines that start deeper than the condition's name. So does a pod's "What it means". They break at spaces, at any terminal width, like the rules of a NetworkPolicy.
- The lines that go on keep the colour of the first: error for `×`, warn for `◷`.
- `Hostnames` and `Address` (Gateway, HTTPRoute, Ingress) go on under the column of their value.
- `Metrics` of an HPA has one metric a line; a metric that does not fit goes on two columns deeper than the column of its value, and breaks by width, not at spaces. Only the resource name is cut at 400 characters, so the value after it stays. After 20 metrics: `+N more`. **Added 2026-12-30, user to review.**
- † The `✓` conditions a pod lists side by side go on the same way; a `✓` is never parted from its name.
- † What follows the `?` of an address in a condition, and a command it repeats, is always `…`, as in the Events table.
- Past 400 characters the text ends in `…`; `y` shows the whole.
- A row is cut at 400 characters as a whole and then ends in `…`, also when a name stands after other text in it: `Container   c   <image>`, `c   <image>   requests …` of a pod, where the cut can take the resources, and a rule of an Ingress. A row of 400 characters or fewer stays as it is. The same holds for `Labels`, a selector, `External IP` of a Service, the title and the cells of the Events table, and for every table cell. Only a name, a namespace, and the node and the account of a pod are cut without the mark, because a key or a command is made of them. **Added 2026-12-30, user to review.**
- Every other row (`Labels`, `Annotation`, …) and the Events table are still cut with `…`.

An HTTPRoute at 80 columns (made-up sample):

```text
╭─ HTTPRoute · shop/web · describe ────────────────────────────────────────────╮
│  Name          web                                                           │
│  Hostnames     shop.example.com, www.example.com, checkout.shop.example.com, │
│                api.shop.example.com, static.shop.example.com                 │
│                                                                              │
│  Attached to                                                                 │
│    Gateway infra/public · listener https                                     │
│      ✓ Accepted                                                              │
│      × ResolvedRefs  Service shop/web-v2 not found: the route sends 1 of 10  │
│          requests to it, and those are answered with 500 until a Service     │
│          with that name exists                                               │
│    Gateway infra/internal                                                    │
│      ◷ no answer yet                                                         │
╰──────────────────────────────────────────────────────────────────────────────╯
```

The pod template names each container and its image and sizes; env names and values are never read, and the YAML view hides env values, commands and arguments like a pod's (`v` reveals).

Describe view entered from Resources (`d` or `Enter` on `web` in Deployments), 120×36. It replaces the body under the tab bar; `Esc` returns to the table with the same row selected:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Deployment · demo/web · describe ───────────────────────────────────────────────────────────────────────────────────╮
│  Name          web                                                                                                   │
│  Namespace     demo                                                                                                  │
│  Created       2026-12-16 21:50 UTC (14m ago)                                                                        │
│  Selector      app=web                                                                                               │
│  Replicas      2 wanted · 2 updated · 2 ready · 2 available                                                          │
│  Strategy      RollingUpdate · at most 25% unavailable, 25% extra                                                    │
│  Annotation    deployment.kubernetes.io/revision=1                                                                   │
│                                                                                                                      │
│  Pod template                                                                                                        │
│    Container   web   busybox:1.36.1                                                                                  │
│      requests none   limits none                                                                                     │
│                                                                                                                      │
│  Conditions                                                                                                          │
│    ✓ Available    MinimumReplicasAvailable                                                                           │
│    ✓ Progressing  NewReplicaSetAvailable                                                                             │
│                                                                                                                      │
│  Events  none                                                                                                        │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe deployment web -n demo                                                                kubectl parity
  j/k scroll   g/G top / bottom   esc close   / search   ? help   q quit
```

80×24 (17 lines do not fit in 16 rows, so the scrollbar appears):

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
╭─ Deployment · demo/web · describe ───────────────────────────────────────────╮
│  Name          web                                                           ▲
│  Namespace     demo                                                          █
│  Created       2026-12-16 21:50 UTC (14m ago)                                █
│  Selector      app=web                                                       █
│  Replicas      2 wanted · 2 updated · 2 ready · 2 available                  █
│  Strategy      RollingUpdate · at most 25% unavailable, 25% extra            █
│  Annotation    deployment.kubernetes.io/revision=1                           █
│                                                                              █
│  Pod template                                                                █
│    Container   web   busybox:1.36.1                                          █
│      requests none   limits none                                             █
│                                                                              █
│  Conditions                                                                  █
│    ✓ Available    MinimumReplicasAvailable                                   █
│    ✓ Progressing  NewReplicaSetAvailable                                     █
│                                                                              ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe deployment web -n demo                        kubectl parity
  j/k scroll  g/G top / bottom  esc close  / search  ? help  q quit
```


### Context picker (`x`)

A centred `List` popup that shows names only, with the current one marked `current`. The names are sorted, as `kubectl config get-contexts` prints them; the picker opens on the current one. A name with control characters or over the length cap is drawn cleaned or cut with `…`, and a name with nothing printable is drawn as `(unprintable name)`; the name `Enter` picks is always the raw one. While the names are being read only `Esc`, `q` and Ctrl+C work. `Enter` switches this k8rs session to the highlighted context: every watch is dropped and the screen reloads from the new cluster, with `◌ loading` in the header until the first list arrives. It never writes the kubeconfig file, so `kubectl config current-context` is unchanged. From the switch on, the `$` line names the context right after each `kubectl`, `kubectl --context dev get pods -A`, unless the new connection shows that it is the current-context of the kubeconfig; so it does after a start with `--context`. A name that is drawn cleaned or cut goes into no command: the line is then `kubectl config get-contexts`. Protected contexts and the key `p` are in "Write dialogs"; the keys `A` and `D` are in "Context picker: added kubeconfig files".

Context picker (`x`) over Resources, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
  Services   Ingresses  ‹IngressClasses›  NetworkPolicies   GatewayClasses   Gateways   HTTPRoutes
╭─ IngressClasses · cluster-wide · 0 ─────────────────────────────────────────────────────────────────────── / filter ─╮
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                    ╭─ Context ──────────────────────────────────╮                                    │
│                                    │                                            │                                    │
│                                    │▶ kind-k8rs   current                       │                                    │
│                                    │  kind-test                                 │                                    │
│                                    │                                            │                                    │
│                                    ╰─────── ⏎ pick  p protect  A add file  esc ─╯                                    │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl config get-contexts                                                                           kubectl parity
  j/k move   ⏎ pick   p protect   A add file   esc close   ? help   q quit
```

Context picker (`x`) over Resources, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
  Workloads  [Network]  Storage   Config   Access   Events
  Services   Ingresses  ‹IngressClasses›  netpol   gc   Gateways   HTTPRoutes
╭─ IngressClasses · cluster-wide · 0 ──────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                ╭─ Context ──────────────────────────────────╮                │
│                │                                            │                │
│                │▶ kind-k8rs   current                       │                │
│                │  kind-test                                 │                │
│                │                                            │                │
│                ╰─────── ⏎ pick  p protect  A add file  esc ─╯                │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl config get-contexts                                   kubectl parity
  j/k move  ⏎ pick  p protect  A add file  esc close  ? help  q quit
```

### Context picker: two files that use the same name

**Text, places and "writes off" chosen by the user 2026-12-25** (decision 015).

With `$KUBECONFIG=a:b` the first file wins for every cluster, user and context name, as in kubectl. When a later file means something else by the same name, the contexts this touches are marked `! name clash` (warn), and the highlighted one says why under the list. The popup is then 72 wide, and as high as its longest warning needs, so it does not jump while moving. `Enter` still picks the context.

A context whose cluster or user comes from another file (`user "admin"` for a user; one `!` line each when both do):

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│▶ dev   ! name clash                                                  │
│  prod   current                                                      │
│                                                                      │
│  ! This context is from ~/b.yaml, but its cluster "kubernetes" is    │
│    taken from ~/a.yaml. kubectl does the same.                       │
│                                                                      │
╰───────────────────────────────── ⏎ pick  p protect  A add file  esc ─╯
```

A context name that two files define differently, or with the same words but another cluster or user behind them:

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│  dev                                                                 │
│▶ prod   current · ! name clash                                       │
│                                                                      │
│  ! Context "prod" is in ~/a.yaml and ~/b.yaml. The one in ~/a.yaml   │
│    is used.                                                          │
│                                                                      │
╰───────────────────────────────── ⏎ pick  p protect  A add file  esc ─╯
```

- While k8rs is on such a context the header shows `name clash` on every tab, and writes are off. Nothing in k8rs turns them on: rename the entry, or start with one file. Any difference counts, `extensions` too.
- A context that is current, protected and clashing has all three marks: `prod-eu   current · protected · ! name clash` (user, 2026-12-25).
- A warning names the entry and the files, never anything else of the kubeconfig. A path over 60 characters loses its start (`…`), not its file name. A warning that does not fit the height ends with `…`.

### Context picker: added kubeconfig files

For decision 026. The contexts of `$KUBECONFIG` (or `~/.kube/config`) come first, as before. After them come the added files, sorted by path, each with its contexts by name. The box is 72 wide as soon as there is an added file. Such a row has the path after the name, muted, then the words of any other row. All contexts of an added file start protected.

Over Pods, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 3 ───────────────────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE NAME                READY STATUS           RESTARTS AGE                                                    │
│▶demo      api                 0/1   CrashLoopBackOff 0        5m                                                     │
│ demo      web-b695798d4-4jqz9 1/1   Running          0        5m                                                     │
│ shop      worker              0/1   Pending          0        5m                                                     │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                       ╭─ Context ────────────────────────────────────────────────────────────╮                       │
│                       │                                                                      │                       │
│                       │  kind-k8rs   current                                                 │                       │
│                       │  kubernetes-admin@kubernetes   ~/clusters/ankara.yaml · protected    │                       │
│                       │▶ kubernetes-admin@kubernetes   ~/clusters/izmir.yaml · protected     │                       │
│                       │  ~/clusters/old.yaml   cannot be read                                │                       │
│                       │                                                                      │                       │
│                       ╰──────────────── ⏎ pick  p unprotect  A add file  D remove file  esc ─╯                       │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl --kubeconfig /home/me/clusters/izmir.yaml config get-contexts                                 kubectl parity
  j/k move   ⏎ pick   p unprotect   A add file   D remove file   esc close   ? help   q quit
```

80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 3 ──────────────────────────────────────────────────╮
│ NAMESPACE NAME                READY STATUS           RESTARTS AGE            │
│▶demo      api                 0/1   CrashLoopBackOff 0        5m             │
│ demo      web-b695798d4-4jqz9 1/1   Running          0        5m             │
│ shop      worker              0/1   Pending          0        5m             │
│   ╭─ Context ────────────────────────────────────────────────────────────╮   │
│   │                                                                      │   │
│   │  kind-k8rs   current                                                 │   │
│   │  kubernetes-admin@kubernetes   ~/clusters/ankara.yaml · protected    │   │
│   │▶ kubernetes-admin@kubernetes   ~/clusters/izmir.yaml · protected     │   │
│   │  ~/clusters/old.yaml   cannot be read                                │   │
│   │                                                                      │   │
│   ╰──────────────── ⏎ pick  p unprotect  A add file  D remove file  esc ─╯   │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl --kubeconfig /home/me/clusters/izmir.yaml config get-contexts
  j/k move  ⏎ pick  p unprotect  A add file  D remove file  ? help  q quit
```

- **A row that is too long:** the words at its end stay whole. The path loses its start first, down to 16 cells; then the name loses its start too, because the clusters of one cloud account differ at the end (`…:cluster/dev`). The `$` line has the whole path (**name cut at its start instead of its end 2026-12-31 in an unattended run, user to review**).
- **The `$` line** follows the highlighted row: on a row without a file it is `kubectl config get-contexts`.
- **`p`** works as in "Protected contexts", for this name in this file only.
- **`D`** asks nothing, because the file is not touched. The row is gone and the status line says `✓ Forgot ~/clusters/izmir.yaml. The file is still there.` For a file that cannot be read it is `✓ Forgot ~/clusters/old.yaml.`, because it may be gone, and for a line that is not shown `✓ Took the line off the list.` The last such line stays while others are hidden because of it, or the list has more lines than are read: `× Because of this line, others that may hold a secret are not shown. Take those off first, or edit the list by hand.` The highlight stays on its row, or goes to the next one that is left. Until the list is written, `D` does nothing more, and `Enter` nothing on a row of that file (**this and the texts after the first added 2026-12-31 in an unattended run, user to review**).
- **`A`** is not offered while the list of added files cannot be read.
- `$KUBECONFIG` that cannot be read is a `×` line under the list; the added files are listed all the same. So is one that is set and leads to no file. Without the variable and without `~/.kube/config` there is no such line.

**Under the list, for the highlighted row.** The box is as high as its longest text needs, as with a name clash. A file that cannot be read is one row, on which `Enter` and `p` do nothing:

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│  kind-k8rs   current                                                 │
│  kubernetes-admin@kubernetes   ~/clusters/ankara.yaml · protected    │
│  kubernetes-admin@kubernetes   ~/clusters/izmir.yaml · protected     │
│▶ ~/clusters/old.yaml   cannot be read                                │
│                                                                      │
│  × ~/clusters/old.yaml is not there.                                 │
│                                                                      │
╰───────────────────────────────────── A add file  D remove file  esc ─╯
```

The other reasons: `could not be read (permission denied)`, `is not a regular file`, `is larger than 4 MiB`, `is not valid YAML`, `gave no answer in 2 s`, `has no contexts`; `is not a path that k8rs can use` for a bad line of the list.

When a line starts with neither `/` nor `~/`, perhaps a kubeconfig or a key was written into the list. No line without contexts is then shown: the row is `A line of the list   cannot be read`, the text `× A line of the list is not a path that k8rs can use. It is not shown, because it may hold a secret.`, and the `$` line has no path (**added 2026-12-31 in an unattended run, user to review**).

A file that other users can read:

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│  kind-k8rs   current                                                 │
│  kubernetes-admin@kubernetes   ~/clusters/ankara.yaml · protected    │
│▶ kubernetes-admin@kubernetes   ~/clusters/izmir.yaml · protected     │
│  ~/clusters/old.yaml   cannot be read                                │
│                                                                      │
│  ! Other users of this computer can read ~/clusters/izmir.yaml.      │
│    chmod 600 closes it.                                              │
│                                                                      │
╰──────────────── ⏎ pick  p unprotect  A add file  D remove file  esc ─╯
```

It goes by the mode of the file alone: read by the group or by everybody. The line stands on every row of the file, also under the `×` line of one that cannot be used, and it changes nothing else: `Enter`, `p` and writes work as before. A row that is not shown, because it may hold a secret, has no such line, nor has a file that gave no answer in 2 s (**all but the first sentence added 2026-12-31 in an unattended run, user to review**).

`p` on a name that is marked itself. This line and the next one go away with the next key:

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│  prod   protected                                                    │
│▶ prod   ~/clusters/izmir.yaml · protected                            │
│                                                                      │
│  × prod is protected by its name, in every file. Take that off on    │
│    the prod without a file, or in ~/.config/k8rs/marked-contexts.    │
│                                                                      │
╰──────────────── ⏎ pick  p unprotect  A add file  D remove file  esc ─╯
```

`D` on the file of the connected context. This row also shows how a long one is cut:

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│  kind-k8rs                                                           │
│  kubernetes-admin@kubernetes   ~/clusters/ankara.yaml · protected    │
│▶ kubernetes-admin@kubernetes   …ters/izmir.yaml · current · protected│
│  ~/clusters/old.yaml   cannot be read                                │
│                                                                      │
│  × k8rs is connected through this file. Pick a context of another    │
│    file first.                                                       │
│                                                                      │
╰──────────────── ⏎ pick  p unprotect  A add file  D remove file  esc ─╯
```

When there are more rows than fit, a scrollbar stands on the right border, as in a table (2026-12-31).

**Under the list, for every row:**

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│▶ kind-k8rs   current                                                 │
│  kind-test                                                           │
│                                                                      │
│  × ~/.config/k8rs/kubeconfigs could not be read (permission          │
│    denied), so no added file is listed.                              │
│                                                                      │
╰───────────────────────────────────────────── ⏎ pick  p protect  esc ─╯
```

- `! Only the first 50 files of ~/.config/k8rs/kubeconfigs are read.`
- After `D`, when the list cannot be written: `× ~/.config/k8rs/kubeconfigs could not be written (permission denied), so nothing changed.` When it can no longer be read, it says `could not be read` instead.

**Adding a file (`A`)**, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 3 ───────────────────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE NAME                READY STATUS           RESTARTS AGE                                                    │
│▶demo      api                 0/1   CrashLoopBackOff 0        5m                                                     │
│ demo      web-b695798d4-4jqz9 1/1   Running          0        5m                                                     │
│ shop      worker              0/1   Pending          0        5m                                                     │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                       ╭─ Add a kubeconfig file ──────────────────────────────────────────────╮                       │
│                       │                                                                      │                       │
│                       │  k8rs remembers only the path and reads the file each time. The file │                       │
│                       │  stays as it is. Its contexts start protected.                       │                       │
│                       │                                                                      │                       │
│                       │  File     ~/clusters/izmir.yaml▏                                     │                       │
│                       │                                                                      │                       │
│                       ╰───────────────────────────────────────────────── ⏎ add   esc cancel ─╯                       │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl config get-contexts                                                                           kubectl parity
  ⏎ add   esc cancel
```

80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 3 ──────────────────────────────────────────────────╮
│ NAMESPACE NAME                READY STATUS           RESTARTS AGE            │
│▶demo      api                 0/1   CrashLoopBackOff 0        5m             │
│ demo      web-b695798d4-4jqz9 1/1   Running          0        5m             │
│ shop      worker              0/1   Pending          0        5m             │
│   ╭─ Add a kubeconfig file ──────────────────────────────────────────────╮   │
│   │                                                                      │   │
│   │  k8rs remembers only the path and reads the file each time. The file │   │
│   │  stays as it is. Its contexts start protected.                       │   │
│   │                                                                      │   │
│   │  File     ~/clusters/izmir.yaml▏                                     │   │
│   │                                                                      │   │
│   ╰───────────────────────────────────────────────── ⏎ add   esc cancel ─╯   │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl config get-contexts                                   kubectl parity
  ⏎ add  esc cancel
```

A refusal stands under the path, and the text stays for editing:

```text
╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
│                                                                      │
│  k8rs remembers only the path and reads the file each time. The file │
│  stays as it is. Its contexts start protected.                       │
│                                                                      │
│  File     clusters/izmir.yaml▏                                       │
│                                                                      │
│  × Type the whole path, starting with / or ~/.                       │
│                                                                      │
╰───────────────────────────────────────────────── ⏎ add   esc cancel ─╯
```

The other refusals: `The path has a character that cannot be seen.` · `The path is longer than 400 characters.` · `k8rs reads this file already.` · `50 files are the most k8rs remembers.` · `~/clusters/old.yaml is not there.` and the other reasons of a file above · `~/.config/k8rs/kubeconfigs could not be written (permission denied), so the file was not added.`, or the same with `unprotected-contexts`.

While the file is read, and `◌ Saving…` in the same place while the list is written (then no key but Ctrl+C works, and the border names none):

```text
╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
│                                                                      │
│  k8rs remembers only the path and reads the file each time. The file │
│  stays as it is. Its contexts start protected.                       │
│                                                                      │
│  File     ~/clusters/izmir.yaml                                      │
│                                                                      │
│  ◌ Reading the file…                                                 │
│                                                                      │
╰───────────────────────────────────────────────────────── esc cancel ─╯
```

When the file names a login program, once, before it is added. Every program is named; never their arguments or environment:

```text
╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
│                                                                      │
│  This file names programs that log in to its clusters:               │
│    aws                                                               │
│    /home/me/clusters/bin/get-token                                   │
│                                                                      │
│  k8rs starts one when you switch to a context that needs it, as      │
│  kubectl does. Add the file only if you trust it.                    │
│                                                                      │
╰────────────────────────────────────────── ⏎ add it   esc do not add ─╯
```

A `tokenFile` is named in the same question, before the programs, because its content is sent to the server as the login (decision 027; **added 2026-12-31 in an unattended run, user to review**). A link is named by the file it leads to. One that leads to no file reads `a path that leads to no file (not shown, it may be a secret)`. With both lists:

```text
╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
│                                                                      │
│  This file sends what these files hold to its clusters:              │
│    ~/clusters/token                                                  │
│                                                                      │
│  This file names programs that log in to its clusters:               │
│    aws                                                               │
│                                                                      │
│  k8rs starts one when you switch to a context that needs it, as      │
│  kubectl does. Add the file only if you trust it.                    │
│                                                                      │
╰────────────────────────────────────────── ⏎ add it   esc do not add ─╯
```

Without a program the last part is only `Add the file only if you trust it.`

A name that is too long for its row goes on in the next ones, each with a muted `↪` left of where a name starts, so no row passes for a name of its own (**added 2026-12-31, user to review**):

```text
╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
│                                                                      │
│  This file names programs that log in to its clusters:               │
│    /tmp/x/dddddddddddddddddddddddddddddddddddddddddddddd/usr/local/b │
│  ↪ in/aws                                                            │
│    /opt/dddddddddddddddddddddddddddddddddddddddddddddd/usr/local/bin │
│  ↪ /aws                                                              │
│                                                                      │
│  k8rs starts one when you switch to a context that needs it, as      │
│  kubectl does. Add the file only if you trust it.                    │
│                                                                      │
╰────────────────────────────────────────── ⏎ add it   esc do not add ─╯
```

Every name that can be a path is shown whole. One over 24576 characters, more than any path on Linux has, keeps its start and its end, with a muted row between them: `↪ … cut here: 24576 of 100000 characters shown`.

A question that is higher than the window moves with `j/k` or `↓/↑`, and `Enter` adds nothing before all of it was on the screen (decision 029; **added 2026-12-31, user to review**). At 80×24 with 4 files and 7 programs, first and at the end; the same question fits at 120×36:

```text
╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
│                                                                      ▲
│  This file sends what these files hold to its clusters:              █
│    ~/clusters/keys/file-1                                            █
│    ~/clusters/keys/file-2                                            █
│    ~/clusters/keys/file-3                                            █
│    ~/clusters/keys/file-4                                            █
│                                                                      █
│  This file names programs that log in to its clusters:               █
│    program-1                                                         █
│    program-2                                                         █
│    program-3                                                         █
│    program-4                                                         █
│    program-5                                                         █
│    program-6                                                         ║
│    program-7                                                         ║
│                                                                      ▼
╰─────────────────────────────── j/k read to the end   esc do not add ─╯
```

```text
╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
│    ~/clusters/keys/file-2                                            ▲
│    ~/clusters/keys/file-3                                            ║
│    ~/clusters/keys/file-4                                            ║
│                                                                      █
│  This file names programs that log in to its clusters:               █
│    program-1                                                         █
│    program-2                                                         █
│    program-3                                                         █
│    program-4                                                         █
│    program-5                                                         █
│    program-6                                                         █
│    program-7                                                         █
│                                                                      █
│  k8rs starts one when you switch to a context that needs it, as      █
│  kubectl does. Add the file only if you trust it.                    █
│                                                                      ▼
╰───────────────────────────── j/k scroll   ⏎ add it   esc do not add ─╯
```

Once the end was on the screen, `⏎ add it` stays when the rows above are looked at again.

- Inside the box every letter is text. A paste goes into the path and never counts as `Enter`. A path longer than its row goes on in the next one; the last 3 rows are shown.
- `Esc` goes back to the picker, and nothing is written. After adding, the picker stands on the first context of the new file, unless a key was pressed before it was read again.
- `Enter` answers the question only after it was on the screen for 1 s without an `Enter`, so one that is held down or pressed twice does not. The same second passes before `Enter` picks a context after a file was added (**added 2026-12-31 in an unattended run, user to review**). When a context switch closed the box while the file was saved, the reason of a failure is a `×` line in the next picker.

**While k8rs is on such a context**, its name has the last two parts of the path before it, so a cut leaves what tells two files apart. Writes off, writes on, `--read-only` (the whole row is red):

```text
 ⬢ k8rs │ kubernetes v1.37.0   clusters/izmir.yaml · kubernetes-admin@kubernetes   PROTECTED · writes off   ● connected
 ⬢ k8rs │ kubernetes v1.37.0    clusters/izmir.yaml · kubernetes-admin@kubernetes   PROTECTED · writes ON   ● connected
 ⬢ k8rs │ kubernetes v1.37.0    clusters/izmir.yaml · kubernetes-admin@kubernetes   PROTECTED · read-only   ● connected
 ⬢ k8rs │ v1.37.0   clusters/izmir.yaml …  PROTECTED · writes off   ● connected
 ⬢ k8rs │ v1.37.0   clusters/izmir.yaml ·…  PROTECTED · writes ON   ● connected
 ⬢ k8rs │ v1.37.0   clusters/izmir.yaml ·…  PROTECTED · read-only   ● connected
```

The row `Context` of the Cluster block on Overview has the same name, cut at its end: `clusters/izmir.yaml · kubernetes-admi…` at 120 columns, `clusters/izmir.yaml · …` at 80. So have the blocks of an unreachable server and an expired login: `for context clusters/izmir.yaml · kubernetes-admin@kubernet…`

The `$` line names the file and the context right after `kubectl`: `kubectl --kubeconfig /home/me/clusters/izmir.yaml --context kubernetes-admin@kubernetes get pods -A`. It is cut on the right as before, and `C` copies all of it. The command under `Login needed.` has the same two: `kubectl --kubeconfig /home/me/clusters/izmir.yaml --context kubernetes-admin@kubernetes get ns`.

A `Check it yourself` line has them too, whenever the `$` line does (added 2026-12-31, decision 032): without them it would ask another cluster and could answer `yes` under a 403. A long one goes on in the next row, with a `\` at the end; no row starts with a name, and a name longer than a row is broken inside quotes, so a pasted row never runs a name. Only a long name with `'` or `\` in it is cut with `…`, and the command ends there. The notice over the Pods table grows with the command, and the popups of the tab are drawn over it. `Next step to learn` has none. Over the Pods table at 80×24:

```text
╭─ You may not list pods in all namespaces ────────────────────────────────────╮
│ Kubernetes answered 403 Forbidden: pods is forbidden: User "dev" cannot li… │
│ Showing namespace shop instead (from your kubeconfig context).               │
│ Missing permission: list + watch on pods, all namespaces (a ClusterRole).    │
│ Check it yourself:  kubectl --kubeconfig /home/me/clusters/izmir.yaml \      │
│     --context kubernetes-admin@kubernetes auth can-i list pods \             │
│     --all-namespaces                                                         │
╰──────────────────────────────────────────────────────────────────────────────╯
```

**Dialogs.** The row `Context` of a write dialog has the path after the name: `kubernetes-admin@kubernetes · ~/clusters/izmir.yaml`; when that is too long for its rows, the name and the path are each cut at their start and the name keeps at least a third of the room, so both stay readable (2026-12-31). The two prompts for a name have a row `File` instead, because the name alone is typed:

```text
╭─ Writes are off · kubernetes-admin@kubernetes ───────────────────────╮
│                                                                      │
│  This context is protected, so k8rs only reads here.                 │
│  Type its name to turn writes on until you leave it.                 │
│                                                                      │
│  Context  kubernetes-admin@kubernetes                                │
│  File     ~/clusters/izmir.yaml                                      │
│  Name     kubernetes-ad▏                                             │
│                                                                      │
╰────────────────────────────────────────────────── esc keep them off ─╯
```

```text
╭─ Remove the protection · kubernetes-admin@kubernetes ────────────────╮
│                                                                      │
│  k8rs will be able to change this cluster again, now and after every │
│  start.                                                              │
│                                                                      │
│  Context  kubernetes-admin@kubernetes                                │
│  File     ~/clusters/izmir.yaml                                      │
│  Name     kubernetes-admin@kubernetes▏                               │
│                                                                      │
╰───────────────────────────────────────────── ⏎ remove   esc keep it ─╯
```

### Context picker: found kubeconfig files

For decision 034. k8rs lists the files that lie directly in `~/.kube`, and in each directory the user added, beside those of `$KUBECONFIG` and the added ones. A found file is drawn like an added one: a row per context, the path after the name, protected from the start. All files but the user's own are sorted by path, and each shows once.

**At start without a current context** the list opens by itself, and k8rs is connected to nothing. The body behind it is empty, the header says `○ no cluster yet` (muted), and no `esc` is offered: `Esc` does nothing, `q` and `?` work. 120×36:

```text
 ⬢ k8rs                                                                                                ○ no cluster yet
 [1 Overview]  2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────












                        ╭─ Context ────────────────────────────────────────────────────────────╮
                        │                                                                      │
                        │▶ ansible-test   ~/.kube/ansible-test · protected                     │
                        │  kind-k8rs   ~/.kube/config · protected                              │
                        │                                                                      │
                        ╰──────────────────────────────────── ⏎ pick  p unprotect  A add file ─╯












────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl --kubeconfig /home/me/.kube/ansible-test config get-contexts                                  kubectl parity
  j/k move   ⏎ pick   p unprotect   A add file   ? help   q quit
```

80×24:

```text
 ⬢ k8rs                                                        ○ no cluster yet
 [1 Overview]  2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────






    ╭─ Context ────────────────────────────────────────────────────────────╮
    │                                                                      │
    │▶ ansible-test   ~/.kube/ansible-test · protected                     │
    │  kind-k8rs   ~/.kube/config · protected                              │
    │                                                                      │
    ╰──────────────────────────────────── ⏎ pick  p unprotect  A add file ─╯






────────────────────────────────────────────────────────────────────────────────
 $ kubectl --kubeconfig /home/me/.kube/ansible-test config get-contexts
  j/k move  ⏎ pick  p unprotect  A add file  ? help  q quit
```

**The question before the first connection through a found file** that names a login program or a `tokenFile`. It follows the rules of the question in "Context picker: added kubeconfig files": every name is there, a long one goes on in the next row, `Enter` counts only after all of it was on the screen and after 1 s. `⏎ go on` puts the file on the list of added files and connects; `esc` goes back to the list, and a connection that is there stays. 120×36:

```text
 ⬢ k8rs                                                                                                ○ no cluster yet
 [1 Overview]  2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────









                        ╭─ Before k8rs connects ───────────────────────────────────────────────╮
                        │                                                                      │
                        │  File     ~/.kube/eks                                                │
                        │                                                                      │
                        │  This file names programs that log in to its clusters:               │
                        │    aws                                                               │
                        │                                                                      │
                        │  k8rs starts one when you switch to a context that needs it, as      │
                        │  kubectl does. Go on only if you trust the file. k8rs remembers your │
                        │  answer.                                                             │
                        │                                                                      │
                        ╰─────────────────────────────────────── ⏎ go on   esc do not connect ─╯









────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl --kubeconfig /home/me/.kube/eks config get-contexts                                           kubectl parity
  ⏎ go on   esc do not connect
```

80×24:

```text
 ⬢ k8rs                                                        ○ no cluster yet
 [1 Overview]  2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────



    ╭─ Before k8rs connects ───────────────────────────────────────────────╮
    │                                                                      │
    │  File     ~/.kube/eks                                                │
    │                                                                      │
    │  This file names programs that log in to its clusters:               │
    │    aws                                                               │
    │                                                                      │
    │  k8rs starts one when you switch to a context that needs it, as      │
    │  kubectl does. Go on only if you trust the file. k8rs remembers your │
    │  answer.                                                             │
    │                                                                      │
    ╰─────────────────────────────────────── ⏎ go on   esc do not connect ─╯



────────────────────────────────────────────────────────────────────────────────
 $ kubectl --kubeconfig /home/me/.kube/eks config get-contexts
  ⏎ go on  esc do not connect
```

With a token file only, and with both:

```text
╭─ Before k8rs connects ───────────────────────────────────────────────╮
│                                                                      │
│  File     ~/.kube/eks                                                │
│                                                                      │
│  This file sends what these files hold to its clusters:              │
│    ~/.kube/eks-token                                                 │
│                                                                      │
│  Go on only if you trust the file. k8rs remembers your answer.       │
│                                                                      │
╰─────────────────────────────────────── ⏎ go on   esc do not connect ─╯
```

```text
╭─ Before k8rs connects ───────────────────────────────────────────────╮
│                                                                      │
│  File     ~/.kube/eks                                                │
│                                                                      │
│  This file sends what these files hold to its clusters:              │
│    ~/.kube/eks-token                                                 │
│                                                                      │
│  This file names programs that log in to its clusters:               │
│    aws                                                               │
│                                                                      │
│  k8rs starts one when you switch to a context that needs it, as      │
│  kubectl does. Go on only if you trust the file. k8rs remembers your │
│  answer.                                                             │
│                                                                      │
╰─────────────────────────────────────── ⏎ go on   esc do not connect ─╯
```

While the file is read, and while the answer is saved, the box has the row `File` and `◌ Reading the file…` or `◌ Saving…`. When the file cannot be read or the answer cannot be saved, the list is back with the reason under it (`× ~/.kube/eks is not there.`) until the next key.

A question that is higher than the window has `j/k read to the end   esc do not connect`, then `j/k scroll   ⏎ go on   esc do not connect`.

**A directory the user added.** `A` and `--cluster` take one; its files are looked at again each time. On a row of one of its files `D` takes the directory off, with all its rows:

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│  kind-k8rs   current                                                 │
│▶ dev   ~/POC/.kube/one · protected                                   │
│  dev   ~/POC/.kube/two · protected                                   │
│                                                                      │
╰───────────────── ⏎ pick  p unprotect  A add file  D remove dir  esc ─╯
```

- After `D`: `✓ Forgot ~/POC/.kube. Its files are still there.` It is refused while k8rs is connected through a file in it: `× k8rs is connected through a file of this directory. Pick a context outside of it first.`
- On a file that k8rs found in `~/.kube`, `D` is not offered. On one that was accepted there it takes the answer back, and the row stays: `✓ Forgot ~/.kube/eks. It is still listed, because k8rs finds it there.`
- A directory that cannot be used is one row, with its reason under the list: `× ~/POC/.kube has no kubeconfig in it.`, `× ~/POC/.kube has only files that k8rs reads already.`, `× ~/POC/.kube has files that were not looked at.` (the 200 are shared out evenly), `× ~/POC/.kube is not a directory.` (a file stands there now, and nobody said yes to it), or one of the reasons of a file.
- The box of `A` refuses `~/.kube` and a directory that is on the list: `k8rs looks there already.` It refuses one without a context in it too, with the reason of its first broken file when there is one.
- `! Only the first 200 files of ~/.kube and the added directories are looked at.` stands under the list, for every row.

**A name that several files have**, given with `--cluster` or `--context`, opens the list on the first of them. The line goes away with the next key. The own kubeconfig comes first: when it has the name, that one opens and nothing is asked.

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│  kind-k8rs   ~/.kube/config · protected                              │
│▶ dev   ~/POC/.kube/one · protected                                   │
│  dev   ~/POC/.kube/two · protected                                   │
│                                                                      │
│  × dev is in 2 files. Pick one.                                      │
│                                                                      │
╰────────────────────── ⏎ pick  p unprotect  A add file  D remove dir ─╯
```

**A found file that names a login program or a token file and was not asked about**, for example because it was written into the file while k8rs was connected, is never used. The block `Something went wrong talking to the cluster` says so, and nothing is tried again by itself:

```text
~/.kube/eks names a login program or a token file, and you were not asked about it yet. Press x and pick it again.
Press r to try again
```

When the list of added files cannot be read, nobody knows whether the file was accepted. It is not used either, and the sentence says why (user, 2027-01-02). A list that does not answer says `gave no answer in 2 s`:

```text
~/.config/k8rs/kubeconfigs could not be read (permission denied), so k8rs does not know whether you accepted ~/.kube/eks.
Press r to try again
```

### All contexts on the command line (`--cluster-list`)

Printed to stdout, without the TUI, a network call or a login program. The columns are as wide as their longest text, whatever the width of the terminal, and there is no colour; at 80 columns the terminal wraps a long row. `*` is the context that plain `k8rs` connects to; without one no row has it.

```text
3 contexts in 2 files

  NAME           TYPE         SERVER                                       FILE
* kind-k8rs      local kind   https://127.0.0.1:34263                      ~/.kube/config
  ansible-test   private      https://192.168.1.20:6443                    ~/.kube/ansible-test
  shop           aws eks      https://ab.gr7.eu-west-1.eks.amazonaws.com   ~/.kube/ansible-test
```

TYPE is a guess from the address, the login program and the name. A server that may hold a password is `(not shown)`. A file that cannot be used is a line on stderr. Without any context stdout stays empty, stderr has the text of `no kubeconfig found`, and the exit code is 1.

## Logs, describe and YAML (Pods, Problems, Nodes)

**Approved 2026-12-17 by the user**, as drawn.

The pod log, describe and YAML views, and describe and YAML for nodes. They use the frame of the Resources detail views (section "Detail views"): the view replaces the body under the tab bar, and the tab bar, the `$` line and the key line stay. `Esc` closes the view and returns to the table of the tab it was opened from (Pods, Problems or Nodes) with the same row selected; an active filter stays. Sample data is from `kind-k8rs` on 2026-12-16 at 22:08 (events and ages as read then); the `chatty` log lines and the `lab/` pods come from `seed-extra`. The describe mockups were captured again on 2026-12-25; `y` does nothing in a describe view, so their key line does not name it (user, 2026-12-25).

- **Where the keys work.** On a table row, and in the popup of that row, which lists them under a rule (see "Keys on a pod: the popup"); from there `Esc` comes back to the popup. `l` needs a pod row (Pods, Problems rows that have a pod); `d` and `y` need a pod row or a node row. `Enter` still opens the popup.
- **Key lines of the tabs that open these views** (the earlier Pods, Nodes and Problems mockups show the lines of their own phase; the box that adds the keys redraws them):

| Tab | 120 columns | 80 columns |
|---|---|---|
| Pods | `l logs   d describe   y YAML   ⏎ detail   / filter   n namespace   j/k move   b sort   ? help   q quit` | `l logs  d describe  y YAML  ⏎ detail  / filter  n namespace  ? help  q quit` |
| Problems | `l logs   d describe   y YAML   ⏎ detail   j/k move   ? help   q quit` | `l logs  d describe  y YAML  ⏎ detail  j/k move  ? help  q quit` |
| Problems, a node | `d describe   y YAML   ⏎ detail   j/k move   ? help   q quit` | `d describe  y YAML  ⏎ detail  j/k move  ? help  q quit` |
| Problems, a row without a pod or node (a Job, an HPA, `FailedCreate`) | `⏎ detail   j/k move   ? help   q quit` | `⏎ detail  j/k move  ? help  q quit` |
| Nodes | `d describe   y YAML   ⏎ detail   j/k move   / filter   P pods   ? help   q quit` | `d describe  y YAML  ⏎ detail  j/k move  / filter  P pods  ? help  q quit` |

Before the first load only `? help   q quit` is named. After it, without a row (empty, or a filter that matches nothing), only the keys that work are named: `/ filter   n namespace   ? help   q quit` on Pods and `/ filter   ? help   q quit` on Nodes (user, 2026-12-29).

At 80 columns the Pods line leaves out `j/k move` and `b sort`, because a hint that does not fit whole is dropped from the right. With the write keys the Nodes line has no room there for `/ filter` and `P pods`.

- **Untrusted text.** Every log line, event message, annotation and YAML value has control characters stripped (`strip_control`) before it is drawn, and the emoji style mark U+FE0F with them (`⚠️` is drawn as `⚠`: the two-cell form shifts the row in the terminal). Skin tones are dropped (`👆🏽` is drawn as `👆`): tmux gives many of these pairs more cells than ratatui does. Characters that reorder the text around them, break the line or are not seen at all are dropped too (U+202E, U+2028, zero-width spaces and the like), so a name cannot pass for another one; the joiners U+200C and U+200D stay where they are spelling, as in Persian and Hindi. A joined emoji that would be measured wider than it is drawn is shown as separate emoji (`🤷‍♂` as `🤷♂`), and the half-width voicing marks U+FF9E and U+FF9F as the combining U+3099 and U+309A (`ｶﾞ` as `ｶ゙`; after a space or at the start of a text, the full-width U+309B and U+309C), for the same reason. Nineteen emoji that ratatui and terminals measure differently (`☝ ⛹ ✌ ✍ 🏋 🏌 🕴 🕵 🖐`, and the newer `🛙 🟚 🪋 🪌 🪍 🫌 🫝 🫫 🫹 🫺`) are drawn as `□`; a joined one such as `🕵‍♂` stays. A line is kept up to 4 KiB; the rest is cut with `…`, and the YAML view says how much was cut.
- **Deleted objects.** If the pod or node is deleted while its view is open, the view keeps its last content and the title ends with `· deleted`. A log view also ends its stream (see "Stream ended").

### Logs (`l`)

Opens on the pod's default container: the first regular container, or, while the pod is still in `Init:…`, the init container that is running or failing. A native sidecar that has started counts as done, so an app that crashes beside it opens its own log. Window and buffer are fixed here, and the Logs box uses them: the first read is the last 1000 lines (`--tail=1000`), the view keeps the newest 5000 lines, and older lines are dropped and counted. Lines are cut at the view width with `…`, never wrapped. `/` searches (see "Search").

- **Top border, right: the stream state.** `● following` (ok): new lines are added at the bottom. `○ paused` (muted): the view was scrolled up; the stream keeps filling the buffer. `○ ended` (muted): nothing more will arrive. `◌ reading` (muted): the first read is under way. `○ not started` (muted): the container has not run yet, so there is no log.
- **Bottom border, left: the dropped-lines counter.** `1204 older lines dropped` appears once the buffer has pushed lines out, and is left out while the count is 0.
- **Title.** `Logs · <ns>/<pod> · container <name>`, and `· previous run` is added in the title while the previous run is shown. Where the title is too long for the stream state beside it, the names are cut with `…`; `· previous run`, `· last 5m` and `· deleted` stay whole.
- **Following.** `f` turns follow off and on. `k`, `↑`, `g` and `Ctrl`-free scrolling upward turn follow off (`○ paused`); `G` or `f` jump to the end and turn it on. A container that is not running cannot be followed, so `f` is not offered then.
- **Previous run.** `p` switches between the current run and the previous one (`--previous`). It is offered only when the container has restarted and is not waiting to start again (back-off: the API server then gives the last run both with and without `--previous`). It goes away when the container starts again while its log is open, because the run on screen is then the previous one, and comes back with the next read (`r`, `S`, or the log opened again). For a deleted pod it is not offered. It is always offered while the previous run is shown, also then. A finished run is not followed, so the previous view shows `○ ended`, and `f` is not offered in it.
- **Container picker.** `c` opens a `List` popup, offered only when the pod has more than one container (init containers count). Init containers come first and are marked `init container`; each row has its state word and symbol (`×` failing, `◷` waiting, `✓` fine, `●` running); the current one is marked `current`. `Enter` picks; the view reads that container's current run (following, if it is running).
- **Time stamps.** `T` shows and hides the time of each line, muted, before its text, in UTC and without a fraction. It reads nothing again: the place, following and the search stay. A line that came without a time has blanks there. `/` searches the text only. The setting stays over `p`, `c` and `r` and ends with the view. While they are shown the `$` line has `--timestamps`; kubectl prints the fraction of the second too. The key line says `T time stamps` or `T hide time stamps` right after `esc close`; at 80 columns it often has no room for it.

  ```text
  │ 2026-12-29T10:15:03Z line 10140
  │ 2026-12-29T10:15:04Z line 10141
  ```

- **Time window.** `S` goes from all lines to those of the last `5m`, `15m`, `1h`, `24h`, and back to all. Each press reads again: the view goes to the end and follows if the container runs; a search text stays, its current line goes. `--tail=1000` stays beside it, so the first read is the last 1000 lines of the window. Lines that grow older than the window while following stay, as with kubectl. The window stays over `p`, `c` and `r` (`r` counts it from now again) and ends with the view.
  - Title: `Logs · lab/chatty · container chatty · last 5m`, after `· previous run` and before `· deleted`. `$` line: `--since=5m` before `--tail=1000`, after `--timestamps`.
  - Nothing in it: `chatty has printed nothing in the last 5m.`; of the previous run: `api printed nothing in its previous run in the last 5m.` A new line takes its place.
  - The key line says `S time window` after the hint of `T`, also while the log is still being read. It is not offered for a container that has not run, after a failed read (`r` is the key there) and for a deleted pod.

- **All containers.** The first row of the container picker, `all containers`, reads every container of the pod at once (approved by the user 2026-12-29). The picker still opens on the current row. A pod with more than 10 containers, those that have not run yet counted too, has the row muted with `more than 10 containers`, and `Enter` does nothing on it.

  ```text
  ╭─ Logs · lab/two · all 3 containers · last 15m ───────────────── ● following ─╮
  │ 2026-12-29T10:15:01Z [setup]   done                                          │
  │ 2026-12-29T10:15:03Z [web]     GET /healthz 200                              │
  │ 2026-12-29T10:15:04Z [sidecar] reload ok                                     │
  ```

  - `[name]` stands before each line, muted, as wide as the longest name; a name over 20 cells is cut with `…`. `/` does not find it. kubectl's own prefix is `[pod/two/web]` and stands before the time; the screen leaves the pod out and has the time first.
  - Only running containers are followed. One that has not run is left out, and the title counts it. The lines stand in the order of their time; those of one container keep the order the server sent them in, also when its clock steps back.
  - `f`, `/`, `T` and `S` work for all together; `p` is not offered. Picking one container goes back to it; `T` and the time window stay both ways.
  - `$` line: `kubectl logs two -n lab --all-containers --prefix --tail=1000 -f --max-log-requests=10`, with `--timestamps` and `--since` as above. `--tail` counts per container: 1000 up to 5 containers, 833 for 6, 500 for 10, so that together they fit in the view's 5000 lines. `--ignore-errors` is there while a container has not started. Debug (ephemeral) containers are not read; kubectl may read them.
  - A container that ends or fails does not end the others. While they go on, one closing line under the log names it (approved by the user 2026-12-29). It has no `[name]`, so no line of a log can pass for it:

    ```text
    │ 2026-12-29T10:15:04Z [sidecar] reload ok                                     │
    │ ── sidecar ended: it exited with code 1 · the others go on · r resume ──     │
    ```

    A failed container is named first, then the others in the order of the pod. One that had finished before the read is not named. `r` reads all again; it is offered for a container that ended while it was followed, for a failed one unless it was a 403, and for one that has started by now. A line that is too long is cut with `…`, and the key line still has `r resume`.

  | State | Text |
  |---|---|
  | title, one has not run | `Logs · lab/two · 2 of 3 containers` |
  | reading | `◌ reading the logs of 3 containers…`, with the number that is read |
  | no container has run | `None of the 3 containers of two has started yet.`, then the two lines of one container; `○ not started` |
  | nothing printed, one is followed | `None of the 3 containers has printed anything yet.` |
  | nothing printed, none is followed | `None of the 3 containers has printed anything.` |
  | nothing printed in the window | `None of the 3 containers has printed anything in the last 5m.` |
  | all over, each has stopped | `── stream ended: every container has stopped · r resume ──` |
  | all over, one restarted | `── stream ended: a container restarted · r resume ──` |
  | all over, some failed | `── stream ended: the log of sidecar failed, the others have stopped · r resume ──`; of more than one: `the logs of 2 containers failed, …` |
  | one exited | `── sidecar ended: it exited with code 1 · the others go on · r resume ──` |
  | one restarted | `── sidecar ended: it restarted · the others go on · r resume ──` |
  | one ended, the pod does not say why | `── sidecar ended: its connection dropped · the others go on · r resume ──` |
  | one failed | `── the log of sidecar failed: <reason> · the others go on · r resume ──` |
  | one got a 403 | `── you may not read the log of sidecar (get pods/log) · the others go on ──` |
  | one has not started | `── sidecar has not started yet ──` |
  | it has started by now | `── sidecar has started · r resume ──` |
  | several | the first one, then ` · 2 more` before ` · r resume` |

  When every followed container failed, the line is that of a dropped connection or a refusal below; without a line of a log it is the failure screen of the first of them. A deleted pod has the line below, also while a stream is still open. With no container followed there is a closing line only for one that failed or has not started.

- **Quiet stream.** A followed log that brings nothing for 295 s is opened again without a word and stays `● following`.
- **Another run since.** A log that is not followed (the container had ended, was in back-off or had not started) stays as it was read. Once the container has another run, also in a pod made again, the key line has `r resume`, which reads that run. It is not offered in the previous run, where `p` leads to the current one. Where nothing had started, the text becomes `web has started.` and `r reads the log.`; with all containers `A container of two has started.` (**added 2026-12-30, user to review**)
- **Stream ended.** The last line of the body says why, and offers `r resume` only where resuming can work:

| Reason | Last line | `r` |
|---|---|---|
| the container exited | `── stream ended: the container exited with code 1 · r resume ──` | yes (the container may have restarted) |
| the container restarted | `── stream ended: the container restarted · r resume ──` | yes |
| the connection dropped | `── stream ended: the connection to the API server dropped · r resume ──` | yes |
| the server refused to go on with a 403 | `── stream ended: you may not read this log any more (get pods/log) ──` | no |
| the server refused for another reason | `── stream ended: <its reason> · r resume ──` | yes |
| the pod was deleted | `── stream ended: the pod was deleted ──` | no |
| the pod was deleted and another one has its name (user, 2026-12-30) | `── stream ended: the pod was deleted and made again · r resume ──` | yes |
| the previous run is over | `── end of the previous run: the container exited with code 1 ──` | no |

Following a running container (`l` on `lab/chatty`), 120×36. The scrollbar is always there: the buffer holds up to 5000 lines. `p` and `c` are not offered: `chatty` has never restarted and has one container.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                    kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container chatty ───────────────────────────────────────────────────────────────── ● following ─╮
│ line 10140                                                                                                           ▲
│ line 10141                                                                                                           ║
│ line 10142                                                                                                           ║
│ line 10143                                                                                                           ║
│ line 10144                                                                                                           ║
│ line 10145                                                                                                           ║
│ line 10146                                                                                                           ║
│ line 10147                                                                                                           ║
│ line 10148                                                                                                           ║
│ line 10149                                                                                                           ║
│ line 10150                                                                                                           ║
│ line 10151                                                                                                           ║
│ line 10152                                                                                                           ║
│ line 10153                                                                                                           ║
│ line 10154                                                                                                           ║
│ line 10155                                                                                                           ║
│ line 10156                                                                                                           ║
│ line 10157                                                                                                           ║
│ line 10158                                                                                                           ║
│ line 10159                                                                                                           ║
│ line 10160                                                                                                           ║
│ line 10161                                                                                                           ║
│ line 10162                                                                                                           ║
│ line 10163                                                                                                           ║
│ line 10164                                                                                                           ║
│ line 10165                                                                                                           ║
│ line 10166                                                                                                           █
│ line 10167                                                                                                           ▼
╰─ 1204 older lines dropped ─────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c chatty --tail=1000 -f                                                    kubectl parity
  f pause   / search   j/k scroll   g/G top / bottom   esc close   T time stamps   S time window   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container chatty ───────────────────────── ● following ─╮
│ line 10152                                                                   ▲
│ line 10153                                                                   ║
│ line 10154                                                                   ║
│ line 10155                                                                   ║
│ line 10156                                                                   ║
│ line 10157                                                                   ║
│ line 10158                                                                   ║
│ line 10159                                                                   ║
│ line 10160                                                                   ║
│ line 10161                                                                   ║
│ line 10162                                                                   ║
│ line 10163                                                                   ║
│ line 10164                                                                   ║
│ line 10165                                                                   ║
│ line 10166                                                                   █
│ line 10167                                                                   ▼
╰─ 1204 older lines dropped ─────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c chatty --tail=1000 -f            kubectl parity
  f pause  / search  j/k scroll  g/G top / bottom  esc close  ? help  q quit
```

Previous run (`p` on `demo/api`, which has restarted), 120×36. `f` is not offered; `p` goes back to the current run:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                    kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Logs · demo/api · container api · previous run ─────────────────────────────────────────────────────────── ○ ended ─╮
│ starting                                                                                                             │
│ ── end of the previous run: the container exited with code 1 ──                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo -c api --previous --tail=1000                                                 kubectl parity
  p current run   / search   j/k scroll   g/G top / bottom   esc close   T time stamps   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · demo/api · container api · previous run ─────────────────── ○ ended ─╮
│ starting                                                                     │
│ ── end of the previous run: the container exited with code 1 ──              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo -c api --previous --tail=1000         kubectl parity
  p current run  / search  j/k scroll  g/G top / bottom  ? help  q quit
```

Container picker (`c` on `lab/init-crash`, whose init container keeps failing), 120×36. The log underneath is empty because the init container wrote nothing before it exited:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                    kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/init-crash · container init ─────────────────────────────────────────────────────────────────── ○ ended ─╮
│                                                                                                                      │
│  init has printed nothing in its last run (exit code 1).                                                             │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                         ╭─ Container ──────────────────────────────────────────────────────╮                         │
│                         │                                                                  │                         │
│                         │ all containers                                                   │                         │
│                         │▶init             init container   × CrashLoopBackOff   current   │                         │
│                         │ c                                 ◷ waiting                      │                         │
│                         │                                                                  │                         │
│                         ╰──────────────────────────────────────────────────── ⏎ pick  esc ─╯                         │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs init-crash -n lab -c init --tail=1000                                                     kubectl parity
  j/k move   ⏎ pick   esc close   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/init-crash · container init ─────────────────────────── ○ ended ─╮
│                                                                              │
│  init has printed nothing in its last run (exit code 1).                     │
│                                                                              │
│                                                                              │
│                                                                              │
│     ╭─ Container ──────────────────────────────────────────────────────╮     │
│     │                                                                  │     │
│     │ all containers                                                   │     │
│     │▶init             init container   × CrashLoopBackOff   current   │     │
│     │ c                                 ◷ waiting                      │     │
│     │                                                                  │     │
│     ╰──────────────────────────────────────────────────── ⏎ pick  esc ─╯     │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs init-crash -n lab -c init --tail=1000             kubectl parity
  j/k move  ⏎ pick  esc close  ? help  q quit
```

#### Log states

Each is shown at 80×24. In every one `Esc` closes the view. Any other failure than 403 shows `× Could not read the log: <safe text>` in the same place, with `r try again`.

Loading: the first read is under way.

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container chatty ─────────────────────────── ◌ reading ─╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                         ◌ reading the log of chatty…                         │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c chatty --tail=1000 -f            kubectl parity
  esc close  ? help  q quit
```

Empty, container running: no line yet.

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container chatty ───────────────────────── ● following ─╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                     chatty has not printed anything yet.                     │
│                    New lines appear here as they arrive.                     │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c chatty --tail=1000 -f            kubectl parity
  f pause  esc close  ? help  q quit
```

Container not started (here `lab/bad-image`, image cannot be pulled): there is nothing to read.

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/bad-image · container c ───────────────────────── ○ not started ─╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                 bad-image has not started: ImagePullBackOff.                 │
│                   There is no log until a container runs.                    │
│                        d describe shows why (events).                        │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs bad-image -n lab -c c --tail=1000                 kubectl parity
  esc close  ? help  q quit
```

Denied (403): the verb and the resource are named, and the app keeps running.

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container chatty ──────────────────────────── × denied ─╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                   × You may not read the log of lab/chatty                   │
│                      Kubernetes answered 403 Forbidden.                      │
│            Missing permission: get on pods/log in namespace lab.             │
│          Check it yourself:  kubectl auth can-i get pods/log -n lab          │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c chatty --tail=1000 -f            kubectl parity
  esc close  ? help  q quit
```

Stream ended by a dropped connection, with the dropped-lines counter and `r resume`:

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container chatty ───────────────────────────── ○ ended ─╮
│ line 10150                                                                   ▲
│ line 10151                                                                   ║
│ line 10152                                                                   ║
│ line 10153                                                                   ║
│ line 10154                                                                   ║
│ line 10155                                                                   ║
│ line 10156                                                                   ║
│ line 10157                                                                   ║
│ line 10158                                                                   ║
│ line 10159                                                                   ║
│ line 10160                                                                   ║
│ line 10161                                                                   ║
│ line 10162                                                                   ║
│ line 10163                                                                   ║
│ line 10164                                                                   █
│ ── stream ended: the connection to the API server dropped · r resume ──      ▼
╰─ 1204 older lines dropped ─────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c chatty --tail=1000 -f            kubectl parity
  r resume  / search  j/k scroll  g/G top / bottom  esc close  ? help  q quit
```

#### Search (`/`)

**Drawn 2026-12-29 in an unattended run, not yet seen by the user.** The parts are the same in all three views: log, describe and YAML.

- **Plain text, not a pattern;** case is ignored. A line counts once, however often it matches: `3 of 12 lines`, `12 lines` while no line is current, `1 line`, `no match`.
- **While typing** the first match from the top of the window down is current; without one the search starts again at the top. A match on screen does not scroll the view, any other is put in the middle. `↑` `↓` go to the previous / next match, `Enter` keeps the search, `Esc` clears it.
- **With a kept search** `n` and `N` go to the next / previous match and start again at the other end, `/` changes the text, the first `Esc` clears the search and the second closes the view.
- **`▶` in the first column** marks the current line, so colour is not the only sign. Every match on screen has the background of a selected row. All lines stay on screen and the `$` line does not change: nothing is filtered.
- **A match right of the edge:** the line starts with `…` a little before it.
- **Following** pauses once a line is current; `f` or `G` follow again. Clearing the search does not.
- **The current line stays on its text** while old lines fall off. When it has been dropped itself, no line is current and `n` goes on from the top of the window. Another container, the previous run or `r` keep the text and drop the current line.
- **The prompt takes the last row of the body.** A paused window keeps its first line when the prompt comes or goes, one that follows keeps its newest.
- `/` does nothing while the log is empty or still being read, or while the container list is open; `Esc` closes that list before it clears the search.
- **Key line:** `/ search` stands before `j/k scroll`. A kept search puts `n/N next / previous` first and says `esc clear search` instead of `esc close`; the bottom border says it too, also where the key line has no room for it.

While typing (`/ line 11187` on `lab/chatty`), 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container c ───────────────────────────────────────────────────────────────────────── ○ paused ─╮
│ line 111857                                                                                                          ▲
│ line 111858                                                                                                          ║
│ line 111859                                                                                                          ║
│ line 111860                                                                                                          ║
│ line 111861                                                                                                          ║
│ line 111862                                                                                                          ║
│ line 111863                                                                                                          ║
│ line 111864                                                                                                          ║
│ line 111865                                                                                                          ║
│ line 111866                                                                                                          ║
│ line 111867                                                                                                          ║
│ line 111868                                                                                                          ║
│ line 111869                                                                                                          ║
│▶line 111870                                                                                                          ║
│ line 111871                                                                                                          ║
│ line 111872                                                                                                          ║
│ line 111873                                                                                                          ║
│ line 111874                                                                                                          █
│ line 111875                                                                                                          ║
│ line 111876                                                                                                          ║
│ line 111877                                                                                                          ║
│ line 111878                                                                                                          ║
│ line 111879                                                                                                          ║
│ line 111880                                                                                                          ║
│ line 111881                                                                                                          ║
│ line 111882                                                                                                          ║
│ line 111883                                                                                                          ║
│ / line 11187█   1 of 10 lines                                                                                        ▼
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc clear ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c c --tail=1000 -f                                                        kubectl parity
  type to search   ⏎ keep   esc clear   ↑↓ previous / next
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container c ───────────────────────────────── ○ paused ─╮
│ line 111863                                                                  ▲
│ line 111864                                                                  ║
│ line 111865                                                                  ║
│ line 111866                                                                  ║
│ line 111867                                                                  ║
│ line 111868                                                                  ║
│ line 111869                                                                  ║
│▶line 111870                                                                  ║
│ line 111871                                                                  ║
│ line 111872                                                                  ║
│ line 111873                                                                  █
│ line 111874                                                                  ║
│ line 111875                                                                  ║
│ line 111876                                                                  ║
│ line 111877                                                                  ║
│ / line 11187█   1 of 10 lines                                                ▼
╰────────────────────────────────────────────────────────────────── esc clear ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c c --tail=1000 -f                kubectl parity
  type to search  ⏎ keep  esc clear  ↑↓ previous / next
```

Kept with `Enter`, then `n`, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container c ───────────────────────────────────────────────────────────────────────── ○ paused ─╮
│ line 111857                                                                                                          ▲
│ line 111858                                                                                                          ║
│ line 111859                                                                                                          ║
│ line 111860                                                                                                          ║
│ line 111861                                                                                                          ║
│ line 111862                                                                                                          ║
│ line 111863                                                                                                          ║
│ line 111864                                                                                                          ║
│ line 111865                                                                                                          ║
│ line 111866                                                                                                          ║
│ line 111867                                                                                                          ║
│ line 111868                                                                                                          ║
│ line 111869                                                                                                          ║
│ line 111870                                                                                                          ║
│▶line 111871                                                                                                          ║
│ line 111872                                                                                                          ║
│ line 111873                                                                                                          ║
│ line 111874                                                                                                          █
│ line 111875                                                                                                          ║
│ line 111876                                                                                                          ║
│ line 111877                                                                                                          ║
│ line 111878                                                                                                          ║
│ line 111879                                                                                                          ║
│ line 111880                                                                                                          ║
│ line 111881                                                                                                          ║
│ line 111882                                                                                                          ║
│ line 111883                                                                                                          ║
│ / line 11187   2 of 10 lines                                                                                         ▼
╰─────────────────────────────────────────────────────────────────────────────────────────────────── esc clear search ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c c --tail=1000 -f                                                        kubectl parity
  n/N next / previous   f follow   p previous run   / search   j/k scroll   g/G top / bottom   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Logs · lab/chatty · container c ───────────────────────────────── ○ paused ─╮
│ line 111863                                                                  ▲
│ line 111864                                                                  ║
│ line 111865                                                                  ║
│ line 111866                                                                  ║
│ line 111867                                                                  ║
│ line 111868                                                                  ║
│ line 111869                                                                  ║
│ line 111870                                                                  ║
│▶line 111871                                                                  ║
│ line 111872                                                                  ║
│ line 111873                                                                  █
│ line 111874                                                                  ║
│ line 111875                                                                  ║
│ line 111876                                                                  ║
│ line 111877                                                                  ║
│ / line 11187   2 of 10 lines                                                 ▼
╰─────────────────────────────────────────────────────────── esc clear search ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs chatty -n lab -c c --tail=1000 -f                kubectl parity
  n/N next / previous  f follow  p previous run  / search  ? help  q quit
```

Without a match only the prompt differs: ` / zzz   no match`.

### Describe (`d`)

Plain language, in k8rs's own wording, like the Resources describe: facts first, conditions with `✓` (fine) and `×` (not), then events. It is not `kubectl describe`'s output; the `$` line names that command. A pod's "What it means" is the `why` sentence of its finding, the same text as the popup, and the section is left out for a pod no rule flags.

- **Pod sections:** Name, Namespace, Node and pod IP, Created, Labels (a row only when there are some), Status and QoS, What it means, Containers (init containers marked `init`; each with image, requests and limits, state, last run, restarts, ready), Conditions when the pod has them (`DisruptionTarget` and `PodResizePending` are `×` when true; in every describe a condition whose type k8rs does not know has the neutral mark, its status and its message, `· example.com/gate  True · checked`, because its name does not say whether True is good; a readiness gate of the pod is `×` until it is `True`, because it keeps the pod from being ready; a pod that completed has `·` for what is not ready any more, `· Ready  False · PodCompleted`; so has a pod in the first 5 minutes after its start and one that is being deleted, while no rule finds a problem with it and, for the start, none of its containers restarted: user, 2027-01-01), Network policies, Events.
- **Node sections:** Name, Roles, Created, Status and kubelet version, Addresses, System, Taints, Capacity (allocatable is shown only where it differs), the number of pods on it, Conditions (a good condition is `✓` whatever its raw value: `✓ MemoryPressure  no`), Events.
- **Events table:** columns TYPE, REASON, AGE, FROM, MESSAGE; the events of this object only, oldest first like kubectl. AGE is the last time seen, with `(x19)` when the event repeated. `Warning` is in the warn colour and the word is always there. FROM is cut at 28 characters with `…`, so a long source never pushes MESSAGE off the screen (user, 2026-12-24). MESSAGE is cut with `…`; a Warning whose row does not fit in 76 columns (with room for an age of 14 characters, so that time alone moves no line) has its message below the row, whole and in the same colour, because it says why (decided 2026-12-31). What follows the `?` of an address in it, or a command it repeats, is always `…`, as in Problems; the same holds for "What it means" (user, 2026-12-24).
- **Events states.** The view opens at once and the events section fills in: `Events  ◌ reading…` while they load, `Events  none` when there are none, and `Events  × cannot be read: 403 Forbidden (list + watch events in demo)` (user, 2026-12-25) when denied. The rest of the view stays.
- **Network policies** (drafted 2026-12-25 in an unattended run, approved by the user the same day). The policies of the pod's namespace whose selector matches its labels, one row each: the name and the directions the policy limits. They are watched only while the view is open. The rest of the view never waits for them. The `$` line stays `kubectl describe pod`, although kubectl prints no policies there; `kubectl get networkpolicy -n <namespace>` lists them all.

  | State | Row |
  |---|---|
  | a policy selects the pod | `lab/web-allow-all (Ingress)`, `shop/api (Ingress, Egress)` |
  | no policy selects it | `none` |
  | loading | `◌ reading…` |
  | 403 | `× cannot be read: 403 Forbidden (list + watch networkpolicies in lab)` |
  | 401 | `× cannot be read: login expired` |
  | 404 | `× cannot be read: this cluster has no networkpolicies` |
  | anything else | `× cannot be read: <reason>` |

- **Scrolling.** `j` `k` `↑` `↓` `g` `G`. The scrollbar shows when the text is longer than the view: this pod's describe scrolls at both sizes.
- **Search** (`/`, drawn 2026-12-29 in an unattended run, not yet seen by the user). As in a log (see "Search" under Logs), with these differences:
  - Every line of the view is searched, headings too, as the text it has before it is cut at the edge, so the part of an event's message right of the edge counts too. A text that goes on in the next line (a condition, a warning event) is searched line by line, so words on both sides of the break are not found together. k8rs keeps the first line of a message, at most 400 characters, and ends it with `…` when more followed; what follows is not found, and `Enter` on the event in the Events kind shows it (up to 4096 bytes). Values k8rs does not show here (env, commands, ConfigMap values) are not in the text, so they are never found.
  - The view can change under a kept search. The current line keeps its place: when the text there no longer matches, no line is marked, and `n` / `N` go on from that place.
  - `/` does nothing until the object has arrived.
  - **Key line:** `/ search` stands after `esc close`. A kept search puts `n/N next / previous` first and says `esc clear search`.

Pod describe (`d` on `demo/api`), 120×36, after `G`:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pod · demo/api · describe ──────────────────────────────────────────────────────────────────────────────────────────╮
│  Node          k8rs-control-plane   pod IP 10.244.0.4                                                                ▲
│  Created       2026-12-16 21:50 UTC (8d ago)                                                                         ║
│  Status        CrashLoopBackOff   QoS BestEffort                                                                     █
│                                                                                                                      █
│  What it means                                                                                                       █
│    It crashed (exit code 1); Kubernetes waits longer before each restart                                             █
│                                                                                                                      █
│  Containers                                                                                                          █
│    api   busybox:1.36.1   requests none   limits none                                                                █
│      state     × waiting · CrashLoopBackOff                                                                          █
│      last run  Terminated · Error · exit code 1 · ran 2s                                                             █
│      restarts  1012   ready no                                                                                       █
│                                                                                                                      █
│  Conditions                                                                                                          █
│    ✓ PodReadyToStartContainers   ✓ Initialized   ✓ PodScheduled                                                      █
│    × Ready  containers with unready status: [api]                                                                    █
│    × ContainersReady  containers with unready status: [api]                                                          █
│                                                                                                                      █
│  Network policies                                                                                                    █
│    none                                                                                                              █
│                                                                                                                      █
│  Events (3)                                                                                                          █
│  TYPE    REASON   AGE           FROM    MESSAGE                                                                      █
│  Normal  Created  40m (x176)    kubelet Container created                                                            █
│  Warning BackOff  5m7s (x795)   kubelet                                                                              █
│      Back-off restarting failed container api in pod                                                                 █
│      api_demo(55356fc3-9b8c-415a-9f0e-1c2d3e4f5a6b)                                                                  █
│  Normal  Pulled   3m51s (x183)  kubelet Container image "busybox:1.36.1" already present on machine and can be acce… ▼
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod api -n demo                                                                      kubectl parity
  j/k scroll   g/G top / bottom   esc close   / search   ? help   q quit
```

The same at 80×24, at the top:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pod · demo/api · describe ──────────────────────────────────────────────────╮
│  Name          api                                                           ▲
│  Namespace     demo                                                          █
│  Node          k8rs-control-plane   pod IP 10.244.0.4                        █
│  Created       2026-12-16 21:50 UTC (8d ago)                                 █
│  Status        CrashLoopBackOff   QoS BestEffort                             █
│                                                                              █
│  What it means                                                               █
│    It crashed (exit code 1); Kubernetes waits longer before each restart     █
│                                                                              █
│  Containers                                                                  ║
│    api   busybox:1.36.1   requests none   limits none                        ║
│      state     × waiting · CrashLoopBackOff                                  ║
│      last run  Terminated · Error · exit code 1 · ran 2s                     ║
│      restarts  1012   ready no                                               ║
│                                                                              ║
│  Conditions                                                                  ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod api -n demo                              kubectl parity
  j/k scroll  g/G top / bottom  esc close  / search  ? help  q quit
```

At 80×24 after `G`: a warning goes on below its row, any other MESSAGE is cut:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pod · demo/api · describe ──────────────────────────────────────────────────╮
│                                                                              ▲
│  Conditions                                                                  ║
│    ✓ PodReadyToStartContainers   ✓ Initialized   ✓ PodScheduled              ║
│    × Ready  containers with unready status: [api]                            ║
│    × ContainersReady  containers with unready status: [api]                  ║
│                                                                              ║
│  Network policies                                                            ║
│    none                                                                      █
│                                                                              █
│  Events (3)                                                                  █
│  TYPE    REASON   AGE           FROM    MESSAGE                              █
│  Normal  Created  40m (x176)    kubelet Container created                    █
│  Warning BackOff  5m8s (x795)   kubelet                                      █
│      Back-off restarting failed container api in pod                         █
│      api_demo(55356fc3-9b8c-415a-9f0e-1c2d3e4f5a6b)                          █
│  Normal  Pulled   3m52s (x183)  kubelet Container image "busybox:1.36.1" al… ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod api -n demo                              kubectl parity
  j/k scroll  g/G top / bottom  esc close  / search  ? help  q quit
```

Node describe (`d` on `k8rs-control-plane`), 120×36. The text fits, so there is no scrollbar:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview  [2 Nodes]  3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Node · k8rs-control-plane · describe ───────────────────────────────────────────────────────────────────────────────╮
│  Name          k8rs-control-plane                                                                                    │
│  Roles         control-plane                                                                                         │
│  Created       2026-12-16 21:49 UTC (8d ago)                                                                         │
│  Status        Ready   kubelet v1.37.0                                                                               │
│  Addresses     InternalIP 172.18.0.2                                                                                 │
│  System        Debian GNU/Linux 13 (trixie) · kernel 7.3.9-1-cachyos (amd64) · containerd://2.3.4                    │
│  Taints        none                                                                                                  │
│                                                                                                                      │
│  Capacity      12 CPU · 23.2 GiB memory · 110 pods   (allocatable is the same)                                       │
│  Pods          31 on this node                                                                                       │
│                                                                                                                      │
│  Conditions                                                                                                          │
│    ✓ Ready           KubeletReady                                                                                    │
│    ✓ MemoryPressure  no · KubeletHasSufficientMemory                                                                 │
│    ✓ DiskPressure    no · KubeletHasNoDiskPressure                                                                   │
│    ✓ PIDPressure     no · KubeletHasSufficientPID                                                                    │
│                                                                                                                      │
│  Events  none                                                                                                        │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe node k8rs-control-plane                                                              kubectl parity
  j/k scroll   g/G top / bottom   esc close   / search   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview  [2 Nodes]  3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Node · k8rs-control-plane · describe ───────────────────────────────────────╮
│  Name          k8rs-control-plane                                            ▲
│  Roles         control-plane                                                 █
│  Created       2026-12-16 21:49 UTC (8d ago)                                 █
│  Status        Ready   kubelet v1.37.0                                       █
│  Addresses     InternalIP 172.18.0.2                                         █
│  System        Debian GNU/Linux 13 (trixie) · kernel 7.3.9-1-cachyos (amd64… █
│  Taints        none                                                          █
│                                                                              █
│  Capacity      12 CPU · 23.2 GiB memory · 110 pods   (allocatable is the sa… █
│  Pods          31 on this node                                               █
│                                                                              █
│  Conditions                                                                  █
│    ✓ Ready           KubeletReady                                            █
│    ✓ MemoryPressure  no · KubeletHasSufficientMemory                         █
│    ✓ DiskPressure    no · KubeletHasNoDiskPressure                           ║
│    ✓ PIDPressure     no · KubeletHasSufficientPID                            ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe node k8rs-control-plane                      kubectl parity
  j/k scroll  g/G top / bottom  esc close  / search  ? help  q quit
```

Search while typing (`/ back` on `lab/crash`), 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pod · lab/crash · describe ─────────────────────────────────────────────────────────────────────────────────────────╮
│  Name          crash                                                                                                 ▲
│  Namespace     lab                                                                                                   █
│  Node          k8rs-control-plane   pod IP 10.244.0.63                                                               █
│  Created       2026-12-26 18:32 UTC (2d15h ago)                                                                      █
│▶ Status        CrashLoopBackOff   QoS BestEffort                                                                     █
│                                                                                                                      █
│  What it means                                                                                                       █
│    It crashed (exit code 1); Kubernetes waits longer before each restart                                             █
│                                                                                                                      █
│  Containers                                                                                                          █
│    c   busybox:1.36.1   requests none   limits none                                                                  █
│      state     × waiting · CrashLoopBackOff                                                                          █
│      last run  Terminated · Error · exit code 1 · ran 0s                                                             █
│      restarts  273   ready no                                                                                        █
│                                                                                                                      █
│  Conditions                                                                                                          █
│    ✓ PodReadyToStartContainers   ✓ Initialized   ✓ PodScheduled                                                      █
│    × Ready  containers with unready status: [c]                                                                      █
│    × ContainersReady  containers with unready status: [c]                                                            █
│                                                                                                                      █
│  Network policies                                                                                                    █
│    none                                                                                                              █
│                                                                                                                      █
│  Events (3)                                                                                                          █
│  TYPE    REASON   AGE           FROM    MESSAGE                                                                      █
│  Normal  Created  24m (x41)     kubelet Container created                                                            █
│  Warning BackOff  4m45s (x183)  kubelet                                                                              █
│ / back█   1 of 4 lines                                                                                               ▼
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc clear ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod crash -n lab                                                                     kubectl parity
  type to search   ⏎ keep   esc clear   ↑↓ previous / next
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pod · lab/crash · describe ─────────────────────────────────────────────────╮
│  Name          crash                                                         ▲
│  Namespace     lab                                                           █
│  Node          k8rs-control-plane   pod IP 10.244.0.63                       █
│  Created       2026-12-26 18:32 UTC (2d15h ago)                              █
│▶ Status        CrashLoopBackOff   QoS BestEffort                             █
│                                                                              █
│  What it means                                                               █
│    It crashed (exit code 1); Kubernetes waits longer before each restart     █
│                                                                              █
│  Containers                                                                  ║
│    c   busybox:1.36.1   requests none   limits none                          ║
│      state     × waiting · CrashLoopBackOff                                  ║
│      last run  Terminated · Error · exit code 1 · ran 0s                     ║
│      restarts  273   ready no                                                ║
│                                                                              ║
│ / back█   1 of 4 lines                                                       ▼
╰────────────────────────────────────────────────────────────────── esc clear ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod crash -n lab                             kubectl parity
  type to search  ⏎ keep  esc clear  ↑↓ previous / next
```

Kept with `Enter`, then `n`, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pod · lab/crash · describe ─────────────────────────────────────────────────────────────────────────────────────────╮
│  Name          crash                                                                                                 ▲
│  Namespace     lab                                                                                                   █
│  Node          k8rs-control-plane   pod IP 10.244.0.63                                                               █
│  Created       2026-12-26 18:32 UTC (2d15h ago)                                                                      █
│  Status        CrashLoopBackOff   QoS BestEffort                                                                     █
│                                                                                                                      █
│  What it means                                                                                                       █
│    It crashed (exit code 1); Kubernetes waits longer before each restart                                             █
│                                                                                                                      █
│  Containers                                                                                                          █
│    c   busybox:1.36.1   requests none   limits none                                                                  █
│▶     state     × waiting · CrashLoopBackOff                                                                          █
│      last run  Terminated · Error · exit code 1 · ran 0s                                                             █
│      restarts  273   ready no                                                                                        █
│                                                                                                                      █
│  Conditions                                                                                                          █
│    ✓ PodReadyToStartContainers   ✓ Initialized   ✓ PodScheduled                                                      █
│    × Ready  containers with unready status: [c]                                                                      █
│    × ContainersReady  containers with unready status: [c]                                                            █
│                                                                                                                      █
│  Network policies                                                                                                    █
│    none                                                                                                              █
│                                                                                                                      █
│  Events (3)                                                                                                          █
│  TYPE    REASON   AGE           FROM    MESSAGE                                                                      █
│  Normal  Created  24m (x41)     kubelet Container created                                                            █
│  Warning BackOff  4m46s (x183)  kubelet                                                                              █
│ / back   2 of 4 lines                                                                                                ▼
╰─────────────────────────────────────────────────────────────────────────────────────────────────── esc clear search ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod crash -n lab                                                                     kubectl parity
  n/N next / previous   j/k scroll   g/G top / bottom   esc clear search   / search   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pod · lab/crash · describe ─────────────────────────────────────────────────╮
│  Name          crash                                                         ▲
│  Namespace     lab                                                           █
│  Node          k8rs-control-plane   pod IP 10.244.0.63                       █
│  Created       2026-12-26 18:32 UTC (2d15h ago)                              █
│  Status        CrashLoopBackOff   QoS BestEffort                             █
│                                                                              █
│  What it means                                                               █
│    It crashed (exit code 1); Kubernetes waits longer before each restart     █
│                                                                              █
│  Containers                                                                  ║
│    c   busybox:1.36.1   requests none   limits none                          ║
│▶     state     × waiting · CrashLoopBackOff                                  ║
│      last run  Terminated · Error · exit code 1 · ran 0s                     ║
│      restarts  273   ready no                                                ║
│                                                                              ║
│ / back   2 of 4 lines                                                        ▼
╰─────────────────────────────────────────────────────────── esc clear search ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod crash -n lab                             kubectl parity
  n/N next / previous  j/k scroll  g/G top / bottom  ? help  q quit
```

### YAML (`y`)

The object as `kubectl get … -o yaml` prints it (without `managedFields`, as kubectl does). Keys are in the accent colour, values in text. Scrolls like describe, with a scrollbar.

- **Hidden values.** Every environment variable's `value:` is replaced by `<hidden · v reveals>`, and the `kubectl.kubernetes.io/last-applied-configuration` annotation (it holds a copy of the whole spec, env values included) is left out while values are hidden; `v` brings it back. `valueFrom` references are shown, because they are names, not values. The same rule applies to the pod templates of workloads and to every value of a ConfigMap; a binary value reads `hidden+v+reveals`, because YAML holds it as base64. A StorageClass's `parameters` and `mountOptions` and a PersistentVolume's `csi.volumeAttributes`, `flexVolume.options` and `mountOptions` are hidden too (user, 2026-12-24): an admin can put a password there. So are `csi.volumeAttributes` and `flexVolume.options` of the volumes written inside a pod or a workload's pod template. Their keys stay visible. In the same places the `value` of every `httpGet.httpHeaders` entry of a probe or lifecycle hook is hidden, its name stays visible; what follows the first `?` of an `httpGet.path` is hidden, the path before it stays visible (`/health?<hidden · v reveals>`); and so is the whole `gitRepo.repository` address of a volume; `revision` and `directory` stay visible (user, 2026-12-24). A failed probe or hook repeats such a query in the container's status: in every `message` under `state` and `lastState` of a pod's container statuses, what follows the `?` of an `http://` or `https://` address, or of the path in `HTTP lifecycle hook (<path>)`, is hidden too, and the text around it stays (user, 2026-12-24). The same goes for the other messages under `status`: those of the conditions of every kind (a Gateway's listeners and an HTTPRoute's parents included), the `status.message` of a pod and a PersistentVolume, and the volume and device health messages of a pod or a PersistentVolumeClaim. A container's `command` and `args` and a probe's or hook's `exec.command` are hidden too, in init and ephemeral containers and in pod templates as well, because a password can be written there: every entry reads `<hidden · v reveals>`, the program name included, so the number of entries stays visible. In the same `status` messages, a command the kubelet repeats (a failed exec hook, a program that was not found) is hidden as a whole, in the forms listed under Problems. Other annotations that repeat the object, on the object or on a template inside it, are left out the same way, here until `v` and in describe always: kapp's `kapp.k14s.io/original`, `original-diff` and `original-diff-full`, Rancher's `objectset.rio.cattle.io/applied`, the Banzai Cloud operators' `banzaicloud.com/last-applied`, any whose key holds `/last-handled-configuration` or ends in kopf's hash of that name (operators built on kopf), any whose value is a base64 zip or gzip (it starts with `UEsDB` or `H4sI`), and any whose value is JSON with an `apiVersion`, a `spec` or a list of whole containers (CloudNativePG's `cnpg.io/podSpec`, Istio's `proxy.istio.io/overrides`). The same goes for the annotations in a Gateway's `spec.infrastructure`; the values of the others there are hidden, as on a Service. So is `kubernetes.io/change-cause`, also when it is a plain note: `kubectl … --record` writes its own command line there, `set env` values included. A tab is drawn as four spaces.
- **Reveal.** `v` shows the values and `v` again hides them. The top border says `values hidden` or `values shown`, and the hint reads `v reveal values` or `v hide values`. Closing the view hides them again: a reopened view always starts hidden.
- **Annotations of an Ingress, a Service, a Gateway, a GatewayClass and an HTTPRoute, and those in a Gateway's `spec.infrastructure`** (user, 2026-12-29). A Gateway's controller copies the ones in `spec.infrastructure` to the Service it makes, and Istio copies the Gateway's own when there are none. Every value reads `<hidden · v reveals>` and its key stays visible, because an ingress controller or a load balancer takes settings there, a password or an `Authorization` header among them. Those that repeat the object are left out, as everywhere. The describe view shows only the keys (`Annotation    nginx.ingress.kubernetes.io/configuration-snippet`) and has no `v`.
- **Annotations of an object made from a Gateway** (user, 2026-12-29). An object of any kind with the label `gateway.networking.k8s.io/gateway-name` is treated the same way, the pod template inside it included, and so is a template that has the label itself: Istio copies the Gateway's annotations to the Deployment, its pods and the HorizontalPodAutoscaler too, and sets that label. Those of every other workload stay visible.
- **When `v` is offered.** Only for an object that has something hidden; a node's YAML has no `v`, unless a condition's message holds an address with a `?` or a password, or a command.
- **Long lines** (user, 2026-12-24). A line wider than the view goes on in the rows below, so `j` and `G` reach its end. Each of those rows starts at the line's own indentation (at most half the width) with a muted `↪`, so it is not taken for a new YAML line. The scrollbar counts screen rows.
- **Cut lines.** A line over 4 KiB ends there, and a muted row under it says how much is shown: `↪ … cut here: 4 KiB of 37 KiB shown`, the total rounded up. The `$` line prints the whole value.
- Secrets are not listed by k8rs at all, so their data never reaches this view.
- **Search** (`/`, drawn 2026-12-29 in an unattended run, not yet seen by the user). As in a log (see "Search" under Logs), with these differences:
  - Only the text of the view is searched, so a hidden value is never found. Without a match the prompt says so whenever values are hidden: `no match · hidden values are not searched`. It says it for every text, so it tells nothing about a value.
  - `v` keeps the search text and drops the current line. After it the values are searched once they have arrived; until then the prompt still says that they are not. After the second `v` nothing is searched until the hidden text is there.
  - A long line counts once. `▶` stands at the row in which its first match starts, and that row is brought on screen; a match over two rows is marked in both. The part of a line over 4 KiB that is cut is not searched, nor is the row that says so.
  - `/` does nothing until the object has arrived.
  - **Key line:** `/ search` stands before `j/k scroll`. A kept search puts `n/N next / previous` first and says `esc clear search`. At 80 columns the key line with `v` has no room for `esc`; the bottom border always names it.

YAML (`y` on `demo/api`), 120×36, at the top. The last-applied annotation is left out:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                    kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pod · demo/api · YAML ────────────────────────────────────────────────────────────────────────────── values hidden ─╮
│ apiVersion: v1                                                                                                       ▲
│ kind: Pod                                                                                                            █
│ metadata:                                                                                                            █
│   creationTimestamp: "2026-12-16T21:50:15Z"                                                                          ║
│   generation: 1                                                                                                      ║
│   name: api                                                                                                          ║
│   namespace: demo                                                                                                    ║
│   resourceVersion: "3434"                                                                                            ║
│   uid: 55356fc3-9b8c-415a-a106-c8bb8d446fe6                                                                          ║
│ spec:                                                                                                                ║
│   containers:                                                                                                        ║
│   - command:                                                                                                         ║
│     - <hidden · v reveals>                                                                                           ║
│     - <hidden · v reveals>                                                                                           ║
│     - <hidden · v reveals>                                                                                           ║
│     image: busybox:1.36.1                                                                                            ║
│     imagePullPolicy: IfNotPresent                                                                                    ║
│     name: api                                                                                                        ║
│     resources: {}                                                                                                    ║
│     terminationMessagePath: /dev/termination-log                                                                     ║
│     terminationMessagePolicy: File                                                                                   ║
│     volumeMounts:                                                                                                    ║
│     - mountPath: /var/run/secrets/kubernetes.io/serviceaccount                                                       ║
│       name: kube-api-access-72rpg                                                                                    ║
│       readOnly: true                                                                                                 ║
│   dnsPolicy: ClusterFirst                                                                                            ║
│   enableServiceLinks: true                                                                                           ║
│   nodeName: k8rs-worker                                                                                              ▼
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pod api -n demo -o yaml                                                                    kubectl parity
  v reveal values   / search   j/k scroll   g/G top / bottom   esc close   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pod · demo/api · YAML ────────────────────────────────────── values hidden ─╮
│ apiVersion: v1                                                               ▲
│ kind: Pod                                                                    █
│ metadata:                                                                    █
│   creationTimestamp: "2026-12-16T21:50:15Z"                                  ║
│   generation: 1                                                              ║
│   name: api                                                                  ║
│   namespace: demo                                                            ║
│   resourceVersion: "3434"                                                    ║
│   uid: 55356fc3-9b8c-415a-a106-c8bb8d446fe6                                  ║
│ spec:                                                                        ║
│   containers:                                                                ║
│   - command:                                                                 ║
│     - <hidden · v reveals>                                                   ║
│     - <hidden · v reveals>                                                   ║
│     - <hidden · v reveals>                                                   ║
│     image: busybox:1.36.1                                                    ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pod api -n demo -o yaml                            kubectl parity
  v reveal values  / search  j/k scroll  g/G top / bottom  ? help  q quit
```

YAML scrolled to the env section of `kube-system/kindnet-447qh`, 120×36. The two plain values are hidden; the `valueFrom` ones are shown:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                    kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pod · kube-system/kindnet-447qh · YAML ───────────────────────────────────────────────────────────── values hidden ─╮
│   containers:                                                                                                        ▲
│   - env:                                                                                                             ║
│     - name: HOST_IP                                                                                                  ║
│       valueFrom:                                                                                                     ║
│         fieldRef:                                                                                                    ║
│           apiVersion: v1                                                                                             █
│           fieldPath: status.hostIP                                                                                   █
│     - name: POD_IP                                                                                                   █
│       valueFrom:                                                                                                     ║
│         fieldRef:                                                                                                    ║
│           apiVersion: v1                                                                                             ║
│           fieldPath: status.podIP                                                                                    ║
│     - name: POD_SUBNET                                                                                               ║
│       value: <hidden · v reveals>                                                                                    ║
│     - name: CONTROL_PLANE_ENDPOINT                                                                                   ║
│       value: <hidden · v reveals>                                                                                    ║
│     image: docker.io/kindest/kindnetd:v20260820-69b56db7                                                             ║
│     imagePullPolicy: IfNotPresent                                                                                    ║
│     name: kindnet-cni                                                                                                ║
│     resources:                                                                                                       ║
│       requests:                                                                                                      ║
│         cpu: 100m                                                                                                    ║
│         memory: 50Mi                                                                                                 ║
│     securityContext:                                                                                                 ║
│       capabilities:                                                                                                  ║
│         add:                                                                                                         ║
│         - NET_RAW                                                                                                    ║
│         - NET_ADMIN                                                                                                  ▼
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pod kindnet-447qh -n kube-system -o yaml                                                   kubectl parity
  v reveal values   / search   j/k scroll   g/G top / bottom   esc close   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pod · kube-system/kindnet-447qh · YAML ───────────────────── values hidden ─╮
│   containers:                                                                ▲
│   - env:                                                                     ║
│     - name: HOST_IP                                                          ║
│       valueFrom:                                                             █
│         fieldRef:                                                            ║
│           apiVersion: v1                                                     ║
│           fieldPath: status.hostIP                                           ║
│     - name: POD_IP                                                           ║
│       valueFrom:                                                             ║
│         fieldRef:                                                            ║
│           apiVersion: v1                                                     ║
│           fieldPath: status.podIP                                            ║
│     - name: POD_SUBNET                                                       ║
│       value: <hidden · v reveals>                                            ║
│     - name: CONTROL_PLANE_ENDPOINT                                           ║
│       value: <hidden · v reveals>                                            ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pod kindnet-447qh -n kube-system -o yaml           kubectl parity
  v reveal values  / search  j/k scroll  g/G top / bottom  ? help  q quit
```

After `v`, at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pod · kube-system/kindnet-447qh · YAML ────────────────────── values shown ─╮
│   containers:                                                                ▲
│   - env:                                                                     ║
│     - name: HOST_IP                                                          ║
│       valueFrom:                                                             █
│         fieldRef:                                                            ║
│           apiVersion: v1                                                     ║
│           fieldPath: status.hostIP                                           ║
│     - name: POD_IP                                                           ║
│       valueFrom:                                                             ║
│         fieldRef:                                                            ║
│           apiVersion: v1                                                     ║
│           fieldPath: status.podIP                                            ║
│     - name: POD_SUBNET                                                       ║
│       value: 10.244.0.0/16                                                   ║
│     - name: CONTROL_PLANE_ENDPOINT                                           ║
│       value: k8rs-control-plane:6443                                         ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pod kindnet-447qh -n kube-system -o yaml           kubectl parity
  v hide values  / search  j/k scroll  g/G top / bottom  ? help  q quit
```

A ConfigMap with one 37 KiB line, after `v` and `G`, at 80×24 (120×36 is the same with longer rows):

```text
 ⬢ k8rs │ v1.37.0                                        kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
╭─ ConfigMap · lab/long-cut · YAML ───────────────────────────── values shown ─╮
│   ↪ 567890123456789012345678901234567890123456789012345678901234567890123456 ▲
│   ↪ 789012345678901234567890123456789012345678901234567890123456789012345678 ║
│   ↪ 901234567890123456789012345678901234567890123456789012345678901234567890 ║
│   ↪ 123456789012345678901234567890123456789012345678901234567890123456789012 ║
│   ↪ 345678901234567890123456789012345678901234567890123456789012345678901234 ║
│   ↪ 567890123456789012345678901234567890123456789012345678901234567890123456 ║
│   ↪ 789012345678901234567890123456789012345678901234567890123456789012345678 ║
│   ↪ 901234567890123456789012345678901234567890123456789012345678901234567890 ║
│   ↪ 123456789012345678901234567890123456789012345678901234567890             ║
│   ↪ … cut here: 4 KiB of 37 KiB shown                                        ║
│ metadata:                                                                    ║
│   creationTimestamp: "2026-12-24T06:49:46Z"                                  ║
│   name: long-cut                                                             █
│   namespace: lab                                                             █
│   resourceVersion: "314725"                                                  █
│   uid: 9f68d1ad-f373-431e-8a27-026b3dc33fd1                                  ▼
╰────────────────────────────────────────────────────────────────── esc close ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get configmap long-cut -n lab -o yaml                  kubectl parity
  v hide values  / search  j/k scroll  g/G top / bottom  ? help  q quit
```

A search for a hidden value (`/ dummy` on `lab/app-settings`), while typing, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ ConfigMap · lab/app-settings · YAML ───────────────────────────────────────────────────────────────── values hidden ╮
│ apiVersion: v1                                                                                                       │
│ kind: ConfigMap                                                                                                      │
│ data:                                                                                                                │
│   greeting: <hidden · v reveals>                                                                                     │
│ metadata:                                                                                                            │
│   creationTimestamp: "2026-12-24T17:26:24Z"                                                                          │
│   name: app-settings                                                                                                 │
│   namespace: lab                                                                                                     │
│   resourceVersion: "429243"                                                                                          │
│   uid: 57008ed3-8626-4c26-900d-6755c72a6d7d                                                                          │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ / dummy█   no match · hidden values are not searched                                                                 │
╰────────────────────────────────────────────────────────────────────────────────────────────────────────── esc clear ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get configmap app-settings -n lab -o yaml                                                     kubectl parity
  type to search   ⏎ keep   esc clear   ↑↓ previous / next
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ ConfigMap · lab/app-settings · YAML ───────────────────────── values hidden ╮
│ apiVersion: v1                                                               │
│ kind: ConfigMap                                                              │
│ data:                                                                        │
│   greeting: <hidden · v reveals>                                             │
│ metadata:                                                                    │
│   creationTimestamp: "2026-12-24T17:26:24Z"                                  │
│   name: app-settings                                                         │
│   namespace: lab                                                             │
│   resourceVersion: "429243"                                                  │
│   uid: 57008ed3-8626-4c26-900d-6755c72a6d7d                                  │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ / dummy█   no match · hidden values are not searched                         │
╰────────────────────────────────────────────────────────────────── esc clear ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get configmap app-settings -n lab -o yaml             kubectl parity
  type to search  ⏎ keep  esc clear  ↑↓ previous / next
```

The same search kept, after `v` and `n`, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ ConfigMap · lab/app-settings · YAML ────────────────────────────────────────────────────────────────── values shown ╮
│ apiVersion: v1                                                                                                       │
│ kind: ConfigMap                                                                                                      │
│ data:                                                                                                                │
│▶  greeting: dummy-value-k8rs                                                                                         │
│ metadata:                                                                                                            │
│   annotations:                                                                                                       │
│     kubectl.kubernetes.io/last-applied-configuration: |                                                              │
│       {"apiVersion":"v1","data":{"greeting":"dummy-value-k8rs"},"kind":"ConfigMap","metadata":{"annotations":{},"nam │
│       ↪ e":"app-settings","namespace":"lab"}}                                                                        │
│   creationTimestamp: "2026-12-24T17:26:24Z"                                                                          │
│   name: app-settings                                                                                                 │
│   namespace: lab                                                                                                     │
│   resourceVersion: "429243"                                                                                          │
│   uid: 57008ed3-8626-4c26-900d-6755c72a6d7d                                                                          │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ / dummy   1 of 2 lines                                                                                               │
╰─────────────────────────────────────────────────────────────────────────────────────────────────── esc clear search ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get configmap app-settings -n lab -o yaml                                                     kubectl parity
  n/N next / previous   v hide values   / search   j/k scroll   g/G top / bottom   esc clear search   ? help   q quit
```

The same at 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ ConfigMap · lab/app-settings · YAML ────────────────────────── values shown ╮
│ apiVersion: v1                                                               │
│ kind: ConfigMap                                                              │
│ data:                                                                        │
│▶  greeting: dummy-value-k8rs                                                 │
│ metadata:                                                                    │
│   annotations:                                                               │
│     kubectl.kubernetes.io/last-applied-configuration: |                      │
│       {"apiVersion":"v1","data":{"greeting":"dummy-value-k8rs"},"kind":"Conf │
│       ↪ igMap","metadata":{"annotations":{},"name":"app-settings","namespace │
│       ↪ ":"lab"}}                                                            │
│   creationTimestamp: "2026-12-24T17:26:24Z"                                  │
│   name: app-settings                                                         │
│   namespace: lab                                                             │
│   resourceVersion: "429243"                                                  │
│   uid: 57008ed3-8626-4c26-900d-6755c72a6d7d                                  │
│ / dummy   1 of 2 lines                                                       │
╰─────────────────────────────────────────────────────────── esc clear search ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get configmap app-settings -n lab -o yaml             kubectl parity
  n/N next / previous  v hide values  / search  j/k scroll  ? help  q quit
```

## Write dialogs (Phase 6)

**Drawn and approved by the user 2026-12-25,** with three answers: the Problems and Nodes popups take their keys too, removing a protection asks for the context's name, and a running drain keeps the screen until it ends or `Esc` stops it. Drawn for `docs/decisions/014-write-operations.md`. Sample data is `kind-k8rs` with `seed` + `seed-extra` on that day; `worker-2` and `prod-eu` are made-up names, because that cluster has one node and its context is not a production one.

A dialog is 72 columns wide and at most 18 rows high, so it is **the same box at 120×36 and at 80×24**, centred over the tab. The first dialog is drawn in its frame at both sizes; the others are drawn once, as the box alone. The `$` line shows the kubectl command that does the same thing.

### Rules for every dialog

- **One order from top to bottom:** what will happen, warnings (`◷`), the context it happens in, the API server's verdict, the input if there is one. The keys that work are in the bottom border and on the key line.
- **`Enter` confirms, `Esc` cancels.** `Enter` works, and is named, only after the dry-run was accepted and every input is right. Until then the border says only `esc cancel`. A confirmation that came from a number says `esc back`: `Esc` goes back to the number.
- **`Enter` counts only once the accepted dialog has been drawn:** a key typed ahead of the answer, or in a window that is too small to show the dialog, confirms nothing.
- **The target is fixed when the dialog opens.** A change in the list behind it does not change it. A context switch closes it.
- **Inside a text input every letter is text,** `q` and `?` too; `Esc` cancels and Ctrl+C quits. While the dry-run of a pod delete or a drain is asked, letters do nothing and the key line names only `esc cancel`, because the name is asked for next (user, 2026-12-28). In a dialog without an input `?` and `q` work as in every popup; `q` counts as a cancel in the audit log.
- **A name or a number is typed by hand:** a paste into a dialog's input does nothing. Typing it is the moment to read it.
- **While a call is on its way** (`◌ Sending…`) no key works except Ctrl+C.
- **After it:** on success the dialog closes and the status line says so. On failure it stays open and says why, so a failure is never missed; `Esc` closes it only once it was on the screen.
- **The server's reason** goes through `strip_control` and `bounded` like all API text, and takes at most 3 rows.
- **`Esc` and `q` leave a `cancelled` line in the audit log** while the dry-run is asked or accepted. After a refusal or a failure there is nothing left to cancel: the border says `esc close`, and no line is written.
- **Leaving k8rs** waits up to 2 s for an audit line, or for the answer of a write that is on its way, and says on the terminal how that write ended or that it is not known. A disk that hangs does not hold it up; a line that may be missing is named: `the audit log may have no line for the cancel`, `… for the end of a forward`, or `… for the end of a shell` (the last one added 2026-12-29 in an unattended run, user to review). A line that was refused is named with its reason: `the audit log has no line for the cancel: <reason>`, `… for the end of a shell: <reason>` (the shell added 2026-12-29 in an unattended run, user to review). A shell that may be left is named too: `a sh may be left in the container c of lab/web-1` (user, 2026-12-29). When the end of a shell is not over in time, because the disk hangs, both are said, the container first: whether the `sh` ended is not known then (user, 2026-12-29). Both are said on leaving also when the status line said it before, because one row may cut it off and the next key takes it away. A write without an answer by then is named: `no answer yet about the restart of lab/web. It may have been done; check it before you try again`. A manual run names its Job: `no answer yet about the manual run of lab/tick. The Job lab/tick-manual-101503 may have been created; look for it before you try again` (user, 2026-12-30). When the context of a write was left, each of its lines starts with that context, whose name is not cut to 24 columns as in the status line: `In dev: the restart of lab/web: Done.` · `In dev: no answer yet about …` · `In dev: the audit log has no line for 2 cancels: <reason>` (counted for each context) · `In dev: a sh may be left in …`; the lines of the open context do not, and neither does `the audit log may have no line for the end of a forward`, which names no object (user, 2026-12-30). A refused line of a forward names its pod, so it has the context: `In dev: The forward to lab/web-1 is closed: the context was left. The audit log has no line for this: <reason>` (2026-12-30, from the code-review, user to review). A manual run that ended after its context was left is said here in full too, also when the status line said it before, because one row may cut off the name of the Job or that an audit line is missing (2026-12-30, from the security review, user to review). A shell that was still connecting says instead: `no answer yet about the shell of lab/web-1. A sh may be left in the container c: it runs no command and ends with the container` (added 2026-12-29 in an unattended run, user to review); without the connection k8rs cannot end it. That is said after the waits for the other lines, and only when k8rs cut the connecting short: a shell that connected meanwhile is ended without a word, and an answer that came meanwhile is said instead (user, 2026-12-29).
- A long name is cut with `…` in the title and in the sentences; in the name prompt it goes on in the next row, because it has to be typed.
- **A name the title cuts stands whole in an `Object` row** (approved by the user 2026-12-26), above `Context`, or above `Pods` while the number is asked. It goes on in the next rows; a name the title shows whole has no such row. A typed name then shows its last 2 rows. When a dialog is too high for the window, its empty rows go first; after a refusal with long reasons, where nothing can be confirmed any more, `Object` may keep only its end, after `…`. A full-height dialog also covers the notice of a refused watch.

```text
╭─ Restart · Deployment · lab/a-deployment-with-a-very-long-name-that… ╮
│                                                                      │
│  Kubernetes replaces the 2 pods of                                   │
│  lab/a-deployment-with-a-very-long-name-that-goes-on-to-the-… with   │
│  new ones, a few at a time. Nothing else about                       │
│  lab/a-deployment-with-a-very-long-name-that-goes-on-to-the-…        │
│  changes.                                                            │
│                                                                      │
│  Object   lab/a-deployment-with-a-very-long-name-that-goes-on-to-th  │
│           e-next-row-prod                                            │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
╰───────────────────────────────────────────── ⏎ restart   esc cancel ─╯
```

The verdict row:

| State | Text |
|---|---|
| asking | `◌ Asking Kubernetes whether it would accept this (dry-run)…` |
| accepted | `✓ Dry-run passed: Kubernetes would accept this.` |
| rejected | `× Dry-run rejected, so nothing was changed.` and the server's reason under it |
| 403 | `× You may not do this: 403, patch deployments in namespace lab.` · a scale: `patch deployments/scale` · a node: `403, patch nodes.` |
| not answered | `× Kubernetes did not answer the dry-run, so nothing was changed.` and the reason |
| sending | `◌ Sending…` |
| failed after an accepted dry-run | `× Not done.` and the reason |
| no answer after sending | `× No answer. It may have been done; check the list before you try again.` and the reason; for a shell see "Shell" |
| the object was made anew under the same name | `× lab/web was deleted and made again since you chose it. Close this and choose it again.`; as the reason under `Dry-run rejected…` or `Not done.` when the server is the one that says it |
| the object is gone, or cannot be read | `× lab/web no longer exists.` · `× You may not do this: 403, get deployments in namespace lab.` · `× lab/web could not be read, so nothing was changed.` and the reason (no dry-run) |
| writes went off while the dialog was open | `× Not sent: writes are off in this context now.` |
| the audit log cannot be written | `× Not sent: the audit log cannot be written.` and the path and reason |

### Confirmation

Restart (`t`) on a Deployment, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis  [6 Resources]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 [Workloads]  Network   Storage   Config   Access   Events
 ‹Deployments›  StatefulSets   DaemonSets   Jobs   CronJobs   HorizontalPodAutoscalers
╭─ Deployments · deploy · all namespaces · 4 ───────────────────────────────────────────────── / filter · n namespace ─╮
│   NAMESPACE          NAME                   READY UP-TO-DATE AVAILABLE AGE                                           │
│ ✓ demo               web                    2/2   2          2         8d                                            │
│ ✓ kube-system        coredns                2/2   2          2         8d                                            │
│▶✓ lab                web                    2/2   2          2         23h                                           │
│ ✓ local-path-storage local-path-provisioner 1/1   1          1         8d                                            │
│                                                                                                                      │
│                                                                                                                      │
│                       ╭─ Restart · Deployment · lab/web ─────────────────────────────────────╮                       │
│                       │                                                                      │                       │
│                       │  Kubernetes replaces the 2 pods of lab/web with new ones, a few at   │                       │
│                       │  a time. Nothing else about lab/web changes.                         │                       │
│                       │                                                                      │                       │
│                       │  Context  kind-k8rs                                                  │                       │
│                       │                                                                      │                       │
│                       │  ✓ Dry-run passed: Kubernetes would accept this.                     │                       │
│                       │                                                                      │                       │
│                       ╰───────────────────────────────────────────── ⏎ restart   esc cancel ─╯                       │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ lab/web ────────────────────────────────────────────────────────────────────────────────────────────────────────────╮
│  ✓ All 2 pods are ready.                                                                                             │
│                                                                                                                      │
│  Ready       ████████████████████████  2 / 2                                                                         │
│  Image       busybox:1.36.1                                                                                          │
│  Strategy    RollingUpdate · max surge 25% · max unavailable 25%                                                     │
│  Selector    app=web                                                                                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl rollout restart deployment web -n lab                                                         kubectl parity
  ⏎ restart   esc cancel   ? help   q quit
```

Restart (`t`) on a Deployment, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
 [Workloads]  Network   Storage   Config   Access   Events
 ‹Deployments›  StatefulSets   DaemonSets   Jobs   CronJobs   hpa
╭─ Deployments · deploy · all namespaces · 4 ──────────────────────────────────╮
│   NAMESPACE          NAME                   READY UP-TO-DATE AVAILABLE AGE   │
│ ✓ ╭─ Restart · Deployment · lab/web ─────────────────────────────────────╮   │
│ ✓ │                                                                      │   │
│▶✓ │  Kubernetes replaces the 2 pods of lab/web with new ones, a few at   │   │
│ ✓ │  a time. Nothing else about lab/web changes.                         │   │
│   │                                                                      │   │
│   │  Context  kind-k8rs                                                  │   │
│   │                                                                      │   │
│   │  ✓ Dry-run passed: Kubernetes would accept this.                     │   │
│   │                                                                      │   │
│   ╰───────────────────────────────────────────── ⏎ restart   esc cancel ─╯   │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ lab/web ────────────────────────────────────────────────────────────────────╮
│  ✓ All 2 pods are ready.                                                     │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl rollout restart deployment web -n lab                 kubectl parity
  ⏎ restart  esc cancel  ? help  q quit
```

Dry-run rejected. There is no way on from here:

```text
╭─ Scale · Deployment · lab/web ───────────────────────────────────────╮
│                                                                      │
│  2 → 3: one more pod is started.                                     │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  × Dry-run rejected, so nothing was changed.                         │
│    exceeded quota: pods, requested: pods=1, used: pods=20, limited:  │
│    pods=20                                                           │
│                                                                      │
╰────────────────────────────────────────────────────────── esc close ─╯
```

What will happen, per operation. `N` is the number of pods wanted:

| Operation | Text |
|---|---|
| Restart, RollingUpdate Deployment | Kubernetes replaces the N pods of lab/web with new ones, a few at a time. |
| Restart, Recreate Deployment | Kubernetes stops all N pods of lab/web first and then starts new ones. In between the app is down. |
| Restart, StatefulSet | Kubernetes replaces the N pods of lab/db one after the other, the last one first. |
| Restart, DaemonSet | Kubernetes replaces the pod of kube-system/kindnet on every node, one node at a time. (`a few nodes at a time` when `maxUnavailable` allows more than one; `maybe on all of them at once` when it allows all) |
| Restart, one pod wanted | Kubernetes replaces the pod of lab/web with a new one. · Recreate, or a StatefulSet: Kubernetes stops the pod of lab/web first and then starts a new one. In between the app is down. |
| Restart, a Deployment or a StatefulSet whose `maxUnavailable` lets every pod go | Kubernetes may stop all 3 pods of lab/web before the new ones are ready. In between the app can be down. · one pod: Kubernetes may stop the pod of lab/web before the new one is ready. In between the app can be down. |
| Restart, a StatefulSet with `maxUnavailable` above 1 | Kubernetes replaces the 5 pods of lab/db, up to 3 at a time, the last ones first. |
| Restart, a DaemonSet whose `maxUnavailable` lets every node go | Kubernetes replaces the pod of kube-system/kindnet on every node, maybe on all of them at once. |
| Restart, no pod wanted | lab/web has no pods now, so nothing is replaced. |
| Restart, StatefulSet with a `partition` | Kubernetes replaces 1 of the 3 pods of lab/db, the last one first. Its partition keeps the others as they are. · Its partition keeps every pod of lab/db as it is, so nothing is replaced. |
| Restart, `OnDelete` strategy | Nothing restarts by itself: lab/db replaces a pod only after you delete it. The new pod then uses the new template. |
| Restart, paused Deployment | `×` The rollout of lab/web is paused, so a restart would do nothing until it is resumed. (checked before the dry-run and again before the write; refused either way) |
| Restart, what it does changed since the dialog was accepted (strategy, `maxUnavailable`, number of pods) | `×` A restart of lab/web would now do something else than it says above, so it was not sent. Close this and choose restart again. (approved by the user 2026-12-26) |
| Scale up / down | 2 → 3: one more pod is started. · 0 → 1: one pod is started. · 3 → 1: 2 pods are stopped. · 3 → 2: one pod is stopped. |
| Scale to 0 | 2 → 0: every web pod stops. (a name above 28 characters is cut here) |
| Scale down, a StatefulSet that deletes the disks (`whenScaled: Delete`) | 3 → 1: 2 pods are stopped. Their disks (PersistentVolumeClaims) are deleted too, with the data on them. · one pod: Its disks (PersistentVolumeClaims) are deleted too, with the data on them. (the name has to be typed) |
| Scale, the disks would go only since the dialog was accepted | `×` Kubernetes would now delete the disks of the pods that stop; that was not so when you were asked. Close this and choose the number again. (nothing is sent) |
| Scale, the number changed since it was read | `×` lab/web has 4 pods set now, not 3. Close this and choose the number again. (checked before the dry-run and again before the write; refused either way) |
| Cordon | No new pods are placed on worker-2. The pods that run there stay. Kubernetes calls this cordon. |
| Uncordon (user, 2026-12-26) | worker-2 takes new pods again. Pods that left it do not come back by themselves. Kubernetes calls this uncordon. |
| Cordon or uncordon, somebody else did it already (user, 2026-12-26) | `×` worker-2 is already closed to new pods. · `×` worker-2 already takes new pods. (checked before the dry-run and again before the write; nothing is sent) |
| Suspend (user, 2026-12-29) | lab/tick starts no new Jobs until it is resumed. Jobs that are running go on. |
| Resume (user, 2026-12-29) | lab/tick starts Jobs by its schedule again: * * * * *. · with a time zone: … * * * * *, in Europe/Berlin. · then `◷` A start it missed while it was suspended may happen right away. |
| Suspend or resume, somebody else did it already (user, 2026-12-29) | `×` lab/tick is already suspended. · `×` lab/tick is not suspended. · on its way out: `×` lab/tick is already being deleted. (checked before the dry-run and again before the write; nothing is sent) |
| Resume, the schedule or its time zone changed since the dialog was accepted (user, 2026-12-29) | `×` lab/tick would now do something else than it says above, so it was not sent. Close this and press z again. |
| Run now (user, 2026-12-29) | Kubernetes creates the Job lab/tick-manual-101503 from the template of lab/tick. It starts right away. · then, each only when it is so: `◷` lab/tick is suspended and stays so: its schedule starts no Jobs. · `◷` A Job of lab/tick is running now. This one runs beside it. · `◷` 2 Jobs of lab/tick are running now. This one runs beside them. · `◷` The template says suspend, so the Job starts no pods until it is resumed. (then without "It starts right away." and without the row about running Jobs) |
| Run now, no answer after sending (2026-12-30, unattended run, user to review) | `×` No answer. The Job lab/tick-manual-101503 may have been created; look for it before you try again. (user, 2026-12-30: no `:jobs`, because it is also said after the context was left) |
| Run now, the Job's name is taken (user, 2026-12-29) | `×` There is already a Job lab/tick-manual-101503. Close this and press h again. (from the dry-run or the write; never tried again by itself) |
| Run now, the CronJob was changed since the dialog was accepted (user, 2026-12-29) | `×` lab/tick was changed since you were asked, so nothing was started. Close this and press h again. |
| Run now, not possible (2026-12-30, unattended run, user to review) | `×` lab/tick is already being deleted. · `×` lab/tick has no template for a Job, so nothing was started. |

A restart that replaces pods while the app stays up ends with `Nothing else about lab/web changes.` The sentence comes from a read of the object when the dialog opens; until it answers only the context and `◌ Asking Kubernetes…` are there. A long context name takes a second row; a longer one keeps its end after `…`.

When a dialog was opened on a pod, its first row says whose pod it is: `web-55ff88695f-l9gft belongs to the Deployment lab/web.`

### Scale: the number

`s` first asks for the number. It opens with the current one, marked: the first digit replaces it, `Backspace` edits it. `Enter` runs the dry-run and shows the confirmation above; `Esc` there comes back to the number, but closes a refusal or a failure. `Enter` works, and is named, only for a number from 0 to 100 that is not the one that is set. Closing the number leaves no line in the audit log: nothing was asked for yet.

```text
╭─ Scale · Deployment · lab/web ───────────────────────────────────────╮
│                                                                      │
│  How many pods should lab/web have? Now 2.                           │
│                                                                      │
│  Pods     3▏                                                         │
│                                                                      │
│  ◷ The HPA lab/web also sets this number (1 to 10) and may change it │
│    back.                                                             │
│                                                                      │
╰─────────────────────────────────────────────── ⏎ check   esc cancel ─╯
```

A scale that deletes disks needs the name too (approved by the user 2026-12-26). `Enter` appears only when it matches exactly; the row under it goes away then:

```text
╭─ Scale · StatefulSet · lab/db ───────────────────────────────────────╮
│                                                                      │
│  3 → 1: 2 pods are stopped. Their disks (PersistentVolumeClaims)     │
│  are deleted too, with the data on them.                             │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
│  Name     d▏                                                         │
│           Type the StatefulSet's name to scale it.                   │
│                                                                      │
╰─────────────────────────────────────────────────────────── esc back ─╯
```

A refused value stays as typed, and `Enter` does nothing. A current number above 100 looks the same when the input opens:

```text
╭─ Scale · Deployment · lab/web ───────────────────────────────────────╮
│                                                                      │
│  How many pods should lab/web have? Now 2.                           │
│                                                                      │
│  Pods     250▏                                                       │
│                                                                      │
│  × Only a number from 0 to 100.                                      │
│                                                                      │
╰───────────────────────────────────────────────────────── esc cancel ─╯
```

The row under the number:

| State | Text |
|---|---|
| the number is being read | `◌ Reading how many are set now…`; digits typed meanwhile are kept |
| it cannot be read | `×` and the reason, as in the verdict row; there is no input then, `Esc` closes, `?` and `q` work |
| not a number from 0 to 100 | `× Only a number from 0 to 100.` |
| an HPA sets it too | `◷ The HPA lab/web also sets this number (1 to 10) and may change it back.` · for 0, unless its own minimum is 0: `◷ The HPA lab/web also sets this number, but does nothing while it is 0.` |
| the HPAs of this namespace are not readable | `◷ k8rs cannot read the HPAs here. If one sets this number, it may change it back.` |
| the HPAs are not listed yet | `◷ k8rs is still reading the HPAs. If one sets this number, it may change it back.` |

These three lines stand in the check step too, below the sentence, because the number is sent from there. Where a long name leaves no room for all, the line gives way to the name.

The `$` line shows `kubectl scale deployment web --replicas=3 -n lab` once the number can be checked, and the command of the tab until then.

### Delete a pod: type its name

`Enter` appears only when the name matches exactly. Before that the row under it says `Type the pod's name to delete it.`

```text
╭─ Delete · Pod · lab/crash ───────────────────────────────────────────╮
│                                                                      │
│  lab/crash is gone for good: nothing starts it again.                │
│                                                                      │
│  ◷ It keeps crashing (CrashLoopBackOff). Deleting it will probably   │
│    not fix that; read its logs first.                                │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
│  Name     cra▏                                                       │
│           Type the pod's name to delete it.                          │
│                                                                      │
╰───────────────────────────────────────────────────────── esc cancel ─╯
```

```text
╭─ Delete · Pod · lab/web-55ff88695f-l9gft ────────────────────────────╮
│                                                                      │
│  A new pod replaces it: the Deployment lab/web starts one.           │
│                                                                      │
│  ◷ It is the last running pod of lab/web. The service stops until    │
│    the new one is ready.                                             │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
│  Name     web-55ff88695f-l9gft▏                                      │
│                                                                      │
╰────────────────────────────────────────────── ⏎ delete   esc cancel ─╯
```

| Pod | Text |
|---|---|
| has a controller | A new pod replaces it: the Deployment lab/web starts one. |
| has none, or its ReplicaSet was deleted | lab/crash is gone for good: nothing starts it again. |
| belongs to a Job | The Job lab/migrate may start a new one, but that is not certain. |
| belongs to a controller k8rs does not know (user, 2026-12-26) | The Workflow build may start a new one, but that is not certain. |
| its ReplicaSet belongs to something else than a Deployment, or cannot be read | A new pod replaces it: the Rollout web starts one. · A new pod replaces it: the ReplicaSet lab/web-1 starts one. |
| is run by the kubelet from a file (its owner is a Node; user, 2026-12-26) | The node k8rs-control-plane runs this pod from a file: only its entry goes, and it comes back. Nothing restarts. |
| has ended and has a controller (user, 2026-12-26) | lab/web-1-x has already ended. Only its entry and its logs go. |
| is being deleted already (user, 2026-12-26) | `×` lab/web-1-x is already being deleted. (no dry-run, nothing is sent) |
| the last running copy | `◷` It is the last running pod of lab/web. The service stops until the new one is ready. |
| the pods cannot be read now (user, 2026-12-26) | `◷` k8rs cannot read the pods now. If this is the last running pod of lab/web, the service stops until the new one is ready. |
| lost its owner since the dialog was accepted (user, 2026-12-26) | `×` Nothing would start lab/web-1-x again now; that was not so when you were asked. Close this and choose delete again. (nothing is sent) |
| CrashLoopBackOff | `◷` It keeps crashing (CrashLoopBackOff). Deleting it will probably not fix that; read its logs first. |

A pod can have both warnings. They follow the pods while the dialog is open:

- "Last running" is said when something surely starts a new one (not of a Job, nor of an unknown kind behind a ReplicaSet, whose other pods k8rs cannot tell) and no other pod of the same owner runs as well as this one: a ready pod counts more than one where only a container runs.
- "Keeps crashing" is also said right after a crash, when `kubectl get` prints `Error` for a while before it prints `CrashLoopBackOff` again.

### Rollout undo (`u`)

On a Deployment in Resources, and in Problems on a pod of the newest revision when an older one exists. The dialog names the image, and says that the rest of the template goes back too.

```text
╭─ Go back · Deployment · lab/web ─────────────────────────────────────╮
│                                                                      │
│  lab/web goes back to its previous version, revision 1. Kubernetes   │
│  replaces the 2 pods of lab/web with new ones, a few at a time.      │
│                                                                      │
│  Image    busybox:doesnotexist → busybox:1.36.1                      │
│           Everything else in the pod template goes back as well.     │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
╰───────────────────────────────────────────── ⏎ go back   esc cancel ─╯
```

What Kubernetes does with the pods is the restart's sentence, without `Nothing else … changes.` (user, 2026-12-27).

Same image in both: `Image    busybox:1.36.1 in both; other settings of the template differ.` More than one container: one row each, changed ones first, `web: a:2 → a:1` · `log: l:1 in both` · `new: n:1 → none` for one that only one version has; at most three (one when the dialog would not fit), then `and 2 more containers`. An image too long for its row keeps its start and its end, the middle cut by one `…`: `registry.example.com/team/…@sha256:bbbb` (decided 2026-12-30). The end takes a third of the row, counted in cells, so the registry and the repository say which image it is and the tag or the tail of a digest tells two versions apart; the new one takes a second row. An image that fits its row is whole. When the two differ only in what is cut, so that both rows read alike, a row under them says `The two names differ in a part that is not shown.`; it is not there when the rows already read differently.

Only the pod template goes back, and the annotation `kubernetes.io/change-cause` with it, so `kubectl rollout history` stays right. kubectl puts back every annotation of the Deployment and drops the ones added since; k8rs leaves them alone (user, 2026-12-27).

Refused, and nothing is sent (user, 2026-12-27):

| When | Text |
|---|---|
| no older revision | `×` lab/web has no previous version to go back to. |
| the rollout is paused | `×` The rollout of lab/web is paused, so going back would do nothing until it is resumed. |
| the last change is not worked out by Kubernetes yet | `×` Kubernetes has not finished reading the last change of lab/web yet. Close this and try again in a moment. |
| the revision, its template, an image or the sentence changed since the dialog was accepted | `×` Going back would now do something else than it says above, so it was not sent. Close this and choose it again. |
| the pod in Problems is not of the newest version any more | `×` web-1-x is not of the newest version of lab/web, so going back would not help it. |
| somebody changed the Deployment while the change was on its way | `×` Not done. lab/web changed at the same moment. Close this and try again. |

In Problems whether `u` helps is known only once the ReplicaSets were read, which happens when the pod's popup opens; it then has the row `u go back to revision 1 (busybox:1.36.1)`, without the image when that ReplicaSet could not be read. An image of more than 38 cells keeps its start and its end there too, the middle cut by one `…`, as in the dialog: `u go back to revision 1 (registry.example.com/team/…-build.4711)`. The images of several containers stand there with commas between; that list, when too long, is cut at its start, so that two names never read as one. Where going back is no help the row is missing and `u` says why. On the row itself the key line does not name it: `u` reads first, then opens the dialog or says why not; when the versions could not be read: `× web-1-x: version unknown: you may not list replicasets (403)`. Once it is done the status line says `✓ lab/web goes back to revision 1`, then how many pods of that version are ready (section "Status line"). They may never have stopped, when the newer version was stuck: then it is over at once, and the pods of the newer version that still stop are not waited for (user, 2026-12-28). It names no revision, because Kubernetes gives the version a new number.

### Cordon and uncordon (`o`)

```text
╭─ Close to new pods · Node · worker-2 ────────────────────────────────╮
│                                                                      │
│  No new pods are placed on worker-2. The pods that run there stay.   │
│  Kubernetes calls this cordon.                                       │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
╰────────────────────────────────────────────── ⏎ cordon   esc cancel ─╯
```

On a node that is closed (user, 2026-12-26):

```text
╭─ Open to new pods · Node · worker-2 ─────────────────────────────────╮
│                                                                      │
│  worker-2 takes new pods again. Pods that left it do not come back   │
│  by themselves. Kubernetes calls this uncordon.                      │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
╰──────────────────────────────────────────── ⏎ uncordon   esc cancel ─╯
```

The key line and the help then say `o uncordon`. The dialog keeps the question it opened with, also when the node changes behind it.

### Suspend and resume a CronJob (`z`)

Approved by the user 2026-12-29 (decision 023). On a CronJob in Resources, from the table only.

```text
╭─ Suspend · CronJob · lab/tick ───────────────────────────────────────╮
│                                                                      │
│  lab/tick starts no new Jobs until it is resumed. Jobs that are      │
│  running go on.                                                      │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
╰───────────────────────────────────────────── ⏎ suspend   esc cancel ─╯
```

On one that is suspended:

```text
╭─ Resume · CronJob · lab/tick ────────────────────────────────────────╮
│                                                                      │
│  lab/tick starts Jobs by its schedule again: * * * * *.              │
│                                                                      │
│  ◷ A start it missed while it was suspended may happen right away.   │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
╰────────────────────────────────────────────── ⏎ resume   esc cancel ─╯
```

The `$` line is `kubectl patch cronjob tick -n lab -p '{"spec":{"suspend":true}}'`, or `false`. The key line says `z suspend` or `z resume`, only while the key works. The row that was selected decides which of the two it is, and the dialog keeps its question when the CronJob changes behind it.

### Run a CronJob now (`h`)

Approved by the user 2026-12-29 (decision 023), except the end of the `◷` row (2026-12-30, unattended run, user to review; it said "only this Job runs"). On a CronJob in Resources, from the table only.

```text
╭─ Run now · CronJob · lab/tick ───────────────────────────────────────╮
│                                                                      │
│  Kubernetes creates the Job lab/tick-manual-101503 from the          │
│  template of lab/tick. It starts right away.                         │
│                                                                      │
│  ◷ lab/tick is suspended and stays so: its schedule starts no Jobs.  │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
╰───────────────────────────────────────────── ⏎ run now   esc cancel ─╯
```

The `$` line is `kubectl create job tick-manual-101503 --from=cronjob/tick -n lab`; until the name is known the whole line is left out, `kubectl parity` too, and `C` copies nothing, because kubectl refuses the command without a name (user, 2026-12-30). When the run is refused before that, the row stays blank until the dialog closes. The audit line then keeps the command without the name. The number is the time in UTC, and a long CronJob name is cut so that the Job's name has at most 63 characters. The key line says `h run now` after `z`, only while the key works. The table stays open afterwards.

Limit: the row about running Jobs counts `status.active`, which holds only the Jobs that the schedule started. One started by hand is not in it (tried on v1.37.0), so a second `h` does not mention the first.

### Drain (`i`)

On a node, in the Nodes tab and its popup. The facts are those of the Drain safety report.

```text
╭─ Drain · Node · worker-2 ────────────────────────────────────────────╮
│                                                                      │
│  worker-2 is closed to new pods, then its 8 pods are evicted one     │
│  after the other. Their controllers start new ones on other nodes.   │
│                                                                      │
│  Stay     2 from DaemonSets                                          │
│  Removed  1 finished pod, with its logs                              │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would close the node.                  │
│                                                                      │
│  Name     worker-2▏                                                  │
│                                                                      │
╰─────────────────────────────────────────────── ⏎ drain   esc cancel ─╯
```

Refused, on the sample node. `Enter` is never offered:

```text
╭─ Drain · Node · k8rs-control-plane ──────────────────────────────────╮
│                                                                      │
│  × k8rs does not drain this node: 14 of its pods would be lost.      │
│                                                                      │
│  No controller  demo/api, lab/bad-config, lab/bad-image,             │
│                 lab/bad-name and 10 more                             │
│  Local data     none                                                 │
│  Budgets        lab/web allows no eviction right now (2 pods)        │
│                                                                      │
│  k8rs has no --force and deletes no local data. Delete or move these │
│  pods yourself first.                                                │
│                                                                      │
╰────────────────────────────────────────────────────────── esc close ─╯
```

With a budget that has too little room for the pods that leave:

```text
╭─ Drain · Node · worker-2 ────────────────────────────────────────────╮
│                                                                      │
│  worker-2 is closed to new pods, then its 8 pods are evicted one     │
│  after the other. Their controllers start new ones on other nodes.   │
│                                                                      │
│  Stay     1 from DaemonSets                                          │
│                                                                      │
│  ◷ The drain waits up to 5 minutes for each new pod to be ready. The │
│    budget lab/web allows 1 eviction right now and has 2 pods here.   │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would close the node.                  │
│                                                                      │
│  Name     worker-2▏                                                  │
│                                                                      │
╰─────────────────────────────────────────────── ⏎ drain   esc cancel ─╯
```

Only pods without a controller and pods with emptyDir data refuse a drain. A budget alone does not, because it can change while the drain runs; it is a warning: `◷ The drain waits up to 5 minutes at a budget that has no room right now: lab/web.` Without another node that takes pods: `◷ No other node can take its pods. The new ones will wait.`

More sentences of the question (user, 2026-12-26):

| When | What the dialog says |
|---|---|
| one pod | worker-2 is closed to new pods, then its pod is evicted. Its controller starts a new one on another node. |
| no pod has to move | worker-2 is closed to new pods. It has no pods that have to move. |
| the node is closed already (user, 2026-12-26) | worker-2 is closed to new pods already. Its 8 pods are evicted one after the other. Their controllers start new ones on other nodes. · in place of the dry-run: `✓ The node is closed already. Each eviction gets its own dry-run.` |
| the budgets cannot be read (user, 2026-12-26) | `◷` The budgets could not be checked: you may not list poddisruptionbudgets (403). The drain may stop at the first pod that one of them holds. |
| more than one budget | `◷` The drain waits up to 5 minutes at each budget that has no room right now: lab/db, lab/web. |
| a budget that wants every pod it counts, so that it never has room (2026-12-31, decision 031) | `◷` The drain will stop at a budget that never has room for an eviction: lab/db. · more than one: The drain will stop at budgets that never have room for an eviction: lab/cache, lab/db. |
| a budget that allows fewer evictions than it has ready pods on the node | `◷` The drain waits up to 5 minutes for each new pod to be ready. The budget lab/web allows 1 eviction right now and has 2 pods here. A pod that Kubernetes lets go without counting it is not counted here either. |
| more than one of those | `◷` The drain waits up to 5 minutes for each new pod to be ready. These budgets have too little room for their pods right now: lab/db, lab/web. In a small terminal a long warning is cut at its end, down to 2 rows, so that the dry-run and the typed name stay in sight. |
| pods that more than one budget matches, whatever they allow | `◷` 2 pods match more than one budget, so Kubernetes refuses to evict them. The drain will stop there. |
| after `Enter`: a pod that would be lost came since | the refused dialog, with the pods as they are now |
| the pods cannot be read | `×` You may not do this: 403, list pods. · `×` The pods of worker-2 could not be read, so nothing was changed. and the reason (no dry-run) |

Until the name matches, the row under it says `Type the node's name to drain it.` The pods are read again right before the node is closed and once it is: one that came meanwhile goes too, unless it would be lost (user, 2026-12-26).

While it runs. Each pod is evicted, and k8rs waits until it is gone before the next one: as long as the pod may take to stop (its `deletionGracePeriodSeconds`) and 30 s more, but 120 s at least and 15 minutes at most (decided 2026-12-31). Only the last two finished ones are listed:

```text
╭─ Draining · Node · worker-2 ─────────────────────────────────────────╮
│                                                                      │
│  5 of 8 pods are gone   ━━━━━━━━━━━━━━━━━━──────────                 │
│                                                                      │
│  ✓ closed to new pods                                                │
│  ✓ shop/cart-7d9f5c6b8-2kq4x                                         │
│  ✓ shop/web-6b8f9d7c5-p8zlm                                          │
│  ◌ shop/web-6b8f9d7c5-xw2vd   stopping · 12 s of 330 s               │
│  · 2 more to go                                                      │
│                                                                      │
│  Esc stops before the next pod. worker-2 then stays closed.          │
│                                                                      │
╰─────────────────────────────────────────────────────────── esc stop ─╯
```

- Until the eviction of a pod is accepted its row says `asking for its eviction` in place of `stopping · 12 s of 330 s`. The second number is the limit for this pod. A long name goes on in the next row, and its state stands under it.
- When a budget refuses the eviction, the row says `waiting for the budget shop/web · 12 s of 300 s` (a long name of a budget is cut). k8rs reads the budget every 5 s; once it has room there is a new dry-run and eviction, at most 3 more of them and 5 minutes for a pod. `Esc` ends this wait at once. Decision 031.
- Finished pods go last and are not among the `8 pods`.
- **`Esc`** stops: the eviction already sent is finished, no other one is sent. The pod that is stopping is then waited for 120 s in all, not longer. The row says `◌ Stopping after shop/web-6b8f9d7c5-xw2vd…`.
- **`q`, `x`, `?` and the tab keys do nothing** while a drain runs, so it cannot be left half done by accident.
- **Ctrl+C** quits at once. No other eviction is sent, and the node stays closed; the audit log has every eviction sent so far.

The end, in the same dialog:

```text
╭─ Drain done · Node · worker-2 ───────────────────────────────────────╮
│                                                                      │
│  ✓ worker-2 is drained: 8 pods evicted, 1 finished pod removed.      │
│                                                                      │
│  2 pods of DaemonSets stay.                                          │
│  The node stays closed to new pods. Press o on it to open it again.  │
│                                                                      │
╰────────────────────────────────────────────────────────── esc close ─╯
```

```text
╭─ Drain stopped · Node · worker-2 ────────────────────────────────────╮
│                                                                      │
│  × Stopped at shop/db-0: the budget shop/db had no room for 300 s.   │
│                                                                      │
│  5 of 8 pods were evicted. Still there:                              │
│  shop/db-0, shop/db-1, shop/web-6b8f9d7c5-xw2vd                      │
│                                                                      │
│  k8rs does not go on by itself. The node stays closed to new pods:   │
│  press i to go on later, or o to open it again.                      │
│                                                                      │
╰────────────────────────────────────────────────────────── esc close ─╯
```

The first row for the other ends; the rest is as in "stopped":

- by `Esc`: `◷ Stopped by you after 5 of 8 pods.`
- its context was left, by a new login: `◷ Stopped after 5 of 8 pods: its connection was left.` The eviction already sent is finished, no other one is sent; with no dialog any more it is said on the status line (user, 2026-12-29)
- the pod took longer than its limit; it goes on stopping, so this is a warning: `◷ shop/web-6b8f9d7c5-xw2vd is still stopping after 330 s.`
- the budget never has room, as the question said: `× Stopped at shop/db-0: the budget shop/db never has room for an eviction.`
- it may not be read, as the question said, or refused all the tries: `× Stopped at shop/db-0: the budget shop/db allows no eviction now.`
- it could not be read any more while the drain waited: `× Stopped at shop/db-0: its budget could not be read.` and the reason
- any other error: `× Stopped at shop/db-0: <reason>.`
- the pod lost its controller while the drain ran: `× Stopped at shop/db-0: nothing would start it again now.`
- a pod came while the node was being closed and would be lost: `× Stopped before the first pod: shop/tool came meanwhile and would be lost.`
- the audit log took no line for a result: one more row, `◷ The audit log has no line for this result: <reason>`

A drain that had nothing to move ends with `✓ worker-2 is drained: no pod had to move.` The row about the pods that stay also counts the static ones: `2 pods of DaemonSets and 4 static pods stay.` After Ctrl+C the first row and the pods that are left are said on the terminal; when an eviction has no answer within 2 s, only that it may have been done. An eviction that was not sent yet is taken back.

More than 4 pods left are cut to `… and N more`.

### Shell (`e`)

A pod with more than one running container first shows the container picker of the log view, with only those that run. A pod without one offers no `e`. There is no dry-run for a shell.

```text
╭─ Shell · Pod · lab/web-55ff88695f-l9gft ─────────────────────────────╮
│                                                                      │
│  Opens sh in the container c. k8rs steps aside until you type exit.  │
│                                                                      │
│  ◷ What you do in there changes the running container, and k8rs does │
│    not check it. The audit log records only the start and the end.   │
│                                                                      │
│  Context  kind-k8rs                                                  │
│                                                                      │
╰──────────────────────────────────────────────── ⏎ open   esc cancel ─╯
```

Not allowed, or the connection failed: the dialog stays open and says `Not allowed: your user needs create on pods/exec.`, or `Not done.` and the reason; without an answer in 10 s, or with only a gateway's answer (any status but 4xx and 500, a 502 or 504 for example, or a JSON body that names no status, because it may be either), `No answer. It may have been done; then a sh is left in the container c: it runs no command and ends with the container.` and the reason (added 2026-12-29 in an unattended run, user to review). How a shell ended is said on the status line (user, 2026-12-28):

- `✓ The shell in lab/web-1 ended.` also when its last command failed
- `◷ The shell in lab/web-1 was cut off: the pod is gone or the connection broke.` when the pod was deleted; when the connection went without a word of the server, the container is named first (below)
- `× The container c has no sh, so no shell can open in it.`
- `× The shell in lab/web-1 failed: <reason>` for any other answer of the server; when the shell had already written something, such as its prompt, it was open and the container is named first: `◷ A sh may be left in the container c. The shell in lab/web-1 failed: <reason>` (user, 2026-12-29)
- `◷ The shell did not open: a key was half read. Press e again.`
- `◷ The shell did not open.` when k8rs has no terminal of its own to read from
- `◷ The shell in lab/web-1 did not open: its connection was left meanwhile.` when k8rs logged in anew or went to another context while the shell was still connecting (added 2026-12-29 in an unattended run, user to review)

A shell that k8rs told to end, but that did not say within 1 s that it did, may stay in the container. Then the line starts with that, in the audit log too, because one row may cut the rest off (added 2026-12-29 in an unattended run, user to review): `◷ A sh may be left in the container c. The shell did not open.` The same goes for every end without a word of the server that the shell is over (user, 2026-12-29): a connection that breaks while the shell is open, and, in the audit log only, a shell that k8rs dropped because it failed or had no time left. When k8rs fails while it ends a shell, the status line says so (2026-12-29, user to review): `◷ A sh may be left in the container c. The shell in lab/web-1 was cut off: k8rs failed.` The failure itself is said on leaving.

The pod is read again once the shell is connected and before it gets the terminal. When another pod has its name by then, or it cannot be read, the shell is ended and the dialog says so with the reason of the verdict table: `The shell did not open. lab/web-1 was deleted and made again since you chose it. Close this and choose it again.`

Keys the shell did not read are dropped on the way back. When k8rs is ended by a signal it clears the shell's line and sends Ctrl+D; a program that runs in it goes on in the container, as with kubectl.

### Port-forward (`w`)

Offered on a running pod. Two inputs; `Tab` goes to the other one, and the first digit typed there replaces the number. The pod's port is filled in when a container names one; without one the cursor starts there. The local port is the same number, or that plus 8000 below 1024 (80 → 8080), and follows the pod's port until it is typed itself. There is no dry-run; opening makes one connection to the pod to see that it is allowed, so a server that takes only one connection ever is used up by it.

```text
╭─ Forward a port · Pod · lab/http ────────────────────────────────────╮
│                                                                      │
│  Opens a port on this computer that leads to the pod. Only this      │
│  computer can reach it. It closes when k8rs quits, when you switch   │
│  the context, or when the pod goes away.                             │
│                                                                      │
│  Pod port    80                                                      │
│  Local port  8080▏                                                   │
│                                                                      │
│  Then open   http://127.0.0.1:8080                                   │
│                                                                      │
│  Context     kind-k8rs                                               │
│                                                                      │
╰─────────────────────────── ⏎ forward   tab other field   esc cancel ─╯
```

A local port already in use. Nothing was opened:

```text
╭─ Forward a port · Pod · lab/http ────────────────────────────────────╮
│                                                                      │
│  Opens a port on this computer that leads to the pod. Only this      │
│  computer can reach it. It closes when k8rs quits, when you switch   │
│  the context, or when the pod goes away.                             │
│                                                                      │
│  Pod port    80                                                      │
│  Local port  8080▏                                                   │
│                                                                      │
│  × Port 8080 is already in use on this computer. Type another one.   │
│                                                                      │
╰─────────────────────────────────────── tab other field   esc cancel ─╯
```

A pod has at most one forward. `w` on a pod that has one asks to stop it:

```text
╭─ Stop the forward · Pod · lab/http ──────────────────────────────────╮
│                                                                      │
│  127.0.0.1:8080 no longer leads to port 80 of lab/http.              │
│                                                                      │
╰─────────────────────────────────────────────── ⏎ stop   esc keep it ─╯
```

Another number than a port in place of `Then open` and `Context`: `× Only a number from 1 to 65535.` A port below 1024 that the user may not open: `× Your user may not open port 80 on this computer. Type one from 1024 up.` Without the right: `× Not allowed: your user needs create on pods/portforward.` (or `get`, as the server says). A user with only `get` is refused without a named right; that is `create`, here and for a shell. A changed number can be tried again. While it opens: `◌ Opening it…`

On the status line:

- `✓ 127.0.0.1:8080 now leads to port 80 of lab/http`
- `✓ The forward to lab/http is closed.` after a stop
- `× The forward to lab/http is closed: the pod is gone.`
- `× Nothing in lab/http answers on port 80.` for a connection nobody in the pod takes, and `× A connection to lab/http failed: <reason>` for any other failure. The forward stays open, and the same reason is said once.

A context switch, a new login and quitting close every forward without a word, also one that still opens; the audit log has a line for each start and each end, never for a connection. A pod that closes only its own side ends the whole connection, also an upload that is still going on; `kubectl port-forward` does not have this limit. A client that closes only its own side does not make the pod see the end of its input (a limit of kube); it still gets the answer, until the pod was quiet for 10 s. A connection on which nothing came from the pod for about 5 minutes is cut, as is one whose pod takes no data for 10 s; that is said as a failed connection, and the forward stays open for the next one.

### Approve a CSR (`a`)

The `$` line is `kubectl certificate approve <name>`, or `kubectl get csr` when the name has hidden characters or is too long to show, because it would read as the approval of another request (user, 2026-12-29). The same for a character that stays but is not noticed: a blank letter, a joiner or an accent of its own, a space other than U+0020, or a space at an end. **Added 2026-12-30 in an unattended run, user to review.**

Such a character in the name of the request itself is written out in the title, in every sentence and in the box under the table: `Approve · CSR · good\u{200b}`. That text is what the user types to approve it; `good` alone does nothing (user, 2026-12-30). The table keeps the cleaned name. A request whose real name is the typed text `good\u{200b}` is shown as `good\\u{200b}`, and its `$` line is `kubectl get csr` too: its own name would read as that of the other request.

In the Certificates report, on a pending request. **Changed 2026-12-29 in an unattended run, user to review:** the first drawing named the user who sent the request as the one the certificate is for. It is for the user and the groups in the request itself, which the sender chose. **The row `Asks for` was added 2026-12-29 in an unattended run, user to review.**

```text
╭─ Approve · CSR · k8rs-pending ───────────────────────────────────────╮
│                                                                      │
│  Signs a client certificate for k8rs-pending. Whoever holds it can   │
│  use the cluster as that user until it expires, and it cannot be     │
│  taken back.                                                         │
│                                                                      │
│  User     k8rs-pending                                               │
│  Groups   none                                                       │
│  Signer   kubernetes.io/kube-apiserver-client                        │
│  Asks for client auth · lifetime up to signer                        │
│  Sent by  kubernetes-admin                                           │
│  Context  kind-k8rs                                                  │
│                                                                      │
│  ✓ Dry-run passed: Kubernetes would accept this.                     │
│                                                                      │
│  Name     k8rs-pen▏                                                  │
│           Type the request's name to approve it.                     │
╰───────────────────────────────────────────────────────── esc cancel ─╯
```

- `User` and `Groups` come from the request (its common name and its organizations). A `Names` row follows when the request asks for host names, addresses or the like (`DNS worker-1, IP 172.18.0.3`; also `email`, `URI`), and always for a serving certificate (`none` without any). These and the signer are always shown whole, on at most five rows together. `Asks for` has the usages (`spec.usages`, in Kubernetes' own words) and the lifetime (`spec.expirationSeconds`): `cert sign, crl sign · valid for 10y`, written as `kubectl get csr` writes REQUESTEDDURATION, or `lifetime up to signer` when none is asked for. No usage: `none`. The request itself can ask for more than `spec.usages` says, and a signer outside Kubernetes may copy it. So usages that stand only inside the request follow those of the spec in the same words, and `a CA` comes first when it asks to be one (a certificate that can sign others): `a CA, client auth, cert sign, crl sign · lifetime up to signer`. That it does not ask to be a CA (`CA:FALSE`) is not said, and neither is a limit on the CAs below it (`pathlen`), which only makes it less. **Added 2026-12-29 in an unattended run, user to review.** It is what the request asks for; the signer may give a shorter lifetime. It is always whole too, on at most two rows. `Sent by` is the user who posted it; a long one keeps its end. A hidden character in it, or one that is not noticed, is written out: `helpdesk\u{200b}`. Then every letter that is not ASCII is written out too, and a backslash of the name itself is doubled; when that does not fit the row, the row says so and leaves out the middle: `(hidden characters) system:serviceacco…ertificate-builder`. Other names stay as they are. **Added 2026-12-30 in an unattended run, user to review.** No name in the request: `(no name)`; no group: `none`. In the sentence a long name is cut.
- The sentence depends on the signer. `kubernetes.io/kube-apiserver-client` and `kubernetes.io/kube-apiserver-client-kubelet`: as drawn. `kubernetes.io/kubelet-serving`: `Signs a serving certificate for system:node:worker-1. Whoever holds it can pose as each of the names below until it expires, and it cannot be taken back.` Any other: `Lets the signer below issue a certificate for <user>. What it can be used for is up to that signer, and it cannot be taken back.`
- A request that cannot be read, that names two users or anything besides a user and groups, that carries anything besides extensions, an extension k8rs does not show (all but names, usages, CA and the key's id), or whose names cannot be shown whole and as they are (also with an accent or a joiner that is a letter of its own, which can be there unseen), is not approved here: `× k8rs cannot say for whom this certificate would be, so nothing was changed.` and under it `The request in it could not be read.` or `It holds something that k8rs cannot show whole.`, then `kubectl describe csr shows more.`
- Decided meanwhile: `× k8rs-pending does not wait for an approval any more: it is Denied.` (or what kubectl shows under CONDITION). Changed between the read and the call: `× Not done.` and `k8rs-pending changed at the same moment. Close this and try again.`
- Without the right: `× You may not do this: 403, patch certificatesigningrequests/approval.` Without the right for that signer the server's own reason stands under `Dry-run rejected…`.
- There is no empty row above the lower border, so that the box fits 80×24. When even the box without empty rows is too high, `Context` and the typed name keep only their end, on one row.
- From the dry-run on, each audit line says whose certificate it is, in a column before the outcome: `user "jane", groups "devs, ops", signer "kubernetes.io/kube-apiserver-client"`, with `names "…"` before the signer when the dialog has that row. When the request asks to be a CA, the column starts with `asks to be a CA, `, without quotes, so that no name can pass for it. The other usages and the lifetime are not in it. **The CA was added 2026-12-29 in an unattended run, user to review.**
- Status line: `✓ k8rs-pending was approved`. The row then says what the signer did with it.
- Key line, only on a request that waits: `←/→ report   j/k move   a approve   ? help   q quit`.

### Edit (`m`): the changes before they are sent

`m` opens the object in `$EDITOR`. After the editor closes, a view (not a popup) shows what Kubernetes would change, from the dry-run. Lines without a sign are unchanged. Three unchanged lines are kept around each change, and `⋯` stands for the rest.

- `+` lines are in the ok role, `-` lines in the error role, and the sign is always drawn.
- Hidden values stay hidden here too, and `v` shows them. One that changed reads `<hidden, changed · v reveals>`.
- `Enter` sends it, `Esc` throws the changes away.
- The first row says the context, as in every write dialog; with a file, name and path share the row and each keeps its end (2026-12-31).
- Under the answer stands what happens to the pods, when the edit touches them: the new pod template in the words of the restart dialog, the number of pods in those of the scale dialog, a rollout that is no longer paused, `The update strategy changes: pods of lab/db that still have an older template are replaced now.`, and `The first pod of lab/db gets the number 1 instead of 0: pods stop and others start.` These lines stay while the changes scroll.
- A field that is left out while values are hidden (`last-applied-configuration`, one this k8rs does not know) is named when it changed, with its value hidden.
- What the server sets itself (`status`, `managedFields`, `resourceVersion`, `generation`) is never shown as a change.
- Nothing changed: the status line says `· lab/web: no changes, nothing was sent.`
- The editor is `$KUBE_EDITOR`, then `$EDITOR`, then `vi`, as with `kubectl edit`. It is split at spaces; quotes mean nothing (`k8rs --help` says so). The file holds the hidden values too.
- While the object is read the status line says `◌ lab/web: opening the editor…`; any key stops that.
- While the editor is open Ctrl+C belongs to it. When k8rs itself is ended, the editor is ended too and its text is lost.

| How the editor ended | Status line |
|---|---|
| the file is empty | `× lab/web: the file is empty, so nothing was changed.` |
| with an error, or by Ctrl+C, the first time | `× lab/web: the editor vim ended with an error (exit status: 1), so nothing was changed.` |
| it did not start | `× lab/web: the editor vi (set EDITOR to change it) did not start: No such file or directory (os error 2), so nothing was changed.` |
| a key was half typed when it should open | `× The editor did not open: a key was half read. Press m again.` |
| in another context than it started in | `× lab/web: the context was left while you were editing, so nothing was changed.` |
| sent | `✓ lab/web: edit accepted` |

120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis  [6 Resources]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Edit · Deployment · lab/web · 2 added, 2 removed ─────────────────────────────────────────────────── values hidden ─╮
│  Context  kind-k8rs                                                                                                  │
│  ✓ Dry-run passed: Kubernetes would accept this.                                                                     │
│  The pod template changes. Kubernetes replaces the 2 pods of lab/web with new ones, a few at a time. 2 → 3: one      │
│  more pod is started.                                                                                                │
│                                                                                                                      │
│ ⋯                                                                                                                    │
│   spec:                                                                                                              │
│     progressDeadlineSeconds: 600                                                                                     │
│ -   replicas: 2                                                                                                      │
│ +   replicas: 3                                                                                                      │
│     revisionHistoryLimit: 10                                                                                         │
│     selector:                                                                                                        │
│       matchLabels:                                                                                                   │
│ ⋯                                                                                                                    │
│           - <hidden · v reveals>                                                                                     │
│           - <hidden · v reveals>                                                                                     │
│           - <hidden · v reveals>                                                                                     │
│ -         image: busybox:1.36.1                                                                                      │
│ +         image: busybox:1.37.0                                                                                      │
│           imagePullPolicy: IfNotPresent                                                                              │
│           name: c                                                                                                    │
│           resources: {}                                                                                              │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰────────────────────────────────────────────────────────────────────────────────────────────── ⏎ apply   esc discard ─╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl edit deployment web -n lab                                                                    kubectl parity
  ⏎ apply   esc discard   v reveal values   j/k scroll   g/G top / bottom   ? help   q quit
```

80×24. The view scrolls when the changes do not fit:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
╭─ Edit · Deployment · lab/web · 2 added, 2 removed ─────────── values hidden ─╮
│  Context  kind-k8rs                                                          │
│  ✓ Dry-run passed: Kubernetes would accept this.                             │
│  The pod template changes. Kubernetes replaces the 2 pods of lab/web with    │
│  new ones, a few at a time. 2 → 3: one more pod is started.                  │
│                                                                              │
│ ⋯                                                                            │
│   spec:                                                                      │
│     progressDeadlineSeconds: 600                                             │
│ -   replicas: 2                                                              │
│ +   replicas: 3                                                              │
│     revisionHistoryLimit: 10                                                 │
│     selector:                                                                │
│       matchLabels:                                                           │
│ ⋯                                                                            │
│           - <hidden · v reveals>                                             │
│           - <hidden · v reveals>                                             │
╰────────────────────────────────────────────────────── ⏎ apply   esc discard ─╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl edit deployment web -n lab                            kubectl parity
  ⏎ apply  esc discard  v reveal values  j/k scroll  ? help  q quit
```

Rejected. `m` opens the same text again, so the work is not lost; `Esc` throws it away:

```text
╭─ Edit · Deployment · lab/web ────────────────────────────────────────╮
│                                                                      │
│  × Dry-run rejected, so nothing was changed.                         │
│    spec.template.spec.containers[0].image: Required value            │
│                                                                      │
│  Your text is kept until you close this.                             │
│                                                                      │
╰───────────────────────────────────────── m edit again   esc discard ─╯
```

Someone else changed the object meanwhile: `× Someone else changed lab/web while you were editing, so nothing was changed.` There `m` is not offered, because the text is based on an old version. A new status alone, as of a workload that crashes, is no change by someone else. The same holds when the object was deleted, or made again.

The same box, with `Your text is kept until you close this.` and `m edit again`, for:

| What was wrong | What it says |
|---|---|
| the file is not usable | `× The text cannot be sent, so nothing was changed.`, then `line 7 of the file is not valid YAML` · `the file is not UTF-8 text` · `the file is no Kubernetes object any more` · `the kind, name or namespace is another one now, and an edit cannot change these` |
| the editor failed when it was opened again | the same first line, then `the editor vim ended with an error (exit status: 1)` |
| a field Kubernetes does not know | `× Dry-run rejected, so nothing was changed.`, then `unknown field "spec.replicaz"` |
| the dry-run changes nothing | `× Kubernetes would change nothing, so nothing was sent.` |
| fewer pods, or a higher first pod number, where that deletes their disks | `× This would also delete the disks of the pods that stop, so nothing was changed.`, then `Set the number of pods with s (scale): it asks for the name first.` |

A value that Kubernetes refuses and repeats (`Invalid value: {…}`) is replaced by `…` when it is a whole object or list, or belongs to a field that is hidden elsewhere.

### Status line: what happened, and what is going on

It takes the rule above the `$` line, so nothing moves and no row is lost. It never blocks the screen.

120×36, after a restart:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis  [6 Resources]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 [Workloads]  Network   Storage   Config   Access   Events
 ‹Deployments›  StatefulSets   DaemonSets   Jobs   CronJobs   HorizontalPodAutoscalers
╭─ Deployments · deploy · all namespaces · 4 ───────────────────────────────────────────────── / filter · n namespace ─╮
│   NAMESPACE          NAME                   READY UP-TO-DATE AVAILABLE AGE                                           │
│ ✓ demo               web                    2/2   2          2         8d                                            │
│ ✓ kube-system        coredns                2/2   2          2         8d                                            │
│▶✓ lab                web                    2/2   2          2         23h                                           │
│ ✓ local-path-storage local-path-provisioner 1/1   1          1         8d                                            │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ lab/web ────────────────────────────────────────────────────────────────────────────────────────────────────────────╮
│  ✓ All 2 pods are ready.                                                                                             │
│                                                                                                                      │
│  Ready       ████████████████████████  2 / 2                                                                         │
│  Image       busybox:1.36.1                                                                                          │
│  Strategy    RollingUpdate · max surge 25% · max unavailable 25%                                                     │
│  Selector    app=web                                                                                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
── ◌ lab/web: 1 of 2 new pods ready ────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get deployments -A                                                                            kubectl parity
  ←/→ kind   j/k move   d describe   y YAML   t restart   s scale   u go back   m edit   / filter   ? help   q quit
```

80×24, after a restart:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis  [6 Resources]
────────────────────────────────────────────────────────────────────────────────
 [Workloads]  Network   Storage   Config   Access   Events
 ‹Deployments›  StatefulSets   DaemonSets   Jobs   CronJobs   hpa
╭─ Deployments · deploy · all namespaces · 4 ──────────────────────────────────╮
│   NAMESPACE          NAME                   READY UP-TO-DATE AVAILABLE AGE   │
│ ✓ demo               web                    2/2   2          2         8d    │
│ ✓ kube-system        coredns                2/2   2          2         8d    │
│▶✓ lab                web                    2/2   2          2         23h   │
│ ✓ local-path-storage local-path-provisioner 1/1   1          1         8d    │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ lab/web ────────────────────────────────────────────────────────────────────╮
│  ✓ All 2 pods are ready.                                                     │
╰──────────────────────────────────────────────────────────────────────────────╯
── ◌ lab/web: 1 of 2 new pods ready ────────────────────────────────────────────
 $ kubectl get deployments -A                                    kubectl parity
  ←/→ kind  j/k move  d describe  y YAML  t restart  s scale  ? help  q quit
```

| State | Text |
|---|---|
| going on | `◌ lab/web: 1 of 2 new pods ready` · scaling down: `◌ lab/web: 2 pods still have to stop` (one pod: `1 pod still has to stop`) · going back: `◌ lab/web: 1 of 2 pods of the previous version ready` |
| stuck | `× lab/web: 0 of 1 new pods ready · ImagePullBackOff: the image busybox:doesnotexist could not be pulled…` (the sentence of Problems) |
| held up by what Problems has as a warning | the same with `◷`: `◷ lab/web: 0 of 1 new pods ready · Pending: no node can accept it: …` |
| ready, but `minReadySeconds` is not over | `◌ lab/web: all 2 new pods are ready · must stay ready for 30 s` · `◌ lab/web: 3 pods are running · must stay ready for 30 s` |
| done | `✓ lab/web: all 2 new pods are ready` · `✓ lab/web: 3 pods are running` · `✓ lab/web: every pod has stopped` · one pod: `✓ lab/web: the new pod is ready`, `✓ lab/web: 1 pod is running` · scaled down, but a pod that is left is not ready: `✓ lab/web: 2 pods have stopped` (`1 pod has stopped`) · going back (user, 2026-12-28): `✓ lab/web: all 2 pods of the previous version are ready`, one pod: `✓ lab/web: the pod of the previous version is ready` |
| the progress cannot be read | `◷ lab/web: restart accepted. Its progress cannot be shown: you may not list or watch deployments (403)` · `…: the pods of lab cannot be read` · `…: the pods of lab were not known when it was sent` · `…: you may not list replicasets (403)`, only when a pod matches the Deployment's selector and its ReplicaSet is not named after it |
| the write does not hold any more (`rollout undo`, another restart, a new image, a pause, another number) | `◷ lab/web: this restart was undone, replaced or paused, so it is not followed any more` · `◷ lab/web: this rollback was undone, replaced or paused, so it is not followed any more` · `◷ lab/web: this scale was undone or replaced, so it is not followed any more` |
| a restart was accepted | `✓ lab/web: restart accepted`; `◷ lab/web: restart accepted. The audit log has no line for this result: <reason>` |
| a scale was accepted | `✓ lab/web: scaling to 3 accepted`, with the same ending when the audit log has no line |
| `t`, `s` or `m` on a pod whose ReplicaSet is still to be read | `◌ web-55ff88695f-l9gft: reading what it belongs to…`, then the dialog or the editor opens; any key stops the waiting |
| that read finds nothing to restart, scale or edit, or fails | `× web-1-x belongs to the ReplicaSet web-1, which k8rs cannot restart` (or `scale`, `edit`) · `× web-1-x: owner unknown: you may not get replicasets (403)` |
| a write key on a context with a name clash | `× Writes are off: two kubeconfig files use the same name (x shows which)` |
| on the terminal, when k8rs is left before the audit line of a refused write is known (user, 2026-12-29) | `the audit log may have no line for the refused restart of lab/web` |
| a cancel that could not be recorded | `◷ The audit log has no line for the cancel: <reason>` |
| the answer of a write whose context was left before the answer was on the screen (added 2026-12-29 in an unattended run, user to review) | `× In dev: the restart of lab/web: Not allowed: …` · `◷ In dev: the restart of lab/web: Done. The audit log has no line for this result: <reason>` · `✓ In dev: the restart of lab/web: Done.` · `✓ In dev: the manual run of lab/tick: Created the Job lab/tick-manual-101503.` (user, 2026-12-30) · `× In dev: the restart of lab/web was not sent: the audit log cannot be written: <reason>` · `◷ In dev: the drain of worker-2: Stopped after 1 of 2 pods: its connection was left. …` · `◷ In dev: the audit log has no line for the cancel: <reason>` |
| other operations | `✓ lab/crash is being deleted` · `✓ worker-2 is closed to new pods` · `✓ worker-2 takes new pods again` · `✓ k8rs-pending was approved` · `✓ lab/tick is suspended.` · `✓ lab/tick starts Jobs again.` · `✓ Created the Job lab/tick-manual-101503. :jobs shows it.` |
| the object is gone | `× lab/web was deleted, so there is nothing left to follow` |
| `C`, `Y` | `· Sent to your terminal to copy: kubectl get pods -A` · longer than 4096 bytes: `· Not copied: the text is longer than 4096 bytes.` · a name of 400 characters or more, which may be cut: `· Not copied: the name is too long.` · a name with anything but ASCII letters, digits and `. _ : @ + = , -`, or with a first `-` or `=`, because it is pasted behind a command (requests and roles take nearly any character): `· Not copied: this name is not safe to paste.` · the terminal cannot be written to: `× Not copied: <reason>` |

- A `✓`, and any line about something that is over, goes away with the next key press after it was on the screen. `◌` and stuck stay until they change.
- "New" after a restart is a pod of a template that no pod of the workload had when `Enter` was pressed; after a scale, a pod that was not there then. Their number is the new pods that are here plus the ones that are still missing.
- The pods of a ReplicaSet that a Deployment adopted are counted too. Which ones it has is read when the dialog opens (`list replicasets`, 2 s at most); without an answer only the ReplicaSets named after the Deployment are known.
- While a rollout goes on, a Deployment may keep pods above its number (`maxSurge`); a scale down does not wait for the ones that are not ready. A restart that replaces nothing by itself (`OnDelete`, no pods) keeps its `accepted` line.
- `C` sends the command, and `Y` the name, with the OSC 52 sequence (decision 024). The terminal does not answer, so the line says `Sent`, never `copied`: a terminal or tmux may ignore it. The command has no `$ ` and no line break, so a paste does not run it by itself.
- `accepted` stands until the first progress. A line that has to be read first, such as a missing audit line, stands over the progress until the next key.
- One line at a time: a new operation replaces the older one's line. A context switch clears it, except the answer of a write that was not on the screen yet: it is said after the switch, with the context it is for (added 2026-12-29 in an unattended run, user to review). A context name longer than 24 characters loses its beginning there (`In …56789012:cluster/prod: `). A port-forward that opened is not said, because the switch closes it.
- Two results that come together, before either was on the screen, stand in one line, the older first; a `✓` or a `·` keeps the mark of the older one (approved by the user 2026-12-26; the `·` added with `C`): `× The audit log has no line for the cancel: disk full. web-1-x: owner unknown: …`

### Keys on a pod: the popup

The pod popup gets the owner and, under a rule, the keys that work on this pod. The same keys work on the row in the list, with the same meaning. A view or dialog opened from the popup comes back to the popup on `Esc`.

- `t`, `s` and `m` act on the owner. They are left out when there is none, or when it is not a Deployment, StatefulSet or DaemonSet; a DaemonSet has no `s`.
- The Owner line, in the pod popup and in the Problems popup of a finding that has a pod (user, 2026-12-26):

  | The pod | Text |
  |---|---|
  | has a Deployment, StatefulSet or DaemonSet | `Deployment lab/web` |
  | has another owner: a Job, a custom resource, a Node, a ReplicaSet without a Deployment | `Job broken-job`, without a namespace: the pod does not say whether that kind has one |
  | has no owner | `none · nothing replaces it` |
  | its ReplicaSet is being read | `◌ reading…` |
  | 403 | `not known: you may not get replicasets (403)`; everything else in the popup stays |
  | its ReplicaSet is gone | `not known: its ReplicaSet was deleted` |
  | any other failure | `not known: <reason>`; opening the popup again asks again |

- Under `--read-only` and on a name clash only `l`, `d` and `y` are listed.
- The row that names the owner appears once the owner is known.
- At 80×24 the blank lines go. When it is still too high, the container rows are cut first, then the end of "What it means", with one `…` row in their place, then Where and Owner. Only when that is not enough (a notice above the tab) the `…` row and "What it means" go too. The status, the next step and the keys always stay (2026-12-31).

A pod with an owner, 120×36:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · lab · 18 ─────────────────────────────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE NAME                 READY STATUS                     RESTARTS     AGE                                     │
│ lab       bad-config           0/1   CreateContainerConfigError 0            23h                                     │
│ lab       bad-image            0/1   ImagePullBackOff           0            23h                                     │
│ lab       bad-name             0/1   InvalidImageName           0            23h                                     │
│ lab       broken-job╭─ Pod · lab/web-55ff88695f-l9gft ─────────────────────────────────────────╮                     │
│ lab       chatty    │                                                                          │                     │
│ lab       clean-exit│  Status     Running                                                      │                     │
│ lab       crash     │                                                                          │                     │
│ lab       db-0      │  Container  c   busybox:1.36.1                                           │                     │
│ lab       http      │    restarts 1   last run Terminated · Unknown · exit code 255            │                     │
│ lab       init-crash│    ready    yes                                                          │                     │
│ lab       killed    │                                                                          │                     │
│ lab       oom       │  Where      node k8rs-control-plane   pod IP 10.244.0.21                 │                     │
│ lab       stopped   │  Owner      Deployment lab/web                                           │                     │
│ lab       stuck     │                                                                          │                     │
│ lab       unhealthy │  Next step to learn                                                      │                     │
│▶lab       web-55ff88│    $ kubectl describe pod web-55ff88695f-l9gft -n lab                    │                     │
│ lab       web-55ff88│    shows its events and settings                                         │                     │
│ lab       with-volum│                                                                          │                     │
│                     ├──────────────────────────────────────────────────────────────────────────┤                     │
│                     │  l logs     d describe   y YAML    e shell   w forward a port            │                     │
│                     │  t restart  s scale      m edit    on the Deployment lab/web             │                     │
│                     │  Delete  delete this pod                                                 │                     │
│                     ╰────────────────────────────────────────────────────────────── esc close ─╯                     │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod web-55ff88695f-l9gft -n lab                                                      kubectl parity
  esc close   ? help   q quit
```

A pod without one, 80×24:

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ P╭─ Pod · lab/crash ────────────────────────────────────────────────────╮───╮
│ NA│  Status     CrashLoopBackOff                                         │  …│
│ la│  What it means                                                       │  …│
│ la│    It crashed (exit code 1); Kubernetes waits longer before each     │  …│
│ la│    restart                                                           │  …│
│ la│  Container  crash   busybox:1.36.1                                   │  …│
│ la│    restarts 284   last run Terminated · Error · exit code 1          │) …│
│ la│    ready    no                                                       │o)…│
│▶la│  Where      node k8rs-control-plane   pod IP 10.244.0.8              │o)…│
│ la│  Owner      none · nothing replaces it                               │) …│
│ la│  Next step to learn                                                  │) …│
│ la│    $ kubectl logs crash -n lab --previous                            │o)…│
│ la│    shows why the last run crashed                                    │o)…│
│ la├──────────────────────────────────────────────────────────────────────┤o)…│
│ la│  l logs     d describe   y YAML    w forward a port                  │o)…│
│ la│  Delete  delete this pod                                             │  …│
│ la╰────────────────────────────────────────────────────────── esc close ─╯o)…│
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl describe pod crash -n lab                             kubectl parity
  esc close  ? help  q quit
```

### Keys on a problem and on a node: the popups

Problems: the pod keys above on a finding that has a pod, and `u` when going back can help. The bottom of the popup of a `lab/web` pod whose new image does not exist:

```text
╭─ Problem · lab/web-6c9d8f7b54-tq8zs ─────────────────────────────────╮
│  Status     × error · ImagePullBackOff                               │
│  What it means                                                       │
│    The image busybox:doesnotexist could not be pulled.               │
│  Owner      Deployment lab/web · revision 2, the newest              │
├──────────────────────────────────────────────────────────────────────┤
│  u go back to revision 1 (busybox:1.36.1)                            │
│  l logs     d describe   y YAML                                      │
│  t restart  s scale      m edit    on the Deployment lab/web         │
│  Delete  delete this pod                                             │
╰────────────────────────────────────────────────────────── esc close ─╯
```

Nodes. On a node that is closed, `o` reads `o open to new pods`:

```text
╭─ Node · worker-2 ────────────────────────────────────────────────────╮
│  Runtime     containerd://2.3.4 · Debian GNU/Linux 13 (trixie)       │
│  Kernel      7.3.8-1-cachyos (amd64)                                 │
├──────────────────────────────────────────────────────────────────────┤
│  d describe   y YAML   o close to new pods   i drain                 │
╰────────────────────────────────────────────────────────── esc close ─╯
```

### Key lines and help in write mode

The write keys come after the read keys of the row, and what does not fit is dropped from the right as always; the popup and the help have them all.

```text
  l logs   d describe   y YAML   ⏎ detail   e shell   t restart   s scale   m edit   w forward   ? help   q quit
  ←/→ kind   j/k move   d describe   y YAML   t restart   s scale   u go back   m edit   / filter   ? help   q quit
  d describe   y YAML   ⏎ detail   o cordon   i drain   j/k move   / filter   P pods   ? help   q quit
  l logs  d describe  y YAML  ⏎ detail  e shell  t restart  ? help  q quit
  ←/→ kind  j/k move  d describe  y YAML  t restart  s scale  ? help  q quit
  d describe  y YAML  ⏎ detail  o cordon  i drain  j/k move  ? help  q quit
```

Help over Pods in write mode, 120×36 and 80×24:

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · lab · 18 ─────────────────────────────────────────────────────────────────────────── / filter · n namespace ─╮
│ NAMESPACE NAME                 READY STATUS                     RESTARTS     AGE                                     │
│ lab       bad-config           0/1   CreateContainerConfigError 0            23h                                     │
│ lab       bad-image            ╭─ Keys ─────────────────────────────────────────────╮                                │
│ lab       bad-name             │                                                    │                                │
│ lab       broken-job-svvrd     │  Everywhere                                        │                                │
│▶lab       chatty               │  1-6 · Tab         switch tab                      │                                │
│ lab       clean-exit           │  j k · ↑ ↓ · g G   move · first / last row         │                                │
│ lab       crash                │  x · :             switch context · go to a kind   │                                │
│ lab       db-0                 │  r · C · Y         try again · copy $ line · name  │                                │
│ lab       http                 │  ? · q             help · quit                     │                                │
│ lab       init-crash           │                                                    │                                │
│ lab       killed               │  On Pods                                           │                                │
│ lab       oom                  │  Enter             open detail                     │                                │
│ lab       stopped              │  Esc               close popup / clear filter      │                                │
│ lab       stuck                │  / · n             filter · pick namespace, or all │                                │
│ lab       unhealthy            │  b                 sort by restarts or age         │                                │
│ lab       web-55ff88695f-l9gft │  l · d · y         logs · describe · YAML          │                                │
│ lab       web-55ff88695f-xdqzr │  e · w             shell · forward a port          │                                │
│ lab       with-volume          │  t · s             restart · scale its owner       │                                │
│                                │  m                 edit owner, shows hidden values │                                │
│                                │  Delete            delete the pod                  │                                │
│                                │                                                    │                                │
│                                │  k8rs changes the cluster only after you confirm.  │                                │
│                                │  Every try is written to the audit log.            │                                │
│                                │                                                    │                                │
│                                ╰────────────────────────────────────────────────────╯                                │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n lab                                                                               kubectl parity
  ? close help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]  4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · lab╭─ Keys ─────────────────────────────────────────────╮────────────╮
│ NAMESPACE N│  Everywhere                                        │ESTARTS    …│
│ lab       b│  1-6 · Tab         switch tab                      │           …│
│ lab       b│  j k · ↑ ↓ · g G   move · first / last row         │           …│
│ lab       b│  x · :             switch context · go to a kind   │           …│
│ lab       b│  r · C · Y         try again · copy $ line · name  │           …│
│▶lab       c│  ? · q             help · quit                     │ (19h ago) …│
│ lab       c│  On Pods                                           │84 (4m ago)…│
│ lab       c│  Enter             open detail                     │84 (3m ago)…│
│ lab       d│  Esc               close popup / clear filter      │ (19h ago) …│
│ lab       h│  / · n             filter · pick namespace, or all │ (19h ago) …│
│ lab       i│  b                 sort by restarts or age         │86 (6m ago)…│
│ lab       k│  l · d · y         logs · describe · YAML          │85 (3m ago)…│
│ lab       o│  e · w             shell · forward a port          │85 (2m ago)…│
│ lab       s│  t · s             restart · scale its owner       │84 (2m ago)…│
│ lab       s│  m                 edit owner, shows hidden values │           …│
│ lab       u│  Delete            delete the pod                  │62 (3m ago)…│
╰────────────╰────────────────────────────────────────────────────╯────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n lab                                       kubectl parity
  ? close help  q quit
```

The other write keys, each in its own group: Problems `u` go back to the previous version · Nodes `o · i` cordon · drain · Resources `t · s`, `u`, `m` (`edit, shows hidden values`) on the workloads, `z · h` (`suspend · run now`, or `resume · run now`) on CronJobs · Analysis, Certificates `a` approve the request. `/ · n` is one row only where the open tab would have more than nine; else each has its own. The closing lines at 120×36:

| Mode | Lines |
|---|---|
| writes on | `k8rs changes the cluster only after you confirm.` · `Every try is written to the audit log.` |
| `--read-only` | `k8rs only reads. It never changes your cluster.` · `The $ line shows the same view as kubectl.` (as today, without any write key) |
| protected, writes off | `Writes are off: this context is protected.` · `Any write key asks for its name to turn them on.` |
| name clash | `Writes are off: two files use the same name.` · `x shows which. Rename it, or start with one file.` (without any write key) |

Until k8rs is connected the lines are those of `--read-only`. Over a dialog the help lists its keys under `In a dialog`: `Enter` confirm (only once it works) · `Esc` cancel, back to the number, or close.

### Header: read-only, protected, forwards

```text
plain, --read-only, a forward:
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                                   kind-k8rs   ● connected
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                       kind-k8rs   read-only   ● connected
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0  ⇄ lab/http:8080                  kind-k8rs   ● connected
 ⬢ k8rs │ v1.37.0                                       kind-k8rs   ● connected
 ⬢ k8rs │ v1.37.0                           kind-k8rs   read-only   ● connected
 ⬢ k8rs │ v1.37.0  ⇄ lab/http:8080                      kind-k8rs   ● connected
a name clash, alone and with --read-only:
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0                      kind-k8rs   name clash   ● connected
 ⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0          kind-k8rs   name clash · read-only   ● connected
 ⬢ k8rs │ v1.37.0                          kind-k8rs   name clash   ● connected
 ⬢ k8rs │ v1.37.0              kind-k8rs   name clash · read-only   ● connected
a protected context: writes off, writes on, under --read-only (the whole row is red):
 ⬢ k8rs │ cluster https://10.0.0.1:6443  kubernetes v1.37.0              prod-eu   PROTECTED · writes off   ● connected
 ⬢ k8rs │ cluster https://10.0.0.1:6443  kubernetes v1.37.0               prod-eu   PROTECTED · writes ON   ● connected
 ⬢ k8rs │ cluster https://10.0.0.1:6443  kubernetes v1.37.0               prod-eu   PROTECTED · read-only   ● connected
 ⬢ k8rs │ v1.37.0                prod-eu   PROTECTED · writes off   ● connected
 ⬢ k8rs │ v1.37.0                 prod-eu   PROTECTED · writes ON   ● connected
 ⬢ k8rs │ v1.37.0                 prod-eu   PROTECTED · read-only   ● connected
a protected context with a name clash, alone and with --read-only (the whole row is red):
 ⬢ k8rs │ cluster https://10.0.0.1:6443  kubernetes v1.37.0              prod-eu   PROTECTED · name clash   ● connected
 ⬢ k8rs │ cluster https://10.0.0.1:6443  kubernetes v1.37.0  prod-eu   PROTECTED · name clash · read-only   ● connected
 ⬢ k8rs │ v1.37.0                prod-eu   PROTECTED · name clash   ● connected
 ⬢ k8rs │ v1.37.0    prod-eu   PROTECTED · name clash · read-only   ● connected
```

- **Protected** is the word on screen for a marked context. The whole header row is drawn in the error role with colours swapped, so no new palette role is needed, and the word is there without colour too.
- When the row is too narrow, the cluster URL goes first, then the forwards become a number (`⇄ 2`), then the label stands one cell closer to what follows it, then a long context name is cut with `…`, then the namespace; when fewer than 4 characters of the namespace would be left, the Kubernetes version goes instead (user, 2026-12-25). If that is not enough either, the context name is cut further. The words about writes and the connection state always stay. In the red row of a protected context the label has the colours of the row.
- **A context of an added file** has the last two parts of the path before its name; see "Context picker: added kubeconfig files".
- **Forwards** are named `⇄ namespace/pod:local port`, two spaces apart, as many as fit, then `+2`.

### Protected contexts (production guard)

In the context picker `p` protects the highlighted context, at once and without a question. The context then starts with writes off; if it is the current one, they go off now.

```text
╭─ Context ──────────────────────────────────╮
│                                            │
│▶ kind-k8rs   current                       │
│  kind-test                                 │
│  prod-eu   protected                       │
│                                            │
╰─────── ⏎ pick  p protect  A add file  esc ─╯
```

The word `protected` is in the error role, like the header (user, 2026-12-25). On a protected context the border says `p unprotect`. When the marks file cannot be read, `p` is not offered. When it cannot be written, the same place says so and nothing changes: `× ~/.config/k8rs/marked-contexts could not be written (permission denied), so nothing changed.` It stays there until the next change of a mark. The box is 46 columns wide, or 72 when a name with its marks, a message or a name clash needs more:

```text
╭─ Context ────────────────────────────────────────────────────────────╮
│                                                                      │
│▶ kind-k8rs   current · protected                                     │
│  kind-test   protected                                               │
│  prod-eu   protected                                                 │
│                                                                      │
│  × ~/.config/k8rs/marked-contexts could not be read (permission      │
│    denied), so every context counts as protected.                    │
│                                                                      │
╰──────────────────────────────────────────── ⏎ pick  A add file  esc ─╯
```

**Turning writes on** has no key of its own. Any write key in a protected context asks for the name:

```text
╭─ Writes are off · prod-eu ───────────────────────────────────────────╮
│                                                                      │
│  This context is protected, so k8rs only reads here.                 │
│  Type its name to turn writes on until you leave it.                 │
│                                                                      │
│  Context  prod-eu                                                    │
│  Name     prod▏                                                      │
│                                                                      │
╰────────────────────────────────────────────────── esc keep them off ─╯
```

With the right name the border says `⏎ turn writes on   esc keep them off`. The write key then has to be pressed again. Under `--read-only` a write key does nothing and this never opens.

**Removing the protection** turns writes on as well, so it asks for the name in the same way:

```text
╭─ Remove the protection · prod-eu ────────────────────────────────────╮
│                                                                      │
│  k8rs will be able to change this cluster again, now and after every │
│  start.                                                              │
│                                                                      │
│  Context  prod-eu                                                    │
│  Name     prod-eu▏                                                   │
│                                                                      │
╰───────────────────────────────────────────── ⏎ remove   esc keep it ─╯
```

Where that is not true, the first sentence says what is (user, 2026-12-25):

| Context | Text |
|---|---|
| has a name clash, with or without `--read-only` | Writes stay off here because of the name clash. Once that is fixed, k8rs can change this cluster. |
| `--read-only` | Writes stay off now because of --read-only. Without it, k8rs can change this cluster. |

When the name was opened in an added file before it was marked, taking the mark off opens it there too, and one more sentence says so (**added 2026-12-30 in an unattended run, user to review**): `This also opens it in the added files where you opened it before.`

A context with a name clash never opens "Writes are off": typing its name would not turn them on (decision 015). A write key there says why in the status line.

## States

### Loading

Loading is not empty. The table header is drawn, the body says what is being fetched and how much has arrived so far, and the header says `◌ loading`. Overview and Nodes use the same layout, with their own word ("Loading nodes…").

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                     kind-k8rs   ◌ loading
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces ──────────────────────────────────────────────────────────────────────────────────────────────╮
│ NAMESPACE          NAME                                       READY STATUS           RESTARTS     AGE                │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                   ◌ Loading pods…                                                    │
│                                                                                                                      │
│                               received 500 so far · large clusters take a few seconds                                │
│                                            this is not an empty list yet                                             │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                                                                   kubectl parity
  ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                         kind-k8rs   ◌ loading
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces ──────────────────────────────────────────────────────╮
│ NAMESPACE    NAME                       READY STATUS           RESTARTS   AGE│
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                               ◌ Loading pods…                                │
│                                                                              │
│           received 500 so far · large clusters take a few seconds            │
│                        this is not an empty list yet                         │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                           kubectl parity
  ? help  q quit
```

### Empty

This is shown only after the list has loaded with zero items. It says the answer is real and how to look elsewhere.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0  ns default                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Pods · namespace default · 0 ───────────────────────────────────────────────────────────────────────────────────────╮
│ NAMESPACE          NAME                                       READY STATUS           RESTARTS     AGE                │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                            No pods in namespace default.                                             │
│                                                                                                                      │
│                               The list is loaded; there is just nothing running here.                                │
│                           n  pick another namespace (demo, kube-system and shop have pods)                           │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n default                                                                           kubectl parity
  / filter   n namespace   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0  ns default                           kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · namespace default · 0 ───────────────────────────────────────────────╮
│ NAMESPACE    NAME                       READY STATUS           RESTARTS   AGE│
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                        No pods in namespace default.                         │
│                                                                              │
│           The list is loaded; there is just nothing running here.            │
│       n  pick another namespace (demo, kube-system and shop have pods)       │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n default                                   kubectl parity
  / filter  n namespace  ? help  q quit
```

### Permission denied (403)

A 403 on the cluster-wide list falls back to the kubeconfig context's namespace, then `default`; Warning events, Jobs and HPAs are then read there too. A denied node list leaves out the nodes only (section "Nodes denied"). The header shows the scope in effect, and the block names the missing permission and how to check it. The app keeps running: one denied list disables one view, not the tool.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0  scope: ns shop                   kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ You may not list pods in all namespaces ────────────────────────────────────────────────────────────────────────────╮
│ Kubernetes answered 403 Forbidden: pods is forbidden: User "dev" cannot list resource "pods" in API group "" at the… │
│ Showing namespace shop instead (from your kubeconfig context).                                                       │
│ Missing permission: list + watch on pods, all namespaces (a ClusterRole).                                            │
│ Check it yourself:  kubectl auth can-i list pods --all-namespaces                                                    │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ Pods · namespace shop · 2 ──────────────────────────────────────────────────────────────────────────────────────────╮
│ NAMESPACE          NAME                                       READY STATUS           RESTARTS     AGE                │
│▶shop               migrate-rl95t                              0/1   Completed        0            5m                 │
│ shop               worker                                     0/1   Pending          0            5m                 │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n shop                                                                              kubectl parity
  1-4 tabs   j/k move   ⏎ detail   / filter   n namespace   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0  scope: ns shop                       kind-k8rs   ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ You may not list pods in all namespaces ────────────────────────────────────╮
│ Kubernetes answered 403 Forbidden: pods is forbidden: User "dev" cannot li… │
│ Showing namespace shop instead (from your kubeconfig context).               │
│ Missing permission: list + watch on pods, all namespaces (a ClusterRole).    │
│ Check it yourself:  kubectl auth can-i list pods --all-namespaces            │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ Pods · namespace shop · 2 ──────────────────────────────────────────────────╮
│ NAMESPACE    NAME                       READY STATUS           RESTARTS   AGE│
│▶shop         migrate-rl95t              0/1   Completed        0          5m │
│ shop         worker                     0/1   Pending          0          5m │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -n shop                                      kubectl parity
  1-4 tabs  j/k move  ⏎ detail  / filter  n namespace  ? help  q quit
```

**When that namespace is denied too** (added 2026-12-31, decided by Claude, user to review), the first load has failed: no tab has data and the header says `× access denied`. The block names the namespace that was tried (`default` when the context names none) and gives the command that writes another one into the kubeconfig. `<namespace>` is for the user to replace. The same command is the `$` line, the one place where that line is not the read of the view, so `C` copies it whole. `r` reads the kubeconfig again. The command names the context, with `--kubeconfig` and `--context` as every `$` line; a context name that is not safe to show gives `--current`, or for an added file and for a context that is not the current one `kubectl config get-contexts`. Nothing in the block is cut unless it does not fit the screen, and then never the command. A 403 of another read of the first load keeps `You may not read this cluster`.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:45523                                                       onens   × access denied
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────










                            ╭─ You may not list pods here (403 Forbidden) ─────────────────╮
                            │ k8rs tried all namespaces, then namespace default.           │
                            │ Without a role, ask for one: list and watch on pods.         │
                            │                                                              │
                            │ With a role in another namespace, name it with this command  │
                            │ (C copies it), then press r:                                 │
                            │ kubectl config set-context onens --namespace=<namespace>     │
                            │                                                              │
                            │ Press r to try again                                         │
                            ╰──────────────────────────────────────────────────────────────╯










────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl config set-context onens --namespace=<namespace>                                              kubectl parity
  r retry now   ? help   q quit
```

```text
 ⬢ k8rs │                                               onens   × access denied
  1 Overview   2 Nodes   3 Pods   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────




        ╭─ You may not list pods here (403 Forbidden) ─────────────────╮
        │ k8rs tried all namespaces, then namespace default.           │
        │ Without a role, ask for one: list and watch on pods.         │
        │                                                              │
        │ With a role in another namespace, name it with this command  │
        │ (C copies it), then press r:                                 │
        │ kubectl config set-context onens --namespace=<namespace>     │
        │                                                              │
        │ Press r to try again                                         │
        ╰──────────────────────────────────────────────────────────────╯




────────────────────────────────────────────────────────────────────────────────
 $ kubectl config set-context onens --namespace=<namespace>      kubectl parity
  r retry now  ? help  q quit
```

### Login program

A kubeconfig user can be a program (`exec:`). At start it has the terminal, before k8rs draws anything. With k8rs open it never has it (decision 020), and k8rs waits up to 60 s.

- **While it runs** after a context switch or `r`, the tab body says `Waiting for the login program…`; the header says `◌ loading`. Every key works, also `q`.
- **When it gave no login**, the body is a block titled `The login program gave no login` with the sentence `Login needed. Run this in another terminal, then press r:`, under it the command `kubectl get ns --context <name>` in rows of its own, and then `Press r to try again`. The command has no quotes around it and goes on in the next row as a `Check it yourself` line does, so a pasted row never runs a part of a name (changed 2026-12-31). The header says `× login expired`. k8rs does not try again by itself, because each try may open a browser.
- **When the server refuses the login it gave** (401) at the first load, the body is the block `Your login has expired`, as for any refused login, but its last line is `Press r to try again` instead of `Retrying every 30 s`: kube may run the program for each request, and each run may open a browser. A tab that is opened meanwhile reads nothing. `r` connects anew, because kube may keep the refused login: the kubeconfig is read again and the program is asked for a new login. Meanwhile the body says `Waiting for the login program…`. A refused token of the kubeconfig itself is still tried every 30 s; only `r` reads the kubeconfig again and uses a token that was changed there.
- **When a login runs out later** and the program gives no new one, the data stays, the lists stop as their connections end, and the same sentence and command stand above the body on every tab, in the error colour; only a long name with `'` or `\` in it is cut. `r` starts them again, also over an open view or detail; a kind on Resources says `This list is read once you are logged in again.` Until the answer the row says `Waiting for the login program…`.
- **When the server fails later in another way** (it is away, or answers 5xx) and the program's login is over at once, each new try runs the program. After 5 tries in a row (about 25 s) the same notice stands above the body and k8rs waits for `r`, which keeps the data and the open view. With a login that is good for a while nothing is stopped: the header says `◌ reconnecting` and k8rs comes back by itself (decision 028).
- **When the server begins to refuse the login later** (401), the same notice stands above the body and k8rs waits for `r`. Each watch, list, report, open view or log that got the 401 ends, and what was read stays. A kind on Resources keeps the block `Your login has expired`, with `This list is read once you are logged in again.` in place of `Retrying every 30 s`; when another watch got its 401 first, the program is not run for this list and its block is `The login program gave no login`. Here `r` starts the context anew, as a switch to it does: the kubeconfig is read again, the program is asked for a new login, and the tab stays, but an open view or log closes, the port-forwards and a drain end, and the name of a protected context has to be typed again. After a login that only ran out, `r` also reads a log again that has no line; one with lines keeps them, and the next `r` reads it again. A log that only the kubelet of its node refuses (`the server has asked for the client to provide credentials`) fails alone, without the notice.
- **When the server begins to refuse a token or certificate of the kubeconfig itself** (401), no program is involved. The data stays, the header says `× login expired`, and above the body stands, wrapped and never cut: `Your login has expired. Log in again the way you normally do for this cluster, then press r.` It is there while a list, a report or an open describe or YAML view has this answer, so it goes by itself when the server takes the login again: k8rs goes on trying with the login it has, but does not read the kubeconfig again by itself. `r` does, and starts the context anew as above, also over an open view; with a login that is still refused the block `Your login has expired` follows in place of the data. A log alone brings no notice, because nothing reads it again by itself: `r` reads it again with the same login until a list has the 401 too, which can take about 5 minutes. In the container list of a log `r` does nothing.

The notice at 80×24, with a short name and with one that is longer than a row:

```text
  Login needed. Run this in another terminal, then press r:
  kubectl get ns --context dev
```

```text
  Login needed. Run this in another terminal, then press r:
  kubectl get ns --context 'ccccccccccccccccccccccccccccccccccccccccccccccc
      ccccccccccccccccccccccccccccccccccccccccccccccccccccc'
```

### API server unreachable

This is not a startup error. k8rs opens, shows this block in place of the tab body, and retries every 30 s (a fixed sentence, not a countdown: nothing redraws on a timer). `r` retries at once and reads the kubeconfig again first, after any failed first load, so a corrected address or namespace counts without a new start; the retry every 30 s does not read it. The header has no Kubernetes version yet, because the server never answered. A 403 or 404, or a 401 with a login program, is not retried on its own; the block says "Press r to try again". If the connection drops later, the header turns to `◌ reconnecting` first, and the last data stays visible. k8rs asks again after about 1 s, and then less often, up to every 30 to 60 s. An error with no block of its own (`Something went wrong talking to the cluster`) has its text wrapped in the block, not cut.

```text
 ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0                                 kind-k8rs   × unreachable
 [1 Overview]  2 Nodes   3 Pods   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────








                            ╭─ Can't reach the API server ─────────────────────────────────╮
                            │  k8rs could not connect to https://127.0.0.1:34263           │
                            │  for context kind-k8rs.                                      │
                            │                                                              │
                            │  Likely causes                                               │
                            │  • the cluster is stopped (for kind: docker ps)              │
                            │  • a VPN or proxy is blocking the address                    │
                            │  • the kubeconfig points at an old address                   │
                            │                                                              │
                            │  Retrying every 30 s · last error: Connection refused (os er…           │
                            │                                                              │
                            ╰──────────────────────────────────────────────────────────────╯









────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl cluster-info                                                                                  kubectl parity
  r retry now   ? help   q quit
```

```text
 ⬢ k8rs │ v1.37.0                                     kind-k8rs   × unreachable
 [1 Overview]  2 Nodes   3 Pods   4 Problems
────────────────────────────────────────────────────────────────────────────────


        ╭─ Can't reach the API server ─────────────────────────────────╮
        │                                                              │
        │  k8rs could not connect to https://127.0.0.1:34263           │
        │  for context kind-k8rs.                                      │
        │                                                              │
        │  Likely causes                                               │
        │  • the cluster is stopped (for kind: docker ps)              │
        │  • a VPN or proxy is blocking the address                    │
        │  • the kubeconfig points at an old address                   │
        │                                                              │
        │  Retrying every 30 s · last error: Connection refused (os er…           │
        │                                                              │
        ╰──────────────────────────────────────────────────────────────╯



────────────────────────────────────────────────────────────────────────────────
 $ kubectl cluster-info                                          kubectl parity
  r retry now   ? help   q quit
```

### No kubeconfig, or an unknown context

This is caught **before** the TUI starts, because raw mode must not be entered when there is nothing to show. The message goes to stderr and the exit code is 1.

```text
$ k8rs
k8rs: no kubeconfig found

  Looked in: $KUBECONFIG (not set), ~/.kube/config (missing)
  (with KUBECONFIG=/x it reads: Looked in: $KUBECONFIG = /x (missing))
  k8rs needs a kubeconfig to know which cluster to read.

  For the local test cluster:  kind create cluster --name k8rs
  Check yourself:              kubectl config current-context
$ echo $?
1

$ k8rs --context prod
k8rs: context "prod" is not in ~/.kube/config

  Contexts there: kind-k8rs
  (with other files: k8rs: context "prod" is not in any kubeconfig, and the contexts of all files)
  Check yourself:  kubectl config get-contexts
```

Without a current context, but with a context in any file, the list opens instead (section "Context picker: found kubeconfig files"). When there are added or found files, but none of them has a context, one more line for each kind, `Added files:` and `Found files:`, says why. When the list itself cannot be read, that line says so:

```text
$ k8rs
k8rs: no kubeconfig found

  Looked in: $KUBECONFIG (not set), ~/.kube/config (missing)
  Added files: ~/clusters/old.yaml (is not there), ~/clusters/new.yaml (is not valid YAML)
  (without access to the list it reads: Added files: ~/.config/k8rs/kubeconfigs could not be read (permission denied))
  k8rs needs a kubeconfig to know which cluster to read.

  For the local test cluster:  kind create cluster --name k8rs
  Check yourself:              kubectl config current-context
```

**Added 2026-12-31 in an unattended run, user to review:**
- The other reasons: `has no contexts`, and those of a file in the context picker. A file with a context is never named here, because the list opens (decision 034).
- An own kubeconfig that is there but has no contexts counts as none, and reads `$KUBECONFIG = /x (has no contexts)`. Without any added file its error is the one of a kubeconfig without a current-context.
- When the list may hold a secret (a line starts with neither `/` nor `~/`), no file is named: `Added files: a line of the list (not shown, it may hold a secret)`.
- Of a list that is too long a line of its own follows: `Only the first 50 files of ~/.config/k8rs/kubeconfigs are read.`
- An own kubeconfig that is broken or cannot be reached (no permission, a link to a drive that is not mounted), or that stands in `$KUBECONFIG` itself, is told as before; no list opens in its place.

A kubeconfig that was put into `$KUBECONFIG` itself, instead of its path, is not repeated, because its token and key would be in the message. That is taken from a line break, a blank after a colon, a quote before one, or a name that is too long for a file:

```text
$ KUBECONFIG="$(cat config)" k8rs
k8rs: no kubeconfig found

  Looked in: $KUBECONFIG, which is not the path of a file (not shown, it may hold a secret)
  k8rs needs a kubeconfig to know which cluster to read.
```

A path is shown up to 200 characters, then `…`. `context "prod" is not in …` names only the files of `$KUBECONFIG` that are there.

A context that is gone from an added file is not a startup error: the block `Something went wrong talking to the cluster` says it in place of the tab body.

```text
context "prod" is not in ~/clusters/izmir.yaml

  Contexts there: dev, test
  Check yourself:  kubectl --kubeconfig /home/me/clusters/izmir.yaml config get-contexts
```

A line that is too long for the block goes on in the next row, four cells deeper, so that no name can look like a line of its own. When the block is higher than the screen, the longest of the lines above the command is shortened with `…`; the command is always whole (**added 2026-12-31, user to review**).

A kubeconfig that cannot be used says which part is broken, and never repeats a line of a file, nor the path of a certificate or key: it can be one of a private key, or a key that was written where a path belongs. At start the sentence goes to stderr after `k8rs: `; with k8rs open the same block has it. One sentence each:

```text
the kubeconfig is not valid YAML; check it with `kubectl config view`
the certificate-authority in the kubeconfig is not valid PEM text
the client certificate or the client key is not valid PEM text
the file of client-key in the kubeconfig could not be read (no such file or directory)
client-key-data in the kubeconfig is not valid base64
the kubeconfig has no client-key
```

The last three are said of `client-certificate` and the first two of them of `certificate-authority` too.

Before the client is built, k8rs looks at the files that the chosen context uses (`certificate-authority`, `client-certificate`, `client-key`, `tokenFile`), each for at most 2 s. The sentence names the field, never the path (**added 2026-12-31, user to review**):

```text
the file of client-key in the kubeconfig is not a regular file
the file of client-key in the kubeconfig is larger than 4 MiB
the file of client-key in the kubeconfig gave no answer in 2 s
```

A token that cannot be sent, for example with a line break at its end, from the kubeconfig or from a login program, ends the connecting in the same places. The token is not repeated, and k8rs does not try again by itself, because each try may run a login program: the block says `Press r to try again`.

```text
could not build the API client; the token of this user may have a line break or another character that a token cannot have
```

The same holds for every other reason why k8rs cannot build its client once a login program (`exec:`) ran, for example a client certificate or key from it that is broken, or an `as:` of that user that cannot be sent. The sentence is that of the broken part, under it `Press r to try again`. The same broken certificate without a login program is tried again every 30 s, because its file may be mended meanwhile.

When a task of k8rs itself panics, the text of the panic is never on the screen, only `k8rs failed during this step`; the place of the panic is told when k8rs is left.

### Terminal too small

Below 80×24 nothing else is drawn, and only `Esc`, `Ctrl+C` and the key of the last line work: nobody would see what another key does (2026-12-31). The message shows the current size and redraws on resize. The last line names the key that quits. While a write runs (`◌ Sending…`, or a drain that is not over) `q` does nothing, and while a text is typed (a filter or a search, the `:` box, a name, a number of pods, the ports of a forward, the path of a kubeconfig file) or a dialog waits to ask for a name `q` does not quit either: the line is then `Ctrl+C  quit`, and `q  quit` again once that is over.

```text


                Terminal too small

           k8rs needs at least 80 × 24
                   now: 50 × 12

            make the window bigger, or
                     q  quit



```

## Decided at approval

1. **Flavour:** Mocha by default, with `--theme latte|frappe|macchiato|mocha` for light terminals; the choice is remembered (decision 005). The light background is not detected automatically, because detection is not reliable on every terminal.
2. **Failing group on Overview:** kept. It is not a Kubernetes phase, but without it `CrashLoopBackOff` pods would be counted as Running.
3. **Nodes at 120 columns:** CONTAINER-RUNTIME is hidden and shown in the detail popup. All ten `-o wide` columns need about 140 columns.
4. **Nodes `→` line, key hints, labels (user, 2026-12-14):** the `→` line names every hidden column (EXTERNAL-IP too) and the width the current rows need, not a fixed 140. Key hints show only the keys that work on Nodes, `esc close` with the popup open. The popup lists all labels, cut with `…`.
