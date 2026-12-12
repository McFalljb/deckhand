# Pending comments (comments.odin): added by a source for its tab's own session, pushed to that
# session's pi bridge as an attachment, cleared once the bridge says a message took them; Send
# now; the close prompt; a tab belongs to one session. Crops, images and the caps:
# src/core/comments_crop_test.odin. The bridge's stubs: fixture comments_bridge
# (transcript_comments_test.odin).

fixture comments_bridge

# -- add, edit, delete, clear: each change is a new attachment for the tab's own session's bridge, whichever is on screen
fixture session id=10 title=alpha tabs=101:pi.idle,102:browser,103:app
fixture session id=20 title=beta tabs=201:pi.idle,202:browser
set current_session 20
as internal
> {"type":"comment_add","source":"browser","tab_id":102,"what":"area 1,2 3×4 on \"Page\" (file:///x.html)","text":"  Make this bigger  "}
keep first $last(created_id)
> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"   "}
> {"type":"comment_add","source":"browser","tab_id":101,"what":"x","text":"not a browser tab"}
> {"type":"comment_add","source":"app","tab_id":102,"what":"x","text":"the source must match the tab"}
> {"type":"comment_add","source":"browser","tab_id":103,"what":"x","text":"the source must match the tab"}
as script
> {"type":"comment_edit","comment_id":$keep(first),"text":"Make this smaller"}
> {"type":"comment_edit","comment_id":$keep(first),"text":""}
> {"type":"comment_delete","comment_id":$keep(first)}
as internal
> {"type":"comment_add","source":"app","tab_id":103,"what":"box \"coin\" (e:3:1) at 300,200 16×16","text":"collect it"}
> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"two"}
show snapshot open_sessions.0.comments.1.text
show snapshot open_sessions.0.comments_wait
as script
> {"type":"comments_clear","session":10}

# -- another session's bridge cannot take or report alpha's; Send now and clear name the session; no tab moves between sessions
as internal
> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"on alpha's page"}
keep alpha $sent(attach)
as panel:201
> {"type":"pi.attached","tab_id":201,"attachment_id":$keep(alpha)}
> {"type":"pi.attached","tab_id":101,"attachment_id":$keep(alpha)}
as panel:202
> {"type":"pi.attached","tab_id":202,"attachment_id":$keep(alpha)}
as script
> {"type":"comments_send_now","session":20}
> {"type":"comments_clear","session":20}
as ui
> {"type":"move_tab","tab_id":201,"pane":$pane(101)}

# -- cleared once the bridge took them; an edit made since keeps one, and the rest go again (the
# -- bridge sends no tab_id: the socket fills in its own)
as panel:101
> {"type":"pi.attached","attachment_id":$keep(alpha)}
> {"type":"pi.attached","tab_id":101,"attachment_id":$keep(alpha)}
as internal
> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"one"}
keep one $last(created_id)
keep held $sent(attach)
> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"two"}
as script
> {"type":"comment_edit","comment_id":$keep(one),"text":"one, edited"}
as panel:101
> {"type":"pi.attached","tab_id":101,"attachment_id":$keep(held)}
> {"type":"pi.attached","tab_id":101,"attachment_id":$sent(attach)}
> {"type":"pi.attached","tab_id":101,"attachment_id":$keep(alpha)}

# -- no bridge yet: they wait and say why; they go once it is connected (pi.session, then pi.status), and again after a reload or a new connection
fixture clear sessions
fixture session id=30 title=gamma tabs=301:pi.idle,302:browser
set tab:301.agent unknown
as internal
> {"type":"comment_add","source":"browser","tab_id":302,"what":"x","text":"waits"}
show snapshot open_sessions.0.comments_wait
as ui
> {"type":"comments_send_now","session":30}
as panel:301
> {"type":"pi.session","tab_id":301,"pi_session_id":"s30"}
> {"type":"pi.status","tab_id":301,"agent":"idle","waiting":false}
> {"type":"pi.status","tab_id":301,"agent":"working","waiting":false}
> {"type":"pi.session","tab_id":301,"pi_session_id":"s30"}
as internal
> {"type":"pi.status","tab_id":301,"agent":"unknown","waiting":false}
as panel:301
> {"type":"pi.status","tab_id":301,"agent":"idle","waiting":false}
set exited 301
show snapshot open_sessions.0.comments_wait
set tab:301.status running
set bridge down
> {"type":"pi.session","tab_id":301,"pi_session_id":"s30"}
set bridge up

# -- cleared while the bridge was away: they must not come back, so each handshake with nothing pending clears it
as internal
> {"type":"comment_add","source":"browser","tab_id":302,"what":"x","text":"gone soon"}
> {"type":"pi.status","tab_id":301,"agent":"unknown","waiting":false}
as script
> {"type":"comments_clear","session":30}
as panel:301
> {"type":"pi.session","tab_id":301,"pi_session_id":"s30"}
> {"type":"pi.status","tab_id":301,"agent":"idle","waiting":false}
> {"type":"pi.session","tab_id":301,"pi_session_id":"s30"}
> {"type":"pi.status","tab_id":301,"agent":"working","waiting":false}

