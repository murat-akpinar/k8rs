# 013 - `r` asks for a new LIST beside the watch on Analysis and Resources too

_Date: 2026-12-25 · Status: accepted (2026-12-25)_

## Context
Decision 012 gave the five always-watched stores a new LIST beside the running watch. The Analysis lists and the Resources table still started over on `r`, and the Resources table also by itself every 30 s. While an object stays unreadable every LIST fails, so the rows that were there were lost.

## Decision
The watch of every Resources kind and of every Analysis list works as in 012. After an unreadable object the Resources table keeps its rows and gets no timer, and the header says `◌ data incomplete`. On Analysis, while one list has an unreadable object, `r` asks only for that one.

## Rationale
One rule for `r` on every tab: it never makes the screen worse.

## Alternatives
- Restart each Analysis list on its own: `r` could retry a denied list at the same time, for more code.
- A `Note` line above the Resources table: says more, takes a row at 80×24.

## Consequences
A report list that is denied while another one has an unreadable object is asked again only after that one is whole, or when the tab is opened again. A dropped connection still starts the Resources table over. The lists of an open describe or YAML view are not part of this. Extends 012; the sentence there that these two places start over no longer holds.
