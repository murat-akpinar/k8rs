# Screens

**Approved:** 2026-12-13 by the user, with the three choices in "Decided at approval" below. **Problems tab (tab 4) approved 2026-12-14:** the user left the decision to Claude, who approved it (cluster-wide list without `/` and `n`, `lab/stuck` and `shop/worker` as warnings, popup over the table's full width).

**Tab bar, Keys table and Help popup (Phase 4) approved 2026-12-17 by the user**, as drawn, with `x` (context picker), `b` (kind list) and `d` / `y` on Pods, Nodes and Problems.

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
| header | 1 | `⬢ k8rs │` context, cluster URL, Kubernetes version · connection state on the right | `Line` of `Span`s |
| tabs | 1 | the tab bar (see Tab bar), selected tab highlighted | `Tabs` |
| rule | 1 | `─` across | `Block` top border |
| body | rest | the tab's blocks | `Block::bordered().border_type(Rounded)` + widget |
| rule | 1 | `─` across | |
| `$` line | 1 | `$ <kubectl command>` for the current view · `kubectl parity` on the right | `Line` |
| keys | 1 | key hints valid **in the current state** | `Line` |

- At 80 columns the header drops the cluster URL and the `context` / `kubernetes` labels: `⬢ k8rs │ kind-k8rs · v1.37.0`. The Overview's Cluster block still shows the URL.
- When the scope is not "all namespaces", the header says so (`ns default`, `scope: ns shop`).
- The `$` line is display text only and is never executed. It names a command that prints the same data as the view. `kubectl parity` is left out when the command needs the whole width.
- In the mockups the selected tab is written `[1 Overview]`. On screen it is `accent` background with `base` text, so the brackets are not drawn.
- The selected table row starts with `▶` and has the `selected` background. Colour is never the only signal (see Palette).
- A popup is drawn over the tab after `Clear`, centred, with `esc close` in its bottom border. The `$` line follows the popup (for example `kubectl describe pod …`).
- A table shows a `Scrollbar` on its right border only when its rows don't fit. The sample cluster's 14 pods fit at both sizes, so no mockup shows one.
- Long text is cut with `…`, never wrapped into the next column.

### Tab bar

A tab's number never changes. The final bar has six tabs:

```text
  1 Overview   2 Nodes  [3 Pods]   4 Problems   5 Analysis   6 Resources
```

- The bar is 72 columns, so it fits at 80×24 (the bar before Phase 5 is 59).
- A tab is on the bar only once its phase has landed. Until Phase 5 there is no `5 Analysis`, and the bar is:

```text
  1 Overview   2 Nodes  [3 Pods]   4 Problems   6 Resources
```

- `5` does nothing while the tab is not there: no message, no beep. `Tab` and `Shift+Tab` go to the next and the previous tab on the bar, wrap around, and so skip a tab that is not there.
- The mockups of the screens drawn before this section show the bar their phase had. The bar above is the final one, and each later screen box draws it.

### Header connection state

| Shown | When |
|---|---|
| `● connected` (ok) | the last API call or watch event succeeded |
| `○ not connected yet` (muted) | before the first connection attempt; only the App shell, before Phase 2 connects |
| `◌ loading` (muted) | the first list for the current tab is still arriving |
| `◌ reconnecting` (warn) | a watch dropped and is being restored; data on screen may be stale |
| `× unreachable` (error) | the API server cannot be reached; retried forever, never an exit |
| `× access denied` (error) | the first load got a 403 (for example on nodes); the block names what Kubernetes said. A denied pod list is different: see Permission denied |
| `× not found` (error) | the API server answered 404; the address may not be a Kubernetes API server |
| `× error` (error) | any other failure, with its text |
| `× login expired` (error) | the API server answered 401; same layout as the 403 block, it says to log in again (REQUIREMENTS: a 401 is not a 403) |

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

One table for every read key. A key listed under a state works only there, and a key is never bound twice in the same state. While a popup, picker or view is open only its own keys work, plus `?` and `q`.

| Key | Action | Where |
|---|---|---|
| `1`–`6` | go to that tab (`5` does nothing until Phase 5) | everywhere except with a popup, picker or view open |
| `Tab` `Shift+Tab` | next / previous tab on the bar | same |
| `j` `k` · `↑` `↓` | move the selection; scroll in a view | tables, lists, pickers, log / describe / YAML views |
| `g` `G` | first / last row; top / bottom of a view | same |
| `Enter` | open the detail popup | Nodes, Pods, Problems |
| `Enter` | in the kind list, move to its table; in the table, open describe where the kind has `d`, else YAML where it has `y`, else nothing; Events open the full message | Resources |
| `Enter` | choose the highlighted name | pickers: namespace, context, container |
| `Esc` | close the popup, picker or view · clear an active filter · in a Resources table with no filter, back to the kind list | popup, picker, view, filter, Resources table |
| `/` | filter by name; in Resources, the focused pane (kind names or object names) | Pods, Resources (Nodes later, when clusters have many) |
| `n` | pick a namespace, or all | Pods, Resources (namespaced kinds only; cluster-scoped kinds ignore it) |
| `x` | pick the context | everywhere except with a popup, picker, view or the filter prompt open |
| `b` | show / hide the kind list | Resources |
| `l` | logs of the selected pod | Pods, Problems (on a row that has a pod); never in Resources |
| `d` | describe | Pods, Nodes, Problems (pod and node rows), and the Resources kinds that have it (per-kind table of the Resources screen design) |
| `y` | YAML | same places as `d`, and the Resources kinds that have it |
| `v` | reveal hidden values (env values, ConfigMap values) | YAML views |
| `f` | follow on / off | log view |
| `p` | the previous run of the container on / off | log view |
| `c` | pick the container, init containers marked | log view of a pod with more than one container |
| `r` | try again: reconnect, resume an ended log stream, check a failed or not-installed kind again | the unreachable state, an ended log stream, a failed or not-installed kind |
| `?` | help popup, `?` again closes it | everywhere |
| `q` | quit | everywhere; inside the filter prompt `q` is text and `Esc` leaves first |
| `Ctrl+C` | quit | everywhere, also inside the filter prompt (raw mode turns it into a key, not a signal) |

- **Letters used by read keys:** `b c d f g j k l n p q r v x y` and `G`. Nothing else is bound, so a new read key takes a letter outside this list.
- **The key line** (bottom row) lists the keys of the current state, most useful first, and always ends with `? help  q quit`. The gap is three spaces at 120 columns and two at 80. A hint that does not fit whole is left out, from the right, before `? help` and `q quit`; a hint is never cut in the middle. What is left out is still in the help popup.
- The user chose `x` and `b`, and `d` / `y` on Pods, Nodes and Problems, when approving this section (2026-12-17). The todo had only fixed `l` for Pods and Problems, and `d` / `y` for Resources.

### Write keys (provisional)

For Phase 6, drawn only in write mode, and **provisional until the Phase 6 write decision confirms or changes them**. Each takes a letter outside the read list, so none shares a letter with a read key, and none has a read meaning in any state.

| Key | Operation |
|---|---|
| `s` | scale |
| `t` | rollout restart |
| `u` | rollout undo |
| `Delete` | delete pod |
| `o` | cordon / uncordon |
| `i` | drain |
| `e` | exec |
| `w` | port-forward |
| `m` | edit |
| `a` | approve CSR |

## Overview (tab 1)

The Cluster block is key/value lines plus a `Gauge` for nodes ready. "Pods by phase" is a horizontal `BarChart` in four groups:
- **Running:** phase Running and no container failing.
- **Pending:** phase Pending, not scheduled or not started.
- **Failing:** phase Failed, or any container waiting with an error reason such as `CrashLoopBackOff` or `ImagePullBackOff`.
- **Completed:** phase Succeeded.

Kubernetes reports `CrashLoopBackOff` pods as phase Running, so the plain phase would hide them. That is why there is a Failing group. Certificates use one `LineGauge` per certificate: the time left as a share of the certificate's whole validity, coloured by days left (> 30 ok, 8–30 warn, ≤ 7 or expired error). "Needs attention" lists failing and pending pods, each with a one-line plain-language reason. It uses the Problems tab's row wording, and shows at most its first entries; when nothing needs attention it says "Nothing needs attention · N pods running" (same as the empty Problems tab).

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
 [1 Overview]  2 Nodes   3 Pods   4 Problems
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 ╭─ Cluster ──────────────────────────────────────────────╮  ╭─ Pods by phase · 14 total ─────────────────────────────╮
 │                                                        │  │                                                        │
 │  Context       kind-k8rs                               │  │  Running    ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇ 11      │
 │  API server    https://127.0.0.1:34263                 │  │                                                        │
 │  Kubernetes    v1.37.0                                 │  │  Pending    ▇▇▇ 1                                      │
 │  Created       2026-12-13  (today)                     │  │                                                        │
 │  Namespaces    7                                       │  │  Failing    ▇▇▇ 1                                      │
 │                                                        │  │                                                        │
 │  Nodes ready   ████████████████████████  1 / 1  100%   │  │  Completed  ▇▇▇ 1                                      │
 │                                                        │  │                                                        │
 ╰────────────────────────────────────────────────────────╯  ╰────────────────────────────────────────────────────────╯

 ╭─ Certificates · from your kubeconfig ──────────────────────────────────────────────────────────────────────────────╮
 │                                                                                                                    │
 │  Cluster CA          ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━─   3650 days left   expires 2036-12-11   │
 │  Client certificate  ━━━━━────────────────────────────────────────────────    365 days left   expires 2027-12-13   │
 │                                                                                                                    │
 ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 ╭─ Needs attention · 2 ──────────────────────────────────────────────────────────────────────────────────────────────╮
 │                                                                                                                    │
 │  × demo/api     CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart           │
 │  ◷ shop/worker  Pending · no node can accept it: Insufficient cpu                                                  │
 │                                                                                                                    │
 │  The 11 other pods are running. 4 Problems lists everything.                                                       │
 │                                                                                                                    │
 ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯

────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl cluster-info && kubectl get nodes && kubectl get pods -A                                      kubectl parity
  1-4 tabs   j/k move   ⏎ detail   / filter   n namespace   ? help   q quit
```

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
 [1 Overview]  2 Nodes   3 Pods   4 Problems
────────────────────────────────────────────────────────────────────────────────
╭─ Cluster ───────────────────────────╮  ╭─ Pods · 14 ─────────────────────────╮
│ Context     kind-k8rs               │  │ Running    ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇ 11    │
│ API         https://127.0.0.1:34263 │  │ Pending    ▇▇ 1                     │
│ Kubernetes  v1.37.0                 │  │ Failing    ▇▇ 1                     │
│ Created     2026-12-13 (today)      │  │ Completed  ▇▇ 1                     │
│ Namespaces  7                       │  │                                     │
│ Nodes ready ██████████ 1/1          │  │                                     │
╰─────────────────────────────────────╯  ╰─────────────────────────────────────╯
╭─ Certificates ───────────────────────────────────────────────────────────────╮
│ Cluster CA   ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━─  3650 days left · 2036-12-11 │
│ Client cert  ━━━───────────────────────────────   365 days left · 2027-12-13 │
╰──────────────────────────────────────────────────────────────────────────────╯
╭─ Needs attention · 2 · the other 11 pods are running ────────────────────────╮
│ × demo/api     CrashLoopBackOff · it crashed (exit code 1); Kubernetes …     │
│ ◷ shop/worker  Pending · no node can accept it: Insufficient cpu             │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl cluster-info && kubectl get nodes && kubectl get pods -A
  1-4 tabs  j/k move  ⏎ detail  / filter  n namespace  ? help  q quit
```

At 80 columns, Cluster and Pods sit side by side in narrower blocks. Certificates lose the "expires" label, and each "Needs attention" entry is one line, cut with `…`.

## Nodes (tab 2) and node detail popup

The table shows the `kubectl get nodes -o wide` columns, in the same order and with the same headers. Columns that don't fit are hidden from the right, and a `→` line names every hidden one and the width all of them need for the rows on screen. They are all in the detail popup. `Enter` opens the popup: conditions in plain words, capacity vs allocatable, address, taints, labels (all of them, cut with `…`), runtime and kernel. The key line lists only keys that work here: `/` and `n` are Pods keys, and while the popup is open it shows `esc close`.

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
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
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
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

## Pods (tab 3)

Columns are those of `kubectl get pods -A`: NAMESPACE, NAME, READY, STATUS, RESTARTS, AGE. In a single namespace the NAMESPACE column stays, so the layout does not shift. STATUS is coloured: ok for Running, warn for Pending, error for failing statuses, muted for Completed. Rows are sorted like kubectl: namespace, then name.

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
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
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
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

"What it means" is the `why` sentence of the rules' finding for this pod (one per finding; a container's finding starts with its name), the same text the Problems tab and Overview use. A pod no rule flags has no "What it means" section, only its status. The popup also suggests the next `kubectl` command to learn. The command is shown, never run.

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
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
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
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

