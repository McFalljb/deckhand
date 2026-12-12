# The tab host (tabhost_route.odin): the commands a window hosts (browser, app, editor and Markdown
# tabs, a terminal's link) go to it as tab_host.call; records change in the core from its answer;
# no window, or a hub's, answers at once; a late answer ends the request, a missing one times out;
# the tab host's own caller sends its reports and nothing else.

# -- no window: every hosted command answers no_window at once (never pending); nothing changes
fixture home
fixture file new.txt "x\n"
fixture file new.md "# x\n"
fixture file other.txt "y\n"
fixture session id=10 title=alpha tabs=101:pi.idle
fixture tab 102 session=10 kind=browser url=https://a.example/
fixture tab 103 session=10 kind=app
fixture tab 104 session=10 kind=editor path=/tmp/x.txt
fixture tab 105 session=10 kind=markdown path=/tmp/x.md
fixture session id=20 title=beta tabs=201:pi.idle
fixture tab 202 session=20 kind=browser url=https://b.example/
set current_session 10
as ui
> {"type":"browser_open","session":10,"url":"https://x.example/"}
> {"type":"browser_navigate","tab_id":102,"url":"https://y.example/"}
> {"type":"browser_reload","tab_id":102}
> {"type":"browser_stop","tab_id":102}
> {"type":"browser_zoom","tab_id":102,"step":"in"}
> {"type":"browser_find","tab_id":102,"text":"x"}
> {"type":"browser_tabs","session":10}
> {"type":"browser_read","tab_id":102}
> {"type":"browser_screenshot","tab_id":102}
> {"type":"browser_wait","tab_id":102,"for":"load"}
> {"type":"browser_console","tab_id":102}
> {"type":"browser_click","tab_id":102,"selector":"#b"}
> {"type":"browser_type","tab_id":102,"text":"hi"}
> {"type":"browser_agent_stop","tab_id":102}
> {"type":"new_app_tab","session":10,"argv":["/bin/true"]}
> {"type":"app_restart","tab_id":103}
> {"type":"app_input","tab_id":103,"events":[{"event":"x"}]}
> {"type":"app_call","tab_id":103,"method":"tab.describe"}
> {"type":"app_screenshot","tab_id":103}
> {"type":"app_inspect","tab_id":103,"on":true}
> {"type":"open_file","path":"$HOME/new.txt","session":10}
> {"type":"editor_state","tab_id":104}
> {"type":"save_file","tab_id":104}
> {"type":"goto","tab_id":104,"line":1}
> {"type":"set_wrap","tab_id":104,"on":true}
> {"type":"markdown_open","path":"$HOME/new.md","session":10}
> {"type":"markdown_view","tab_id":105,"source":true}
> {"type":"markdown_scroll","tab_id":105,"line":2}
> {"type":"terminal_link","tab_id":101,"url":"https://z.example/"}
show host

# what the core keeps itself works without a window: an app's record (its process started, as the
# window reports it), its events, keeping a tab
set as_host {"app_update":{"tab_id":103,"status":"running"}}
as script
> {"type":"app_events","tab_id":103,"topic":"log"}
> {"type":"keep_tab","tab_id":104}

# -- a hub's window (this core's sessions viewed from another machine) hosts none of them: a
# browser command answers browser_not_here, the rest no_window; nothing goes to it, no call and no
# view of a tab (its path, its address)
fixture window
set window hub
as ui
> {"type":"browser_open","session":10,"url":"https://x.example/"}
> {"type":"browser_navigate","tab_id":102,"url":"https://y.example/"}
> {"type":"browser_reload","tab_id":102}
> {"type":"browser_stop","tab_id":102}
> {"type":"browser_zoom","tab_id":102,"step":"in"}
> {"type":"browser_find","tab_id":102,"text":"x"}
> {"type":"browser_tabs","session":10}
> {"type":"browser_read","tab_id":102}
> {"type":"browser_screenshot","tab_id":102}
> {"type":"browser_wait","tab_id":102,"for":"load"}
> {"type":"browser_console","tab_id":102}
> {"type":"browser_click","tab_id":102,"selector":"#b"}
> {"type":"browser_type","tab_id":102,"text":"hi"}
> {"type":"browser_agent_stop","tab_id":102}
> {"type":"new_app_tab","session":10,"argv":["/bin/true"]}
> {"type":"app_restart","tab_id":103}
> {"type":"app_input","tab_id":103,"events":[{"event":"x"}]}
> {"type":"app_call","tab_id":103,"method":"tab.describe"}
> {"type":"app_screenshot","tab_id":103}
> {"type":"app_inspect","tab_id":103,"on":true}
> {"type":"open_file","path":"$HOME/new.txt","session":10}
> {"type":"editor_state","tab_id":104}
> {"type":"save_file","tab_id":104}
> {"type":"goto","tab_id":104,"line":1}
> {"type":"set_wrap","tab_id":104,"on":true}
> {"type":"markdown_open","path":"$HOME/new.md","session":10}
> {"type":"markdown_view","tab_id":105,"source":true}
> {"type":"markdown_scroll","tab_id":105,"line":2}
> {"type":"terminal_link","tab_id":101,"url":"https://z.example/"}
show host
set views 102
set views 104

