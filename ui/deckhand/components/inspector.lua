-- deckhand.inspector: what needs the user (workspace.inspector): pending confirmations as the
-- protected native approval (Odin draws and answers it; Lua never sees its token) and the
-- unread notifications. Reads deck.view.attention and deck.view.notifications only.
return ui.component{
	id = "deckhand.inspector",
	slot = "workspace.inspector",
	select = function(v)
		local a, n = v.attention or {}, v.notifications or {}
		return {confirmations = a.confirmations or {}, waiting = a.waiting or 0, unread = n.unread or 0, items = n.items or {}}
	end,
	render = function(p, st, ctx)
		local kids = {}
		for _, c in ipairs(p.confirmations) do
			kids[#kids + 1] = ui.native{key = "confirm:" .. c.id, kind = "approval", ref = "confirmation:" .. c.id, label = c.summary}
		end
		for i, n in ipairs(p.items) do
			if i > 20 then break end
			kids[#kids + 1] = ui.text{key = "notice:" .. n.id, n.title ~= "" and n.title or n.kind, tone = n.read and "muted" or "default", lines = 1}
		end
		return ui.column{key = "inspector", grow = 1, pad = 8, gap = 6,
			ui.row{key = "header", align = "center", gap = 6,
				ui.text{key = "title", "Needs you", weight = "semibold"},
				ui.badge{key = "unread", tostring(p.unread + #p.confirmations + p.waiting), tone = "accent", live = "polite"},
			},
			table.unpack(kids),
		}
	end,
	compact = function(p, st, ctx)
		return ui.row{key = "inspector", pad = 6,
			ui.badge{key = "unread", tostring(p.unread + #p.confirmations + p.waiting) .. " need you", tone = "accent", live = "polite"},
		}
	end,
}
