`brain-hours` holds the client directory (clients, their domains and contacts, projects and the signs that tell their work apart) and, from the hours plan on, the spans of time placed on a client: names, signs and times, never screen text, a title, a URL or an app name from the capture (a `url` or `app` sign names a site or an app because the person or their agent chose it as a sign).
The rules are tried in order, and the first that decides places a piece: a line quoting the person, the repository typed into, its branch, the page's address, the window title's words, and last the app, which never places a terminal or an editor, so their time is placed only by the rules before it.
It is not a cache.
A client's name is one line.
Hours are off until the person's yes in a window.
It is the `hours` namespace of `brain.db`, which a release before `brain.db` never opens.
The 0.8.0 release does not know `[hours]` in `config.toml` and writes the config back without it when it saves one (a recorded run of that release over a scratch home, 7 December 2026), so a process of that release still running after an update can take the capture's name out (and a `[rerank] backend = "cpu"`, which only turns Core ML back on); while hours are on, a pass then counts nothing and says no capture's file is named, a gap like any other, until the file is named again or hours are turned off.
A gap is shown only while hours are on.
Until brain's own capture runs, the bridge (`hours_bridge` in `brain`) fills spans from a capture already on the computer: once an hour while hours are on, the daemon opens the file `[hours] old_capture` names to read only, takes its closed segments and the kind of each app, places them by the rules, and writes only spans.
A pass runs on its own thread, beside the daemon's loop.
A pass is one transaction, and a file it cannot read, or a pass that fails after reading it, is a gap, never a zero.
The store counts each change to what places hours (a client, a domain, a project, a sign), and while that count differs from the one the last pass placed by, the next pass reads from the oldest segment again, as it does when the kind of an app changes, in the capture or in the config's `[hours] terminals`, unless it is other before and after (an app with no row reads as other): it rewrites what the rules placed in weeks still open, and leaves reviewed weeks and what the person, a model or an import placed.
A reading that has less to go by than the one that placed a span (a rule further down the order, or none) leaves the span, since what placed it may be gone, unless its client was removed or is no longer worked for, or the app rule placed it and the app is now a terminal or an editor (time placed by what was typed is kept through a change of kind, since the typing may be gone).
Removing a client unplaces what the rules placed on it in weeks still open, so one added back keeps nothing: that is how a domain or a sign added in error is taken back.
A week is kept by its Monday's date, so it is the same week in another time zone.
`brain hours` and the `hours` tool read a week from `brain.db` alone: minutes per client per day, the stretches nothing placed with the kind of app, and how much of what the machine placed the person moved.
A move is a span of the person's own, and a reviewed week opens again only on their yes in a window that names it; no span is laid over a reviewed week, whichever weeks its ends are in.
A decision line is a sentence of at most 1,000 bytes.
The daily copies of `brain.db` hold hours too.
Removing a client deletes it from every target of a scrub (`processes/databases.md`; one already off the list is taken out of any that still holds it, so a removal a copy failed finishes when run again), and turning hours off writes off into each, after the record commits, so a copy brought back undoes neither.