# -- a paired browser's link (the web client) hosts none of them either: a browser command answers
# browser_not_here, the rest no_window; nothing goes to it
set window web
> {"type":"browser_open","session":10,"url":"https://x.example/"}
> {"type":"browser_reload","tab_id":102}
> {"type":"app_restart","tab_id":103}
> {"type":"open_file","path":"$HOME/new.txt","session":10}
show host

# -- this Mac's window: each one goes to it as one call, and its answer comes back
set window here
> {"type":"browser_open","session":10,"url":"https://x.example/"}
> {"type":"browser_navigate","tab_id":102,"url":"https://y.example/"}
> {"type":"browser_reload","tab_id":102}
> {"type":"browser_stop","tab_id":102}
> {"type":"browser_zoom","tab_id":102,"step":"in"}
> {"type":"browser_find","tab_id":102,"text":"x"}
> {"type":"browser_tabs","session":10}
> {"type":"browser_read","tab_id":102}
> {"type":"browser_screenshot","tab_id":102}
> {"type":"browser_wait","tab_id":102,"for":"load"}
> {"type":"browser_console","tab_id":102}
> {"type":"browser_click","tab_id":102,"selector":"#b"}
> {"type":"browser_type","tab_id":102,"text":"hi"}
> {"type":"browser_agent_stop","tab_id":102}
> {"type":"new_app_tab","session":10,"argv":["/bin/true"]}
> {"type":"app_restart","tab_id":103}
> {"type":"app_input","tab_id":103,"events":[{"event":"x"}]}
> {"type":"app_call","tab_id":103,"method":"tab.describe"}
> {"type":"app_screenshot","tab_id":103}
> {"type":"app_inspect","tab_id":103,"on":true}
> {"type":"open_file","path":"$HOME/new.txt","session":10}
> {"type":"editor_state","tab_id":104}
> {"type":"save_file","tab_id":104}
> {"type":"goto","tab_id":104,"line":1}
> {"type":"set_wrap","tab_id":104,"on":true}
> {"type":"markdown_open","path":"$HOME/new.md","session":10}
> {"type":"markdown_view","tab_id":105,"source":true}
> {"type":"markdown_scroll","tab_id":105,"line":2}
> {"type":"terminal_link","tab_id":101,"url":"https://z.example/"}
show host

# -- records follow the answer: an agent's new tab in its own session, under the id the core gave
# it, its address without the user name and password, the user's screen unmoved; refused: no
# record, the URL kept; the core's checks come before any call
set current_session 20
as panel:101
> {"type":"browser_open","url":"https://user:pw@x.example/p"}
set host refuse
> {"type":"browser_open","url":"https://x.example/q"}
> {"type":"browser_navigate","tab_id":102,"url":"https://moved.example/"}
set host ok
> {"type":"browser_navigate","tab_id":102,"url":"https://moved.example/"}
> {"type":"browser_read","tab_id":202}
> {"type":"browser_navigate","tab_id":102,"url":"file:///etc/passwd"}
as ui
> {"type":"new_app_tab","session":10,"argv":["/bin/true"],"title":"t"}

# -- late answers (the window does not answer at once): pending, then finished with the record;
# never answered: timeout at the deadline; answered pending: the window's finished ends it, one
# for a request nobody waits for is dropped; the window going ends what it had with no_window
set host silent
as script
> {"type":"browser_open","session":10,"url":"https://late.example/"}
set answer
> {"type":"browser_reload","tab_id":102}
set host_clock tick
set host_clock expire
show host
set host pending
> {"type":"browser_read","tab_id":102}
show host
set done 999 data={"text":"stolen"}
set done last private data={"text":"hi"}
> {"type":"browser_read","tab_id":102}
set window detach
> {"type":"browser_read","tab_id":102}
fixture window

