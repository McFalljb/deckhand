# The panes' room and ratios from the centre's size the window sent (set centre: framebuffer px
# and the scale; pane_has_room, pane_ratio_kept in panes_commands.odin). The commands themselves:
# tests/cmd/panes.cmd.

# -- split_pane's room from the centre's size the window sent: two across need 2 × 240 + 1 px at scale 1, twice that at scale 2; down 2 × 140 + 1; three across 3 × 240 + 2, and the split pane itself room for two; not laid out, always
fixture session id=100 title=one tabs=1001:pi.idle,1002,1003
set centre 480 1000 1
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1002}
> {"type":"split_pane","pane":$pane(1001),"direction":"down","tab_id":1002}
> {"type":"move_tab","tab_id":1002,"pane":$pane(1001)}
set centre 481 280 1
> {"type":"split_pane","pane":$pane(1001),"direction":"down","tab_id":1002}
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1002}
> {"type":"move_tab","tab_id":1002,"pane":$pane(1001)}
set centre 900 600 2
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1002}
set centre 1000 600 1
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1002}
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1003}
> {"type":"move_tab","tab_id":1003,"pane":$pane(1001)}
> {"type":"set_split","split":$split(1001),"ratio":0.3}
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1003}
> {"type":"set_split","split":$split(1001),"ratio":0.5}
set centre 700 600 1
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1003}
set centre 0 0 0
> {"type":"split_pane","pane":$pane(1001),"direction":"right","tab_id":1003}
check panes

# -- set_split's ratio keeps the panes' least sizes at the split's size from the sent centre: in 1001 px across a pane is at least 240 px (0.1 becomes 0.24); not laid out, no room for both, or a session not on screen: the ratio as given; a nested split's size is its place in the tree: the down split in the right half is 599 px high (0.05 becomes 140 / 599), and a split across below it 500 px wide (0.1 becomes 240 / 499)
fixture clear sessions
fixture session id=110 title=one tabs=1101:pi.idle,1102,1103,1104
> {"type":"split_pane","pane":$pane(1101),"direction":"right","tab_id":1102}
> {"type":"set_split","split":$split(1101),"ratio":0.1}
set centre 1001 600 1
> {"type":"set_split","split":$split(1101),"ratio":0.1}
> {"type":"set_split","split":$split(1101),"ratio":0.95}
> {"type":"set_split","split":$split(1101),"ratio":0.5}
set centre 901 600 2
> {"type":"set_split","split":$split(1101),"ratio":0.1}
set centre 1001 600 1
> {"type":"set_split","split":$split(1101),"ratio":0.5}
> {"type":"split_pane","pane":$pane(1102),"direction":"down","tab_id":1103}
> {"type":"set_split","split":$split(1103),"ratio":0.05}
> {"type":"split_pane","pane":$pane(1103),"direction":"right","tab_id":1104}
> {"type":"set_split","split":$split(1104),"ratio":0.1}
fixture session id=120 title=behind tabs=1201:pi.idle,1202 panes=1201|1202*
> {"type":"set_split","split":$split(1201),"ratio":0.1}
check panes