The filter prompt takes the last body row. It matches on name as the user types, and the title counts matches. The namespace picker is a centred `List` popup, with "all namespaces" first. Both look the same at 120 columns, only centred in the wider table.

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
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
 $ kubectl get pods -A | grep web                                kubectl parity
  type to filter   ⏎ keep filter   esc clear   ↑↓ move
```

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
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

## Problems (tab 4)

Everything the rules flag, and nothing healthy, in one list. The rules are the ones in `src/rules.rs`; this file fixes only how they look. A row is `× namespace/pod[/container]  STATUS · one-line why`:
- `×` is an error, `◷` a warning (waiting or stuck). Rows are sorted errors first, then warnings, then namespace/name.
- `/container` is shown for init containers and for pods with more than one container.
- STATUS is the word kubectl shows. The sentence after `·` is plain language and is cut with `…` when the row is too long; the popup has the whole text.
- The title counts findings. The list is always cluster-wide: `n` (namespace) and `/` (filter) are not offered here, and are left out of the key hints.
- The `$` line follows the selected row: the first command of its finding (`kubectl logs … --previous`, `kubectl describe pod …`), or `kubectl get pods -A` when the list is empty.
- A waiting reason the rules have no sentence for (for example `CreateContainerError`) reads `it cannot start (<reason>); kubelet says: <message>`. The message is the kubelet's own text, cut with `…` like any other. Only `ContainerCreating` and `PodInitializing` are left out: those are normal starting up, not a problem. Example row (not in the sample data below):
  `× lab/broken  CreateContainerError · it cannot start (CreateContainerError); kubelet says: failed to create c…`
- Node findings (not ready, pressure) and probe failures from events use the same row, with `Node` or the pod name. The sample below has none of them: probe failures arrive with the events box, and `lab/unhealthy` joins the list then.
- Sample data: kind with `seed` + `seed-extra` (12 findings: the 10 `lab` problem pods other than `unhealthy`, `demo/api` and `shop/worker`).

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 12 · 10 errors · 2 warnings ─────────────────────────────────────────────────────────────────────────────╮
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart      │
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-config does not exist                      │
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could not be pulled                             │
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is not valid                                 │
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
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                                                                   kubectl parity
  1-4 tabs   j/k move   ⏎ detail   ? help   q quit
```

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 12 ──────────────────────────────────────────────────────────────╮
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernet…│
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-co…│
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could n…│
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is n…│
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
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                           kubectl parity
  1-4 tabs  j/k move  ⏎ detail  ? help  q quit
