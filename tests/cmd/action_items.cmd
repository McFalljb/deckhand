# Action items (action_items.odin): who may publish and answer, bounds, sanitizing, the status
# dot, the stream, and a stale answer.

# -- publish: only the tab's own pi bridge; untrusted text cleaned
fixture session id=10 tabs=101:pi.working
each ui control mod:m app:101 panel:999 panel:101:claude panel:101 > {"type":"action_items.set","tab_id":101,"items":[{"id":"ai-1","title":"Pick\nstrategy\u202e\u0007","context":"Line 1\r\nLine\u202e 2\u0001\tindented","mode":"single","options":[{"label":"Redis\nfast","description":"Shared\tcache\u2066"},{"label":"SQLite","description":"Local file"}],"allow_free_text":true,"default_plan":"Using in-memory\nstub","status":"open"}]}

# -- bounds
as panel:101
> {"type":"action_items.set","tab_id":101,"items":[{"id":"bad id!","title":"x","mode":"open"}]}
> {"type":"action_items.set","tab_id":101,"items":[{"id":"ai-1","title":"A","mode":"open"},{"id":"ai-1","title":"B","mode":"open"}]}
> {"type":"action_items.set","tab_id":101,"items":[{"id":"ai-2","title":"Open","mode":"open","options":[{"label":"X"}]}]}
> {"type":"action_items.set","tab_id":101,"items":[{"id":"ai-3","title":"Single","mode":"single"}]}
> {"type":"action_items.set","tab_id":101,"items":[$rep(21,{"id":"ai-%d","title":"T","mode":"open"})]}

# -- the bridge goes: its items go; an exited tab takes none
as internal
> {"type":"pi.status","tab_id":101,"agent":"unknown","waiting":false}
set tab:101.status exited
as panel:101
> {"type":"action_items.set","tab_id":101,"items":[{"id":"ai-1","title":"x","mode":"open"}]}

# -- answer: local and paired users only; validated; forwarded to the bridge
fixture session id=11 tabs=201:pi.working
as panel:201
> {"type":"action_items.set","tab_id":201,"items":[{"id":"ai-1","title":"Pick DB","mode":"single","options":[{"label":"Postgres"},{"label":"SQLite"}],"status":"open"},{"id":"ai-2","title":"Open question","mode":"open","allow_free_text":true,"status":"open"},{"id":"ai-3","title":"Multi choice","mode":"multi","options":[{"label":"A"},{"label":"B"},{"label":"C"}],"allow_free_text":true,"status":"answered_pending","answer_selected":[0],"answer_text":"old note"}]}
each panel:201 control mod:m script ui:hub > {"type":"action_item_answer","tab_id":201,"item_id":"ai-1","selected":[1]}
as ui
> {"type":"action_item_answer","tab_id":201,"item_id":"missing","selected":[0]}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-1","selected":[5]}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-1","selected":[-1]}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-1","selected":[0,1]}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-1","selected":[0],"text":"extra"}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-1"}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-2","selected":[0],"text":"hi"}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-2","text":"   "}
set bridge down
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-1","selected":[1]}
set bridge up
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-1","selected":[1]}
> {"type":"action_item_answer","tab_id":201,"item_id":"ai-3","selected":[2,0,2],"text":"updated\nnote"}

# -- the dot: an open item asks softly while idle, never "waiting"; a queued answer clears it
fixture session id=12 tabs=301:pi.idle
show status 301
as panel:301
> {"type":"action_items.set","tab_id":301,"items":[{"id":"ai-1","title":"Confirm rollout","context":"Details **here**","mode":"single","options":[{"label":"Canary"},{"label":"Full"}],"allow_free_text":true,"default_plan":"Staging only","status":"open"}]}
show status 301
set tab:301.agent working
show status 301
set tab:301.agent idle
> {"type":"action_items.set","tab_id":301,"items":[{"id":"ai-1","title":"Confirm rollout","context":"Details **here**","mode":"single","options":[{"label":"Canary"},{"label":"Full"}],"allow_free_text":true,"status":"answered_pending","answer_selected":[0],"answer_text":"10% first"}]}
show status 301
> {"type":"action_items.set","tab_id":301,"items":[]}

# -- a question the agent changed: an answer to the old one is refused before the bridge; a browser's too
fixture session id=13 tabs=401:pi.working
as panel:401
> {"type":"action_items.set","tab_id":401,"items":[{"id":"ai-1","rev":1,"title":"API compatibility","mode":"single","options":[{"label":"Keep v1"},{"label":"Drop v1"}]}]}
> {"type":"action_items.set","tab_id":401,"items":[{"id":"ai-1","rev":2,"title":"API compatibility","mode":"single","options":[{"label":"Drop v1"},{"label":"Keep v1"}]}]}
as ui
each ui:web ui > {"type":"action_item_answer","tab_id":401,"item_id":"ai-1","selected":[0],"rev":1}
each ui:web ui > {"type":"action_item_answer","tab_id":401,"item_id":"ai-1","selected":[1],"rev":2}
