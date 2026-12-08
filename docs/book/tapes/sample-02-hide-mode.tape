# Series demo 2 — hide mode and honest line numbers.
#
# u removes the unmatched lines. The gutter keeps the file's own line
# numbers, so a gap says lines were left out — and u again returns to the
# exact line and scroll the viewer had.
Output "/tmp/recon-samples/sample-02-hide-mode.gif"
Set Width 1400
Set Height 640
Source docs/book/tapes/lib/common.tape

#> recon --set triage · the saved set: ERROR in, the noise out
Type "recon --set triage logs/api-2026-10-15.log"
Sleep 300ms
Enter
Sleep 2s

#> t · the file view takes focus
Type "t"
Sleep 1s

#> u · hide mode: only the matches stay
Type "u"
Sleep 2s

#> G · the bottom · the gutter still shows real line numbers
Type "G"
Sleep 1.5s

#> k k · step up · a jump in the numbers is a gap of hidden lines
Type@1.2s "kk"
Sleep 2s

#> u · the file comes back, on the same line
Type "u"
Sleep 2s

#> j j j j · walk on · the numbers never moved
Type@1.2s "jjjj"
Sleep 1.5s

#> q · quit
Type "q"
Sleep 500ms
