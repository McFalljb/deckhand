# Split panes' commands (panes_commands.odin, panes.odin): split, close, focus, move a tab, the
# dividers; a closed tab hands over within its pane, and a pane its last tab leaves closes. Most
# parts start from a session split in two: pane A (left) holds the pi tab and a shell and shows
# the shell, pane B holds an editor, a browser and an app, shows the browser and has the keyboard.
# Who may run them: tests/authority/matrix.golden. The room and ratios from the centre's size the
# window sent: tests/cmd/panes_room.cmd. What the window draws from them (the bell, keys, a
# Markdown preview): src/panes_test.odin.

# -- split_pane with a tab: it moves into the new pane, which gets the keyboard (created_id: the pane); left and up put the new pane first; refusals
fixture session id=10 title=two tabs=101:pi.idle,102,103:editor,104:browser,105:app panes=101,102*|103,104*,105
> {"type":"split_pane","pane":$pane(103),"direction":"down","tab_id":103}
> {"type":"split_pane","pane":$pane(101),"direction":"left","tab_id":102,"focus":false}
> {"type":"split_pane","pane":$pane(105),"direction":"up","tab_id":105}
> {"type":"split_pane","pane":999999,"direction":"right"}
> {"type":"split_pane","pane":$pane(102),"direction":"right","tab_id":102}
check panes

# -- Home splits, focuses, moves a tab back and evens its dividers like any session, for the user only (Atlas's boundary: not a control caller, nor Atlas's own, bound to Home's pi tab); unknown ids, another session's tab or pane are refused
fixture session id=30 title=home tabs=301:pi.idle,302 home=1
> {"type":"split_pane","pane":$pane(302),"direction":"right","tab_id":302}
as control
> {"type":"split_pane","pane":$pane(301),"direction":"down","tab_id":302}
> {"type":"close_pane","pane":$pane(302)}
> {"type":"focus_pane","pane":$pane(301)}
> {"type":"move_tab","tab_id":302,"pane":$pane(301)}
> {"type":"set_split","split":$split(301),"ratio":0.7}
> {"type":"equalize_panes","session":30}
as control:301
> {"type":"split_pane","pane":$pane(301),"direction":"down","tab_id":302}
as ui
> {"type":"focus_pane","pane":$pane(301)}
> {"type":"move_tab","tab_id":302,"pane":$pane(301)}
> {"type":"equalize_panes","session":30}
> {"type":"close_pane","pane":999999}
> {"type":"focus_pane","pane":999999}
> {"type":"move_tab","tab_id":999999,"pane":$pane(101)}
> {"type":"move_tab","tab_id":102,"pane":$pane(301)}
> {"type":"split_pane","pane":$pane(101),"direction":"right","tab_id":302}
> {"type":"set_split","split":999999,"ratio":0.5}
> {"type":"equalize_panes","session":999999}
check panes

# -- at most PANES_MAX (8)
fixture clear sessions
fixture session id=20 title=many tabs=201:pi.idle,202,203,204,205,206,207,208,209
> {"type":"split_pane","pane":$pane(201),"direction":"down","tab_id":202}
> {"type":"split_pane","pane":$pane(201),"direction":"down","tab_id":203}
> {"type":"split_pane","pane":$pane(201),"direction":"down","tab_id":204}
> {"type":"split_pane","pane":$pane(201),"direction":"down","tab_id":205}
> {"type":"split_pane","pane":$pane(201),"direction":"down","tab_id":206}
> {"type":"split_pane","pane":$pane(201),"direction":"down","tab_id":207}
> {"type":"split_pane","pane":$pane(201),"direction":"down","tab_id":208}
> {"type":"split_pane","pane":$pane(201),"direction":"right","tab_id":209}
check panes

# -- close_pane: its tabs join the neighbour's nearest pane, which shows the tab it showed and takes the keyboard (not the pane used before); the pi tab still first (nothing stops); the last pane stays
fixture clear sessions
fixture session id=40 title=two tabs=401:pi.idle,402,403:editor,404:browser,405:app panes=401,402*|403,404*,405
> {"type":"split_pane","pane":$pane(405),"direction":"down","tab_id":405}
> {"type":"focus_pane","pane":$pane(401)}
> {"type":"focus_pane","pane":$pane(405)}
> {"type":"close_pane","pane":$pane(405)}
> {"type":"focus_tab","tab_id":403}
> {"type":"close_pane","pane":$pane(403)}
> {"type":"close_pane","pane":$pane(401)}
check panes

