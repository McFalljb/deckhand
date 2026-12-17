# The README's clip and screenshot (tests/scripts/readme-shot.sh): demo data only.
# Each `shot readme/frames/NN-MS` is a frame of the clip, shown for MS milliseconds;
# `shot readme/deckhand` is the screenshot.
wait 800
ui_command {"type":"set_appearance","mode":"dark"}
resize 1680 1000
# the launch DIR opened a new chat in recipe-box: close it; open two other projects' sessions
# (garden-planner working, notes waiting for you), then r1, played live (demo-pi.py live())
waitfor Import 15000
command {"type":"close_session","session":$session}
wait 300
command {"type":"add_project","cwd":"$homedir/garden-planner"}
command {"type":"open_session","project_id":$last,"pi_session_id":"g1"}
waitfor garden-planner (main) 15000
command {"type":"add_project","cwd":"$homedir/notes"}
command {"type":"open_session","project_id":$last,"pi_session_id":"n1"}
waitfor notes (main) 15000
command {"type":"add_project","cwd":"$homedir/code/recipe-box"}
command {"type":"open_session","project_id":$last,"pi_session_id":"r1"}
waitfor $0.000 15000
wait 500
shot readme/frames/00-360
# the prompt, typed
type Import recipes from a CSV
shot readme/frames/01-120
type  export. The file in
shot readme/frames/02-120
type  fixtures/recipes.csv has a
shot readme/frames/03-120
type  header row; ingredients are
shot readme/frames/04-120
type  separated by semicolons.
shot readme/frames/05-700
key enter
waitfor look at the existing 10000
shot readme/frames/06-900
waitfor 48 lines 10000
shot readme/frames/07-900
waitfor toRecipe 10000
shot readme/frames/08-1000
waitfor 3 passed 10000
shot readme/frames/09-1000
waitfor Next I can wire 10000
wait 300
shot readme/frames/10-2000
# Read the project documentation in the IDE, then return to the session.
ui_command {"type":"set_layout","right_open":false}
command {"type":"markdown_open","path":"README.md"}
eventually 10000
assert_md Importing
shot readme/frames/11-1200
clicknode modes/mode:sessions
wait 300
# Open the local app and move the browser to its own pane beside the agent.
command {"type":"browser_open","url":"deckhand-test://web/demo.html"}
web_title Recipe Box 15000
web_waitpaint 15000
wait 500
shot readme/frames/12-1300
key right cmd ctrl shift
waitstate 5000 open_sessions.2.panes.# 2
wait 500
shot readme/frames/14-1800
ui_command {"type":"set_layout","right_open":true}
wait 800
shot readme/deckhand
shot readme/frames/15-2300
clicknode address/inspect_ui
wait 250
shot readme/frames/16-1750
quit