```

### Problem detail popup

`Enter` opens the full explanation: severity and status, what it means, the container that failed, where it runs, and the commands to learn more (every command comes from the finding). The popup covers the table's width because the rows are long. The sample is `lab/oom`. At 80 columns the "Where" line is dropped.

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 12 · 10 errors · 2 warnings ─────────────────────────────────────────────────────────────────────────────╮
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
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 12 ──────────────────────────────────────────────────────────────╮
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
- **Events denied (403):** one `Note` line at the top of the block; pod and node findings still show, and probe failures are simply absent. No retry loop.
- **Events unreadable (any other failure):** the same `Note` line, `Events could not be read (<reason>), so probe failures may be missing.` It goes away when the watch recovers.

Loading, 120×36 and 80×24:

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                              ◌ loading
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
 ⬢ k8rs │ kind-k8rs · v1.37.0                                         ◌ loading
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
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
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
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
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
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 12 · 10 errors · 2 warnings ─────────────────────────────────────────────────────────────────────────────╮
│ Note  Events are denied (403), so probe failures are not shown.                                                      │
│                                                                                                                      │
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernetes waits longer before each restart      │
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-config does not exist                      │
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could not be pulled                             │
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is not valid                                 │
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
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                                                                   kubectl parity
  1-4 tabs   j/k move   ⏎ detail   ? help   q quit
```

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
  1 Overview   2 Nodes   3 Pods  [4 Problems]
