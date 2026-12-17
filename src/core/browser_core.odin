package core

// From src/browser.odin: the core uses these, the window keeps
// the rest of that file.

Browser_Tab :: struct {
	url:           string, // the page's address now; what it opens with (owned; browser_nav.odin)
	loading:       bool,
	can_back:      bool,
	can_forward:   bool,
	blocked_popup: string, // the last popup refused for want of a user gesture ("" = none)
	// a mod's card opened it (mod_open.odin): the mod's id and its name then (owned; "" = none).
	// Never changed after: a redirect or navigation keeps "Opened by mod <name>" on the tab.
	opened_by_mod:  string,
	opened_by_name: string,
}
