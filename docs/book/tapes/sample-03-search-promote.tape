# Series demo 3 — a search is a motion, and p promotes it.
#
# / finds a pattern among the visible lines and moves the cursor to the
# first hit, like / in vim. No line changes. n steps between hits. When a
# search is the pattern you want to keep, p turns it into a numbered
# include filter — a filter set built by trying patterns, not retyping.
Output "/tmp/recon-samples/sample-03-search-promote.gif"
Set Width 1400
Set Height 640
Source docs/book/tapes/lib/common.tape

#> recon api-2026-10-15.log
Type "recon logs/api-2026-10-15.log"
Sleep 300ms
Enter
Sleep 1.5s

#> t · the file view takes focus · / searches the lines, not the names
Type "t"
Sleep 1s

#> /timed out · the cursor goes to the first hit · nothing changes
Type "/timed out"
Sleep 300ms
Enter
Sleep 1.5s

#> n · next hit · N · the one before
Type "n"
Sleep 800ms
Type "n"
Sleep 800ms
Type "N"
Sleep 800ms

#> p · promote: the search becomes filter 01
Type "p"
Sleep 1.5s

#> f · the filter pane: filter 01, in its own colour
Type "f"
Sleep 1.5s

#> u · hide mode · only the timeouts remain
Type "u"
Sleep 2s

#> q · quit
Type "q"
Sleep 500ms