# -- the last tab of a pane closes it; the keyboard goes to the pane used before it
fixture clear sessions
fixture session id=50 title=two tabs=501:pi.idle,502,503:editor,504:browser,505:app panes=501,502*|503,504*,505
> {"type":"split_pane","pane":$pane(502),"direction":"down","tab_id":502}
> {"type":"focus_pane","pane":$pane(503)}
> {"type":"focus_pane","pane":$pane(501)}
> {"type":"focus_pane","pane":$pane(502)}
> {"type":"close_tab","tab_id":502,"comments":"drop"}
check panes

# -- a closed tab hands over within its pane (its next, else the one before); focus_tab focuses its pane; a hidden tab closed changes nothing shown; a pane emptied while not focused goes, the focused one stays
fixture clear sessions
fixture session id=60 title=two tabs=601:pi.idle,602,603:browser,604:browser,605:app panes=601,602*|603,604*,605
> {"type":"close_tab","tab_id":604}
> {"type":"close_tab","tab_id":605}
> {"type":"focus_tab","tab_id":601}
> {"type":"close_tab","tab_id":602}
> {"type":"close_tab","tab_id":603}
check panes

# -- focus_pane: by id or direction (left, right, up, down, each taken and, at an edge, refused; next and prev wrap); the pane's tab gets the keyboard
fixture clear sessions
fixture session id=70 title=two tabs=701:pi.idle,702,703:editor,704:browser,705:app panes=701,702*|703,704*,705
set current_session 70
> {"type":"focus_pane","direction":"left"}
> {"type":"focus_pane","direction":"left"}
> {"type":"focus_pane","direction":"up"}
> {"type":"focus_pane","direction":"right"}
> {"type":"focus_pane","direction":"left"}
> {"type":"focus_pane","direction":"next"}
> {"type":"focus_pane","direction":"next"}
> {"type":"focus_pane","direction":"prev"}
> {"type":"focus_pane","direction":"sideways"}
> {"type":"focus_pane","pane":$pane(701),"direction":"left"}
> {"type":"focus_pane","pane":$pane(701)}
> {"type":"split_pane","pane":$pane(705),"direction":"down","tab_id":705}
> {"type":"focus_pane","direction":"up"}
> {"type":"focus_pane","direction":"down"}

# -- move_tab: into another pane at an index or the end, or a reorder within its pane; the pi tab moves but stays first; nothing lands before it; the keyboard follows the focused tab; a pane it leaves empty closes
fixture clear sessions
fixture session id=80 title=two tabs=801:pi.idle,802,803:editor,804:browser,805:app panes=801,802*|803,804*,805
> {"type":"move_tab","tab_id":804,"pane":$pane(801),"index":0}
> {"type":"move_tab","tab_id":801,"pane":$pane(803)}
> {"type":"move_tab","tab_id":804,"pane":$pane(802)}
> {"type":"move_tab","tab_id":804,"pane":$pane(803)}
> {"type":"move_tab","tab_id":802,"pane":$pane(803)}
check panes

# -- set_split clamps to RATIO_MIN (bad ratios refused); equalize_panes gives equal panes equal room along each direction, a split across counting as one
fixture clear sessions
fixture session id=90 title=two tabs=901:pi.idle,902,903:editor,904:browser,905:app panes=901,902*|903,904*,905
set current_session 90
> {"type":"set_split","split":$split(901),"ratio":0.7}
> {"type":"set_split","split":$split(901),"ratio":0.999}
> {"type":"set_split","split":$split(901),"ratio":1.5}
> {"type":"set_split","split":$split(901),"ratio":-1}
> {"type":"split_pane","pane":$pane(905),"direction":"right","tab_id":905}
> {"type":"equalize_panes"}
> {"type":"split_pane","pane":$pane(902),"direction":"down","tab_id":902}
> {"type":"equalize_panes"}
check panes