# -- the window's own wait (an upload's bar) is the core's backstop too; ended while its call ran:
# one finished, never a timeout after it; ended before the core read the call's answer: once, a
# read's text private; a late console or network answer private; a late answer that is pending
# waits on; answers to calls nobody runs not kept; a link that refuses the call: no_window at once
set host pending wait=180s
> {"type":"browser_click","tab_id":102,"selector":"#b"}
set host_clock 90s
set host_clock tick
set done last
set host pending
> {"type":"browser_click","tab_id":102,"selector":"#b"}
set host_clock 90s
set host_clock tick
set host pending end_first
> {"type":"browser_read","tab_id":102}
show host
# known gap: the core adds no privacy of its own on this branch; only the window's flag protects
# it (PR body, Found, not changed)
set host pending end_first public
> {"type":"browser_read","tab_id":102}
show host
set host_clock expire
set host silent
> {"type":"browser_read","tab_id":102}
set done last data={"text":"hi"}
set answer pending
set host_clock expire
show host
> {"type":"browser_console","tab_id":102}
set answer private data={"lines":["secret"]}
> {"type":"browser_network","tab_id":102}
set answer data={"requests":["secret"]}
set host silent
> {"type":"browser_read","tab_id":102}
set answer pending
show host
set done last data={"text":"later"}
set answer_id h99999 data={"x":1}
set answer
show host
set host ok
set window close
> {"type":"browser_reload","tab_id":102}
show host
set window detach
fixture window

# -- the tab host's caller (a page's or an app's reports) sends nothing else: a parked
# confirmation stays parked, its policy is fixed; a popup opens in its opener's session (beta's
# page, alpha on screen), never from a tab that is not a browser's; over the link a report runs,
# anything else is refused before it runs, and the window cannot even send one
set current_session 10
as ui
> {"type":"set_close_confirm","tab_kind":"browser","rule":"always"}
as control
> {"type":"close_tab","tab_id":102}
set as_host {"close_tab":{"tab_id":102,"confirm":"$token"}}
as ui
> {"type":"set_confirm_policy","caller":"tab_host","class":"tab_close","mode":"auto"}
set as_host {"browser_popup_open":{"opener":202,"url":"https://pop.example/"}}
set as_host {"browser_popup_open":{"opener":101,"url":"https://pop.example/"}}
set window send {"v":1,"type":"tab_host.event","id":"e1","now":true,"command":{"set_theme":{"name":"warm"}}}
set report {"browser_update":{"tab_id":102,"what":["title"],"title":"From the page"}}
set report {"close_tab":{"tab_id":102}}

# -- links are checked in the core whatever the window answers: a Markdown link leaves Deckhand
# only as http, https or mailto; a web page's popup never to a file: address, a file: page's may
set host ok data={"follow":"external"}
> {"type":"markdown_link","tab_id":105,"url":"file:///etc/passwd"}
> {"type":"markdown_link","tab_id":105,"url":"javascript:alert(1)"}
> {"type":"markdown_link","tab_id":105,"url":"x-app://do"}
> {"type":"markdown_link","tab_id":105,"url":"/etc/hosts"}
> {"type":"markdown_link","tab_id":105,"url":"https://ok.example/"}
> {"type":"markdown_link","tab_id":105,"url":"mailto:a@example.invalid"}
set host ok
set as_host {"browser_popup_open":{"opener":202,"url":"file:///etc/passwd"}}
set as_host {"browser_popup_open":{"opener":202,"url":"https://pop.example/"}}
fixture tab 106 session=10 kind=browser url=file:///tmp/a.html
set as_host {"browser_popup_open":{"opener":106,"url":"file:///tmp/b.html"}}

# -- open_file in the background (the window's Settings page over alpha: no current session,
# alpha shown before): the new tab in alpha's focused pane, shown there, the screen unmoved; an
# open tab to the front there, still behind; without background the session focused
> {"type":"focus_tab","tab_id":101}
set current_session 0
set shown_before 10
> {"type":"open_file","path":"$HOME/other.txt","session":10,"background":true}
> {"type":"focus_tab","tab_id":101}
set current_session 0
set shown_before 10
> {"type":"open_file","path":"$HOME/other.txt","session":10,"background":true}
> {"type":"open_file","path":"$HOME/other.txt","session":10}

# -- the core's checks inside the commands: a pi tab opens browser tabs in its own session only,
# and drives only browser tabs; a control caller names the session
as panel:101
> {"type":"browser_open","session":20,"url":"https://x.example/"}
> {"type":"browser_navigate","tab_id":103,"url":"https://x.example/"}
> {"type":"browser_navigate","tab_id":202,"url":"https://x.example/"}
as control
> {"type":"browser_open","url":"https://x.example/"}
> {"type":"browser_open","session":20,"url":"https://x.example/"}

