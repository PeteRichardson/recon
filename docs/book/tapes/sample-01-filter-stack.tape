# Series demo 1 — the filter stack.
#
# The stack is the reason recon exists: include, include, exclude, each on
# its own row, each toggled alone. The demo ends with ! bringing the whole
# file back without losing the work.
Output "/tmp/recon-samples/sample-01-filter-stack.gif"
Set Width 1400
Set Height 640
Source docs/book/tapes/lib/common.tape

#> recon api-2026-10-15.log · a log with one problem in it
Type "recon logs/api-2026-10-15.log"
Sleep 300ms
Enter
Sleep 1.5s

#> f x · exclude the health checks
Type "fx"
Sleep 300ms
Type "/healthz"
Sleep 300ms
Enter
Sleep 1s

#> f x · exclude the DEBUG lines
Type "fx"
Sleep 300ms
Type "DEBUG"
Sleep 300ms
Enter
Sleep 1s

#> f i · include ERROR · the rest dims
Type "fi"
Sleep 300ms
Type "ERROR"
Sleep 300ms
Enter
Sleep 1.5s

#> f i · include WARN · a second colour
Type "fi"
Sleep 300ms
Type "WARN"
Sleep 300ms
Enter
Sleep 1.5s

#> f · show the filter pane: every filter is a row
Type "f"
Sleep 1s

#> Enter on a row · that filter off, and on again
Type@1.2s "j"
Sleep 600ms
Enter
Sleep 1.5s
Type@1.2s "k"
Sleep 600ms
Enter
Sleep 1.5s

#> ! · off, all at once — and ! again puts them back
Type "!"
Sleep 1.5s
Type "!"
Sleep 1.5s

#> q · quit
Type "q"
Sleep 500ms
