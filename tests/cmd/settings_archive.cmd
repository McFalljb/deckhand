# Settings' permanent deletes (skill_assets.odin, customization.odin, subagent_profiles.odin): an
# archived skill purged, an adoption backup purged, a custom subagent profile archived, restored and
# purged; only by the user or local non-job control at this Mac; never through a link; the ledger's snapshots go with them.
fixture home
fixture notes
fixture dir proj
fixture project id=42 label=demo cwd=$HOME/proj
mask bak \d+-[0-9a-f]{12}\.bak
mask rm rm_[0-9a-f]{8}
files -data/ledger.json -data/memory* -data/harness-skills/*.json

# -- skill_purge: refused for anyone else, a bad name, one not there, not archived, locked, a link,
# a stale version; nothing deleted
fixture file outside/keep.txt "not the skill's\n"
fixture file notes/skills/old-sk/SKILL.md "---\nname: old-sk\ndescription: Old skill\nversion: 3\ncreated_by: user\nstatus: archived\n---\n\n# Old\n"
fixture file notes/skills/old-sk/scripts/run.sh "#!/bin/sh\necho ok\n"
fixture link notes/skills/old-sk/link-out $HOME/outside
fixture file notes/skills/live-sk/SKILL.md "---\nname: live-sk\ndescription: Live skill\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# Live\n"
fixture file notes/skills/locked-sk/SKILL.md "---\nname: locked-sk\ndescription: Locked\nversion: 1\ncreated_by: user\nstatus: archived\nlocked: true\n---\n\n# Locked\n"
fixture file outside/linked/SKILL.md "---\nname: link-sk\ndescription: Linked\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# L\n"
fixture link notes/skills/link-sk $HOME/outside/linked
each panel:7 mod:m:all ui:web ui:hub control:hub script > {"type":"skill_purge","name":"old-sk"}
> {"type":"skill_purge","name":"../outside"}
> {"type":"skill_purge","name":"no-such"}
> {"type":"skill_purge","name":"live-sk"}
> {"type":"skill_purge","name":"locked-sk"}
> {"type":"skill_purge","name":"link-sk"}
> {"type":"skill_purge","name":"old-sk","expected_version":2}

# -- an archived skill that was exported: its folder, its export and its ledger entry go (no undo),
# with the archive's snapshots
fixture file notes/skills/arch-sk/SKILL.md "---\nname: arch-sk\ndescription: To archive\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# A\n"
set skills_sync
> {"type":"skill_write","op":"archive","name":"arch-sk","expected_version":1}
> {"type":"ledger_check","id":"skill:arch-sk"}
> {"type":"skill_purge","name":"arch-sk","expected_version":2}
> {"type":"ledger_undo","id":"skill:arch-sk"}
# a folder with an asset and a link out: the link's target stays
> {"type":"skill_purge","name":"old-sk"}
> {"type":"skill_purge","name":"old-sk"}

# -- adoption_purge: a strict id, never a link, then the backup is gone and no longer listed
fixture file notes/skills/rm-me/SKILL.md "---\nname: rm-me\ndescription: Removable\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# R\n"
fixture link notes/skills/rm-me/link-out $HOME/outside
> {"type":"skill_remove","kind":"deckhand","name":"rm-me"}
fixture link data/adoption-backups/rm_linked1 $HOME/outside
each panel:7 mod:m:all ui:web ui:hub control:hub script > {"type":"adoption_purge","id":$last(backup_id)}
> {"type":"adoption_purge","id":""}
> {"type":"adoption_purge","id":".."}
> {"type":"adoption_purge","id":"../x"}
> {"type":"adoption_purge","id":"a/b"}
> {"type":"adoption_purge","id":".purge-x"}
> {"type":"adoption_purge","id":"abc"}
> {"type":"adoption_purge","id":"x\u0000yz"}
> {"type":"adoption_purge","id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}
> {"type":"adoption_purge","id":"rm_nosuch1"}
> {"type":"adoption_purge","id":"rm_linked1"}
reply adoptions[*].id
> {"type":"adoption_list"}
reply
> {"type":"adoption_purge","id":$last(adoptions[0].id)}
> {"type":"adoption_purge","id":$last(id)}
reply adoptions.#
> {"type":"adoption_list"}

# -- skill_purge never through a link: a SKILL.md that is one, then the skills folder itself
fixture file outside/other/SKILL.md "---\nname: lnk-md\ndescription: Linked md\nversion: 1\ncreated_by: user\nstatus: archived\n---\n\n# L\n"
fixture dir notes/skills/lnk-md
fixture link notes/skills/lnk-md/SKILL.md $HOME/outside/other/SKILL.md
> {"type":"skill_purge","name":"lnk-md"}
fixture rm notes/skills
fixture link notes/skills $HOME/outside
> {"type":"skill_purge","name":"other"}
