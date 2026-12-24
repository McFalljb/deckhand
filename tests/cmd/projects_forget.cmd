# Remove missing projects (project_tidy.odin): this Mac's projects whose folder is gone leave the
# list, except pinned ones, ones with an open tab and another machine's; remembered in
# settings.forgotten_projects (workspace.json) so a restore leaves them out while the folder is
# missing; one whose folder is back is listed again, whole. Nothing on disk is deleted.
fixture home
fixture workspace
fixture dir proj
fixture project id=100 label=gone-a cwd=$HOME/gone-a
fixture project id=101 label=gone-b cwd=$HOME/gone-b
fixture project id=102 label=gone-pinned cwd=$HOME/gone-pinned
fixture project id=103 label=gone-open cwd=$HOME/gone-open
fixture project id=200 label=gone-a cwd=$HOME/gone-a
fixture project id=42 label=proj cwd=$HOME/proj
fixture project id=500 label=gone-hand cwd=$HOME/gone-hand
fixture session id=1 project=103 tabs=101:pi.idle
set project:100.missing true
set project:101.missing true
set project:102.missing true
set project:103.missing true
set project:200.missing true
set project:200.machine 3
set project:500.missing true
set project:500.by_hand true
set project:500.name Mine
set project:101.name Named
> {"type":"set_pinned","cwd":"$HOME/gone-pinned","pinned":true}
> {"type":"select_project","project_id":100}

# -- not the user: a pi tab, a mod
each panel:7 mod:m:all > {"type":"projects_forget_missing"}

# -- only the named cwds (one whose folder exists stays)
> {"type":"projects_forget_missing","cwds":["$HOME/gone-b","$HOME/proj"]}

# -- all, from a paired browser: not pinned, not open, not another machine's; the selection moves
as ui:web
> {"type":"projects_forget_missing"}
as ui
> {"type":"projects_forget_missing"}

# -- a restore (as at a start; it does not bring the sidebar's pins back) leaves them out while
# missing; a folder that is back is listed again whole: the hand-added one with its name; the one
# a scan finds again (its row there) gets the user's name back. Forgotten no more
set restore
# a row a scan found for a forgotten folder, with a tab open in it: kept while the folder is missing
fixture project id=700 label=gone-a cwd=$HOME/gone-a
fixture session id=7 project=700 tabs=701:pi.idle
set restore
fixture dir gone-b
fixture dir gone-hand
fixture project id=901 label=gone-b cwd=$HOME/gone-b
set restore
fixture dir gone-a
set restore

# -- added by hand: refused while the folder is missing, and then forgotten no more
fixture project id=600 label=gone-x cwd=$HOME/gone-x
set project:600.missing true
> {"type":"projects_forget_missing","cwds":["$HOME/gone-x"]}
> {"type":"add_project","cwd":"$HOME/gone-x"}
fixture dir gone-x
> {"type":"add_project","cwd":"$HOME/gone-x"}

# -- an older file's forgotten_projects (plain cwds, junk): the other settings still load
fixture file workspace.json "{\"v\":1,\"settings\":{\"tidy_projects\":false,\"forgotten_projects\":[\"$HOME/still-gone\",7,{\"cwd\":5}]},\"projects\":[]}"
set restore