────────────────────────────────────────────────────────────────────────────────
╭─ Problems · 12 ──────────────────────────────────────────────────────────────╮
│ Note  Events are denied (403), so probe failures are not shown.              │
│                                                                              │
│▶× demo/api             CrashLoopBackOff · it crashed (exit code 1); Kubernet…│
│ × lab/bad-config       CreateContainerConfigError · the ConfigMap no-such-co…│
│ × lab/bad-image        ErrImagePull · the image busybox:doesnotexist could n…│
│ × lab/bad-name         InvalidImageName · the image name NGINX:::latest is n…│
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
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl logs api -n demo --previous                           kubectl parity
  1-4 tabs  j/k move  ⏎ detail  ? help  q quit
```

## Help popup (`?`)

The popup groups the keys by where they work: **Everywhere** first, then one group named after the screen underneath (`On Pods`, `On Problems`, `On Resources`, `In a log view`, …). It lists only keys that work there, so it is short enough for 80×24 without scrolling. With the popup open the key line shows `? close help   q quit`. At 80×24 the blank lines and the closing note are left out; at 120×36 they are kept. No write key is listed until write mode exists.

Shown over Pods, which has the most keys of the screens that exist today:

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                            ● connected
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
│ kube-system        kube-apiserv│  x                 switch context                  │0            5m                 │
│ kube-system        kube-control│  r                 try again after a failure       │0            5m                 │
│ kube-system        kube-proxy-l│  ? · q             help · quit                     │0            5m                 │
│ kube-system        kube-schedul│                                                    │0            5m                 │
│ local-path-storage local-path-p│  On Pods                                           │0            5m                 │
│ shop               migrate-rl95│  Enter             open detail                     │0            5m                 │
│ shop               worker      │  Esc               close popup / clear filter      │0            5m                 │
│                                │  /                 filter by name                  │                                │
│                                │  n                 pick namespace, or all          │                                │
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
│                                                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                                                                   kubectl parity
  ? close help   q quit
```

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0                                       ● connected
  1 Overview   2 Nodes  [3 Pods]   4 Problems   5 Analysis   6 Resources
