# The subagent part of rule_drift_lint (subagent_profiles.odin): a profile's frontmatter, size,
# harness tools, and a native agent shadowing it; at most 64 files a folder.
fixture home
fixture notes
fixture dir proj
fixture project id=42 label=demo cwd=$HOME/proj
fixture file notes/instructions/agents/broken.md "---\nname: broken\nmode: writer\nNo closing fence.\n"
fixture file notes/instructions/agents/badfields.md "---\nmode: superuser\nthinking: galaxy\nharnesses: [pi, agy, bogus]\ntools: [read, NotebookEdit]\n---\nBody.\n"
fixture file notes/instructions/agents/shadowed-g.md "---\nmode: writer\n---\nGlobal body.\n"
fixture file user/.pi/agent/agents/shadowed-g.md "Native global shadow.\n"
fixture file proj/.deckhand/agents/shadowed.md "---\nmode: read-only\nharnesses: [claude]\ntools: [NotebookEdit]\n---\n$rep(301,xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx)\n"
fixture file user/.pi/agent/agents/shadowed.md "Native shadowed.\n"
reply ok subagent_issues* files_scanned
> {"type":"rule_drift_lint"}
fixture file proj/.deckhand/agents/a-%02d.md "---\nmode: writer\n---\nBody.\n" n=70
reply files_scanned
> {"type":"rule_drift_lint"}
