# The bell (notify.odin): which status changes make entries, coalescing and bursts, focus marks
# read, OS notifications and sounds per group, the settings and how they are saved, who reads the
# list. The bell's clock is 2020-01-01 (`fixture bell_clock`), moved on by `set later`.

# -- status changes: the session on screen makes none; a background one finished, then waiting, an
# error, a question; unknown and idle again make none; the current session counts when the window
# is behind; pi exiting
fixture bell_clock
fixture window
show snapshot settings.bell.os settings.bell.macos.waiting
fixture session id=10 title=alpha tabs=101:pi.idle
fixture session id=20 title=beta tabs=201:pi.idle
set current_session 10
as panel:101
> {"type":"pi.status","tab_id":101,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":101,"agent":"idle","waiting":false}
as panel:201
> {"type":"pi.status","tab_id":201,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":201,"agent":"idle","waiting":false}
set later 11s
> {"type":"pi.status","tab_id":201,"agent":"idle","waiting":true}
set later 11s
> {"type":"pi.status","tab_id":201,"agent":"error","waiting":false}
set later 11s
> {"type":"pi.status","tab_id":201,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":201,"agent":"idle","waiting":false,"question":true}
> {"type":"pi.status","tab_id":201,"agent":"idle","waiting":false}
as internal
> {"type":"pi.status","tab_id":201,"agent":"unknown","waiting":false}
set window behind
set later 11s
as panel:101
> {"type":"pi.status","tab_id":101,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":101,"agent":"idle","waiting":false}
set window front
set later 11s
set exited 201
show snapshot notifications.unread

# -- the list: newest first, 20 by default, a limit, at most all; control sees no job summary and
# no run folder (and sees notifications_clear as user_control; scripts and tabs do not), the user sees the summary; marking and clearing;
# notify_post is Deckhand's (and a mod's): the user, control, a script and a pi tab are refused
set job j1 needs_you title=Nightly summary="secret-ish detail" run_dir=/tmp/run
as control
> {"type":"notifications_list","limit":2}
> {"type":"describe","command":"notifications_clear"}
each script panel:101 > {"type":"describe","command":"notifications_clear"}
as ui
> {"type":"notifications_list","limit":1}
> {"type":"notifications_list"}
> {"type":"notifications_list","limit":100000}
> {"type":"notifications_mark_read","id":999999}
> {"type":"notifications_mark_read"}
> {"type":"notifications_clear"}
each control script panel:101 > {"type":"set_focus","widget":"notifications"}
each ui control script panel:101 > {"type":"notify_post","title":"x"}

# -- coalescing: within 10 s one entry per session, the latest wins, one OS notification; the same
# kind again within 10 s of the entry it replaces raises none (though 12 s after the first); past it
# a new one; another session's does not coalesce with it
fixture clear sessions
fixture session id=30 title=gamma tabs=301:pi.idle
fixture session id=40 title=delta tabs=401:pi.idle
set current_session 30
set window behind
set later 11s
as panel:401
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"error","waiting":false}
set later 2s
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"error","waiting":false}
set later 2s
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"idle","waiting":true}
set later 8s
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"idle","waiting":true}
set later 11s
> {"type":"pi.status","tab_id":401,"agent":"error","waiting":false}
as ui
> {"type":"focus_session","session":40}
as panel:301
> {"type":"pi.status","tab_id":301,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":301,"agent":"error","waiting":false}

# -- one OS notification per session per 10 s whatever the kind; a burst of 3 or more needing the
# user within a few seconds becomes one summary; after it one at a time again
set later 11s
as panel:401
> {"type":"pi.status","tab_id":401,"agent":"idle","waiting":true}
set later 2s
> {"type":"pi.status","tab_id":401,"agent":"error","waiting":false}
set later 11s
fixture session id=51 title=b1 tabs=511:pi.idle
fixture session id=52 title=b2 tabs=521:pi.idle
fixture session id=53 title=b3 tabs=531:pi.idle
fixture session id=54 title=b4 tabs=541:pi.idle
fixture session id=55 title=after tabs=551:pi.idle
as panel:511
> {"type":"pi.status","tab_id":511,"agent":"idle","waiting":true}
set later 500ms
as panel:521
> {"type":"pi.status","tab_id":521,"agent":"idle","waiting":true}
set later 500ms
as panel:531
> {"type":"pi.status","tab_id":531,"agent":"idle","waiting":true}
set later 500ms
as panel:541
> {"type":"pi.status","tab_id":541,"agent":"idle","waiting":true}
set later 11s
as panel:551
> {"type":"pi.status","tab_id":551,"agent":"error","waiting":false}

# -- a bridge that reconnects reports its state again: not a change
set later 11s
as internal
> {"type":"pi.status","tab_id":401,"agent":"unknown","waiting":false}
as panel:401
> {"type":"pi.status","tab_id":401,"agent":"error","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"idle","waiting":true}
set later 11s
> {"type":"pi.status","tab_id":401,"agent":"idle","waiting":true}

# -- focus marks read: not while the window is behind; the window coming to the front marks the
# session on screen; focusing a session or its pi tab while in front; one entry (the job's), then all
as ui
> {"type":"notifications_clear"}
> {"type":"focus_session","session":30}
set later 11s
as panel:401
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"idle","waiting":false}
set job j2 needs_you title=Backup
as ui
> {"type":"focus_session","session":40}
show seen 40
set window front
show seen 40
show seen 0
as internal
> {"type":"notifications_mark_read","session":40}
show seen 40
as ui
> {"type":"focus_session","session":30}
set later 11s
as panel:401
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"error","waiting":false}
as ui
> {"type":"focus_tab","tab_id":401}
> {"type":"notifications_list","limit":2}
> {"type":"notifications_mark_read","id":$last(notifications[1].id)}
set later 11s
as panel:301
> {"type":"pi.status","tab_id":301,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":301,"agent":"error","waiting":false}
as ui
> {"type":"notifications_mark_read","all":true}

# -- on screen means its pi tab: a shell tab of the current session shows, so nothing is read; the
# shell exiting makes no entry
fixture session id=60 title=shelly tabs=601:pi.idle,602
set current_session 60
as ui
> {"type":"focus_tab","tab_id":602}
as panel:601
> {"type":"pi.status","tab_id":601,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":601,"agent":"idle","waiting":false}
as ui
> {"type":"focus_session","session":60}
show seen 60
set exited 602
> {"type":"focus_tab","tab_id":601}

# -- a session closed and opened again (the same pi session): its old entries are read with it
set later 11s
as panel:401
> {"type":"pi.status","tab_id":401,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":401,"agent":"idle","waiting":false}
as ui
> {"type":"close_session","session":40}
fixture session id=41 title=delta tabs=411:pi.idle
set session:41.pi_session_id s40
> {"type":"focus_session","session":41}

# -- a session without a pi session id marks only its own entries (not a job's, which has none)
fixture session id=96 title=nopi tabs=961:pi.idle
set session:96.pi_session_id ""
set later 11s
as panel:961
> {"type":"pi.status","tab_id":961,"agent":"error","waiting":false}
set job j3 needs_you title=Other
as internal
> {"type":"notifications_mark_read","session":96}
as ui

# -- quitting: pi processes ending make no entries and no OS notifications
set window behind
set quitting on
set exited 411
set exited 601
set quitting off

# -- one asked to show while Deckhand is in front (needs you: always) goes to the front banner
fixture notify_front
fixture session id=45 title=epsilon tabs=451:pi.idle
set window front
> {"type":"set_notifications","macos":{"waiting":"always"}}
set later 11s
as panel:451
> {"type":"pi.status","tab_id":451,"agent":"idle","waiting":true}
as ui
> {"type":"set_notifications","macos":{"waiting":"default"}}

# -- where each kind goes: the defaults (behind: macOS for needs you, errors, exits, jobs that need
# you or failed; Tink for needs you; in front the bell only); then each choice
fixture notify_meta
show channels
> {"type":"set_notifications","macos":{"errors":"always","finished":"never","waiting":"never","jobs":"always"},"sound":{"errors":"basso","finished":"glass","waiting":"none","jobs":"pop"}}
show channels
> {"type":"set_notifications","errors":false}
show channels
> {"type":"set_notifications","macos":{"errors":"default","finished":"default","waiting":"default","jobs":"default"},"sound":{"errors":"default","finished":"default","waiting":"default","jobs":"default"},"errors":true}
> {"type":"set_notifications","os":false}
show channels
> {"type":"set_notifications","macos":{"errors":"background"}}
show channels
> {"type":"set_notifications","os":true}
> {"type":"set_notifications","sound":{"waiting":"Submarine"}}
> {"type":"set_notifications","macos":{"nope":"never"}}
> {"type":"set_notifications","macos":"never"}

# -- OS notifications and sounds: behind only by default, paced, never two sounds within a second
# (a second apart: both);
# a group off is not collected but still notifies and plays as its row says
fixture session id=70 title=eta tabs=701:pi.idle
fixture session id=80 title=theta tabs=801:pi.idle
set current_session 70
set window front
set later 11s
as panel:801
> {"type":"pi.status","tab_id":801,"agent":"idle","waiting":true}
set window behind
set later 11s
> {"type":"pi.status","tab_id":801,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":801,"agent":"idle","waiting":true}
set later 11s
> {"type":"pi.status","tab_id":801,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":801,"agent":"idle","waiting":false}
set later 11s
> {"type":"pi.status","tab_id":801,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":801,"agent":"idle","waiting":true}
set later 500ms
as panel:701
> {"type":"pi.status","tab_id":701,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":701,"agent":"idle","waiting":true}
as ui
> {"type":"set_notifications","macos":{"waiting":"never"}}
set later 11s
as panel:801
> {"type":"pi.status","tab_id":801,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":801,"agent":"idle","waiting":true}
as ui
> {"type":"set_notifications","macos":{"waiting":"always"}}
set window front
> {"type":"focus_session","session":70}
set later 11s
as panel:801
> {"type":"pi.status","tab_id":801,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":801,"agent":"idle","waiting":true}
set window behind
set later 11s
set remote waiting title=t
set later 1s
set remote waiting title=u
as ui
> {"type":"set_notifications","sound":{"waiting":"none","errors":"basso"},"macos":{"waiting":"default"},"errors":false}
set later 11s
as panel:801
> {"type":"pi.status","tab_id":801,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":801,"agent":"idle","waiting":true}
set later 11s
> {"type":"pi.status","tab_id":801,"agent":"error","waiting":false}

# -- what Deckhand could not do for the user is said with Errors off; a session's error is not;
# Errors' macOS never: the bell entry only
set later 11s
set failed "Send to Atlas" "Atlas waits for you: copied to the clipboard"
set exited 801
as ui
> {"type":"set_notifications","macos":{"errors":"never"}}
set later 11s
set failed "Send to Atlas" "pi took too long: copied to the clipboard"
> {"type":"set_notifications","macos":{"errors":"default"},"errors":true}

# -- a burst's summary says what it holds; a job's notification names the job
set later 11s
> {"type":"set_notifications","macos":{"finished":"background"}}
set remote finished title=s0
set remote finished title=s1
set remote finished title=s2
set later 6s
set remote finished title=a
set remote waiting title=b
set remote waiting title=c
set later 11s
set job nightly-audit needs_you title=Nightly summary="check deps"

# -- a job's run that failed is its own kind (macOS by default), one that finished too (the bell
# only); with Jobs off a failed one makes no entry but still notifies, as its row says
set later 11s
set job f1 failed title=Deploy
set later 11s
set job f2 finished title=Report
> {"type":"set_notifications","jobs":false}
set later 11s
set job f3 failed title=Quiet
> {"type":"set_notifications","jobs":true}

# -- a session's finished run is its own kind on the banner (its buttons, its grouping): behind
# with Finished set to notify, and in front with always
fixture session id=47 title=zeta tabs=471:pi.working
set later 11s
as panel:471
> {"type":"pi.status","tab_id":471,"agent":"idle","waiting":false}
as ui
> {"type":"set_notifications","macos":{"finished":"always"}}
set window front
set later 11s
as panel:471
> {"type":"pi.status","tab_id":471,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":471,"agent":"idle","waiting":false}
as ui
> {"type":"set_notifications","macos":{"finished":"background"}}
set window behind

# -- a waiting entry's notification names a sole open action item that takes text (its rev), not a
# choice without text, not one of two
fixture session id=90 title=iota tabs=901:pi.idle
as panel:901
> {"type":"action_items.set","tab_id":901,"items":[{"id":"ai-open","rev":1,"title":"Deploy to prod?","mode":"open","allow_free_text":true}]}
set later 11s
> {"type":"pi.status","tab_id":901,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":901,"agent":"idle","waiting":false}
> {"type":"action_items.set","tab_id":901,"items":[{"id":"ai-strict","rev":1,"title":"Pick one","mode":"single","options":[{"label":"A"},{"label":"B"}]}]}
set later 11s
> {"type":"pi.status","tab_id":901,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":901,"agent":"idle","waiting":false}
> {"type":"action_items.set","tab_id":901,"items":[{"id":"ai-done","rev":1,"title":"Done","mode":"open","allow_free_text":true,"status":"answered_pending","answer_text":"x"},{"id":"ai-single-ft","rev":2,"title":"Pick or explain","mode":"single","options":[{"label":"A"}],"allow_free_text":true}]}
set later 11s
> {"type":"pi.status","tab_id":901,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":901,"agent":"idle","waiting":false}
> {"type":"action_items.set","tab_id":901,"items":[{"id":"ai-a","rev":1,"title":"Q1","mode":"open","allow_free_text":true},{"id":"ai-b","rev":1,"title":"Q2","mode":"open","allow_free_text":true}]}
set later 11s
> {"type":"pi.status","tab_id":901,"agent":"working","waiting":false}
> {"type":"pi.status","tab_id":901,"agent":"idle","waiting":false}

# -- saved: only what differs from the defaults, the old switch beside the groups for an older
# build; read back; an old file's switch off is every group never, its kinds off stay quiet; the
# defaults again save no bell
fixture home
fixture workspace
as ui
> {"type":"set_notifications","finished":false,"jobs":false,"os":false}
show snapshot settings.bell.finished settings.bell.jobs settings.bell.os settings.bell.macos.finished settings.bell.macos.waiting settings.bell.sound.errors settings.bell.sound.waiting
set fresh_settings
set restore
show channels
> {"type":"set_notifications","macos":{"finished":"always","waiting":"background"},"sound":{"errors":"basso","waiting":"glass"}}
show snapshot settings.bell.finished settings.bell.jobs settings.bell.os settings.bell.macos.finished settings.bell.macos.waiting settings.bell.sound.errors settings.bell.sound.waiting
set fresh_settings
set restore
show channels
fixture file workspace.json "{\"v\":1,\"settings\":{\"bell\":{\"os\":false,\"jobs\":false}}}"
set fresh_settings
set restore
show channels
fixture file workspace.json "{\"v\":1,\"settings\":{\"bell\":{\"waiting\":false}}}"
set fresh_settings
set restore
show channels
fixture file workspace.json "{\"v\":1,\"settings\":{\"bell\":{\"os\":true}}}"
set fresh_settings
set restore
show channels
> {"type":"set_notifications","dock":false}
> {"type":"set_notifications","dock":true}
