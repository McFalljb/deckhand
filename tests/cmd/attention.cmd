# The Attention view's command (set_sidebar_view, core/needing_you.odin): the user's at this Mac
# or in a paired browser, never a control caller's, a script's or a hub's; on the stream; saved
# only when it is not the default, and restored.
fixture home
fixture workspace
each control script ui:hub ui:web > {"type":"set_sidebar_view","view":"attention"}
> {"type":"set_sidebar_view","view":"projects"}
> {"type":"set_sidebar_view","view":"attention"}
set sidebar.view projects
set restore
> {"type":"set_sidebar_view","view":"projects"}