# -- Send now: one pi.prompt (the attachment no longer carries them); a second waits; a failure puts them back, success clears them; refused while a dialog is open
fixture clear sessions
fixture session id=40 title=delta tabs=401:pi.idle,402:browser
as internal
> {"type":"comment_add","source":"browser","tab_id":402,"what":"x","text":"first"}
> {"type":"comment_add","source":"browser","tab_id":402,"what":"x","text":"text only"}
as ui
> {"type":"comments_send_now","session":40}
> {"type":"comments_send_now","session":40}
as internal
> {"type":"bridge_done","request_id":$sent(prompt),"ok":false,"error":"pi is busy"}
as ui
> {"type":"comments_send_now","session":40}
as internal
> {"type":"bridge_done","request_id":$sent(prompt),"ok":true}
> {"type":"comment_add","source":"browser","tab_id":402,"what":"x","text":"later"}
set tab:401.waiting true
as ui
> {"type":"comments_send_now","session":40}
set tab:401.waiting false

# -- Send now for one tab's: no pi.attach queued ahead of pi.prompt, even after an edit; the rest go back once the bridge answered; a full queue says so
fixture clear sessions
fixture session id=50 title=epsilon tabs=501:pi.idle,502:browser,503:browser
as internal
> {"type":"comment_add","source":"browser","tab_id":502,"what":"x","text":"send this"}
> {"type":"comment_add","source":"browser","tab_id":503,"what":"x","text":"keep this"}
keep kept $last(created_id)
as ui
> {"type":"comments_send_now","session":50,"tab_id":502}
as script
> {"type":"comment_edit","comment_id":$keep(kept),"text":"keep this, edited"}
as internal
> {"type":"bridge_done","request_id":$sent(prompt),"ok":true}
set bridge full
as ui
> {"type":"comments_send_now","session":50}
set bridge up

# -- a control caller bound to a tab (Atlas's control token, bound to Home's pi tab) may not send its own session's comments to its own pi, nor close its own session's tabs but an app; another session's it may
fixture clear sessions
fixture session id=80 title=home tabs=801:pi.idle,802:browser,803:app home=1
fixture session id=85 title=theta tabs=851:pi.idle,852:browser
as internal
> {"type":"comment_add","source":"browser","tab_id":802,"what":"x","text":"for Atlas's own pi"}
> {"type":"comment_add","source":"browser","tab_id":852,"what":"x","text":"for theta's"}
as control:801
> {"type":"comments_send_now","session":80}
> {"type":"close_tab","tab_id":802,"comments":"drop"}
> {"type":"close_tab","tab_id":803}
> {"type":"comments_send_now","session":85}
as internal
> {"type":"bridge_done","request_id":$sent(prompt),"ok":true}

# -- closing a tab or session with comments: the user is asked; other callers say send or drop
fixture clear sessions
fixture session id=60 title=zeta tabs=601:pi.idle,602:browser,603:browser
fixture session id=70 title=eta tabs=701:pi.idle,702:browser,703:browser
as internal
> {"type":"comment_add","source":"browser","tab_id":602,"what":"x","text":"keep me"}
> {"type":"comment_add","source":"browser","tab_id":603,"what":"x","text":"another tab's: stays"}
as ui
> {"type":"close_tab","tab_id":602}
show snapshot comments_ask.tab_id
> {"type":"comments_ask_cancel"}
as script
> {"type":"close_tab","tab_id":602}
> {"type":"close_tab","tab_id":602,"comments":"drop"}
as internal
> {"type":"comment_add","source":"browser","tab_id":702,"what":"x","text":"send me"}
as ui
> {"type":"close_tab","tab_id":702,"comments":"send"}
set tab:701.agent unknown
as internal
> {"type":"comment_add","source":"browser","tab_id":703,"what":"x","text":"stuck"}
as script
> {"type":"close_tab","tab_id":703,"comments":"send"}
as ui
> {"type":"close_session","session":70}
as script
> {"type":"close_session","session":70,"comments":"send"}
set tab:701.agent idle
> {"type":"close_session","session":70,"comments":"drop"}
> {"type":"close_tab","tab_id":601}

# -- a browser tab opens only in a session there is (in its own: src/comments_test.odin)
as internal
> {"type":"browser_open","session":999999,"url":"file:///z.html"}

# -- what the command log keeps: a prompt's images and a comment's text are redacted
never AAAA
never secret
as ui
> {"type":"pi_prompt","tab_id":101,"text":"hi","images":[{"mime":"image/png","data":"AAAA"}]}
as script
> {"type":"comment_edit","comment_id":999999,"text":"secret"}