────────────────────────────────────────────────────────────────────────────────
╭─ Pods · all namespaces · 14 ─────────────────────────────────────────────────╮
│ NAMESPACE  ╭─ Keys ─────────────────────────────────────────────╮STARTS   AGE│
│▶demo       │  Everywhere                                        │(2m ago) 5m │
│ demo       │  1-6 · Tab         switch tab                      │         5m │
│ demo       │  j k · ↑ ↓ · g G   move · first / last row         │         5m │
│ kube-system│  x                 switch context                  │         5m │
│ kube-system│  r                 try again after a failure       │         5m │
│ kube-system│  ? · q             help · quit                     │         5m │
│ kube-system│  On Pods                                           │         5m │
│ kube-system│  Enter             open detail                     │         5m │
│ kube-system│  Esc               close popup / clear filter      │         5m │
│ kube-system│  /                 filter by name                  │         5m │
│ kube-system│  n                 pick namespace, or all          │         5m │
│ local-path-│  l                 logs of the selected pod        │         5m │
│ shop       │  d · y             describe · YAML                 │         5m │
│ shop       ╰────────────────────────────────────────────────────╯         5m │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
────────────────────────────────────────────────────────────────────────────────
 $ kubectl get pods -A                                           kubectl parity
  ? close help   q quit
```

## States

### Loading

Loading is not empty. The table header is drawn, the body says what is being fetched and how much has arrived so far, and the header says `◌ loading`. Overview and Nodes use the same layout, with their own word ("Loading nodes…").

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                              ◌ loading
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
  1-4 tabs   j/k move   ⏎ detail   / filter   n namespace   ? help   q quit
```

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0                                         ◌ loading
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
  1-4 tabs  j/k move  ⏎ detail  / filter  n namespace  ? help  q quit
```

### Empty

This is shown only after the list has loaded with zero items. It says the answer is real and how to look elsewhere.

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0  ns default                ● connected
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
  1-4 tabs   j/k move   ⏎ detail   / filter   n namespace   ? help   q quit
```

```text
 ⬢ k8rs │ kind-k8rs · v1.37.0  ns default                           ● connected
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
  1-4 tabs  j/k move  ⏎ detail  / filter  n namespace  ? help  q quit
```

### Permission denied (403)

A 403 on the cluster-wide list falls back to the kubeconfig context's namespace, then `default`. The header shows the scope in effect, and the block names the missing permission and how to check it. The app keeps running: one denied list disables one view, not the tool.

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0  scope: ns shop            ● connected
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
 ⬢ k8rs │ kind-k8rs · v1.37.0  scope: ns shop                       ● connected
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

### API server unreachable

This is not a startup error. k8rs opens, shows this block in place of the tab body, and retries every 30 s (a fixed sentence, not a countdown: nothing redraws on a timer). `r` retries at once. The header has no Kubernetes version yet, because the server never answered. A 403 or 404 is not retried on its own; the block says "Press r to try again". If the connection drops later, the header turns to `◌ reconnecting` first, and the last data stays visible.

```text
 ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0                          × unreachable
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
 ⬢ k8rs │ kind-k8rs · v1.37.0                                     × unreachable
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
  Check yourself:  kubectl config get-contexts
```

### Terminal too small

Below 80×24 nothing else is drawn. The message shows the current size and redraws on resize.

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