# -- Home (Atlas's session): a caller outside it opens and drives nothing there; its own pi tab and
# the user may
fixture session id=30 title=atlas tabs=301:pi.idle
set session:30.home true
set home 30
fixture tab 302 session=30 kind=browser url=https://h.example/
as control
> {"type":"browser_open","session":30,"url":"https://x.example/"}
> {"type":"browser_reload","tab_id":302}
as panel:101
> {"type":"browser_reload","tab_id":302}
as panel:301
> {"type":"browser_open","url":"https://x.example/"}
> {"type":"browser_reload","tab_id":302}
as ui
> {"type":"browser_open","session":30,"url":"https://x.example/"}

# -- the browser bar's commands: back and forward only with history, the popup bar only with a
# blocked popup (opened in the opener's session, or just closed), the rest go to the window
set as_host {"browser_update":{"tab_id":102,"what":["nav"],"can_back":false,"can_forward":false}}
> {"type":"browser_back","tab_id":102}
> {"type":"browser_forward","tab_id":102}
> {"type":"browser_popup","tab_id":102,"open":true}
set as_host {"browser_update":{"tab_id":102,"what":["nav","blocked"],"can_back":true,"can_forward":true,"blocked":"https://pop.example/"}}
> {"type":"browser_back","tab_id":102}
> {"type":"browser_forward","tab_id":102}
> {"type":"browser_popup","tab_id":102,"open":true}
set as_host {"browser_update":{"tab_id":102,"what":["blocked"],"blocked":"https://pop2.example/"}}
> {"type":"browser_popup","tab_id":102,"open":false}
> {"type":"browser_comments","session":10}
> {"type":"browser_download","download_id":7,"op":"reveal"}
> {"type":"browser_upload_answer","tab_id":102,"allow":true}
> {"type":"browser_find_close","tab_id":102}
> {"type":"browser_dialog","tab_id":102,"ok":true}
> {"type":"browser_permission","tab_id":102,"allow":false}
> {"type":"browser_edit","tab_id":102,"op":"copy"}
> {"type":"browser_devtools","tab_id":102}
> {"type":"browser_external","tab_id":102}
> {"type":"browser_upload_answer","tab_id":103,"allow":true}

# -- the editor's: a diff tab per file and kind (asked again: the same tab), against head or disk
# only; reload asks another caller first (unsaved changes unknown with no answer about them);
# keep_buffer goes to the window
as ui
> {"type":"diff_file","tab_id":104,"against":"head"}
> {"type":"diff_file","tab_id":104,"against":"head"}
> {"type":"diff_file","tab_id":104,"against":"file"}
> {"type":"reload_file","tab_id":104}
as script
> {"type":"reload_file","tab_id":104}
> {"type":"keep_buffer","tab_id":104}

# -- app_close is close_tab's: the user's close rule asks; confirmed once with its token it
# closes; the same token again (the tab gone, or another tab) closes nothing
as ui
fixture tab 107 session=10 kind=app
fixture tab 108 session=10 kind=app
> {"type":"set_close_confirm","tab_kind":"app","rule":"always"}
> {"type":"app_close","tab_id":107}
> {"type":"app_close","tab_id":107,"confirm":$last(token)}
> {"type":"app_close","tab_id":107,"confirm":$last(token)}
> {"type":"app_close","tab_id":108,"confirm":$last(token)}

# -- a terminal's link: external (the user's ⌘-click) or mailto goes to the default browser (the
# window's open_url), never a tab; any other scheme is refused
> {"type":"terminal_link","tab_id":101,"url":"https://ext.example/","external":true}
> {"type":"terminal_link","tab_id":101,"url":"mailto:a@example.invalid"}
> {"type":"terminal_link","tab_id":101,"url":"javascript:alert(1)"}

# -- a request's own timeout is the core's backstop for it (an app call's exactly, a page wait's
# at least the default), and every wait past its deadline ends at once
set host pending
> {"type":"app_call","tab_id":103,"method":"slow","timeout_ms":200000}
> {"type":"app_call","tab_id":103,"method":"quick","timeout_ms":5000}
> {"type":"browser_wait","tab_id":102,"for":"load","timeout_ms":200000}
> {"type":"browser_wait","tab_id":102,"for":"load","timeout_ms":5000}
set host_clock 30s
set host_clock tick
show host
set host_clock 60s
set host_clock tick
show host
set host_clock 60s
set host_clock tick
show host
set host_clock expire
show host

# -- cancelled: the requester cancels a call the window has not answered; its late answer finishes
# nothing
set host silent
> {"type":"browser_read","tab_id":102}
set host ok
set cancel last
show host
set answer data={"text":"late"}
show host
