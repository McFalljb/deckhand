"""The driver for v2 (Rust). Not built yet: lane W2-C fills it in with v1.py's interface."""

NOT_YET = "v2 isn't built yet: nothing was run, so nothing passed (its driver, tests/parity/v2.py, comes in Wave 2)"

# what the loader asks of a driver (v1.py says what each is)
READS = set()
EVENT = "event"
VAGUE = {"command": {"command.type"}, "finished": {"request_id"}}
