// Aspect-scoped spec of one Deckhand service's supervision across core restarts, session holder
// hangs and deaths, and orphaned group members (docs/plans/mods-and-services.md §4.4, §6 P3):
// a service never runs twice, a caller's Stop holds until Start, an away service is never
// started beside its holder, and a start never runs beside a member of the last group.
//
// Modeled from:
//   - src/core/services.odin      (svc_step: the statuses, stopped_by_user, live/prev, intents)
//   - src/core/services_run.odin  (services_claim: Claimed / Away / Dead; the group cleanup)
//   - src/coremain/svc_run.odin   (the kept PTY slave fd: a leader ends with its holder)
//
// Every step's lastEvent names what the core saw; src/core/formal_itf_replay_test.odin replays
// the traces through the real svc_step and compares the machine at every step.

module service_supervisor {
  type Svc = { status: str, intent: str, live: bool, prev: bool, stoppedByUser: bool, recEpoch: int, fails: int }
  type World = {
    holder: str,        // "up" | "hung" | "dead"
    epoch: int,         // the running holder's instance
    core: str,          // "up" | "down"
    leader: Set[int],   // the holder instances in which this service's leader runs
    member: Set[int],   // ... a member of its group (SIGHUP-ignoring: outlives a dead holder)
    m: Svc,
    badSpawn: bool,     // a spawn beside a live leader or member
    lastEvent: str,
  }

  var w: World

  pure val LOOP = 5 // SVC_LOOP_FAILS

  action init = w' = {
    holder: "up", epoch: 1, core: "up", leader: Set(), member: Set(),
    m: { status: "Stopped", intent: "None", live: false, prev: false, stoppedByUser: false, recEpoch: 0, fails: 0 },
    badSpawn: false, lastEvent: "init",
  }

  // svc_try_start with its effects done: the last group's cleanup (SIGKILL: it goes), then a
  // spawn, a wait for a holder, or nothing (stopped by a caller, or already live)
  pure def tryStart(x: World, s: Svc, ev: str): World =
    if (s.stoppedByUser)
      { ...x, m: { ...s, status: "Stopped", intent: "None", prev: false }, member: if (s.prev) Set() else x.member, lastEvent: ev }
    else if (s.live) { ...x, m: s, lastEvent: ev }
    else if (s.prev) { ...x, m: { ...s, status: "Backoff", intent: "None", prev: false }, member: Set(), lastEvent: ev }
    else if (x.holder != "up") { ...x, m: { ...s, status: "Waiting", intent: "None" }, lastEvent: ev }
    else {
      ...x,
      m: { ...s, status: "Starting", intent: "None", live: true, recEpoch: x.epoch },
      leader: x.leader.union(Set(x.epoch)),
      member: x.member.union(Set(x.epoch)),
      badSpawn: x.badSpawn or x.leader.size() > 0 or x.member.size() > 0,
      lastEvent: ev,
    }

  pure def onStart(x: World): World =
    val s = { ...x.m, stoppedByUser: false }
    if (x.m.status == "Stopping") { ...x, m: { ...s, intent: if (x.m.intent == "Stop") "Restart" else x.m.intent }, lastEvent: "start" }
    else if (x.m.status == "Starting" or x.m.status == "Running") { ...x, m: s, lastEvent: "start" }
    else tryStart(x, { ...s, fails: if (x.m.status == "Failed") 0 else x.m.fails }, "start")

  pure def onStop(x: World): World =
    val s = { ...x.m, stoppedByUser: true }
    if (x.m.status == "Stopping") { ...x, m: { ...s, intent: "Stop" }, lastEvent: "stop" }
    else if (x.m.live) { ...x, m: { ...s, status: "Stopping", intent: "Stop" }, lastEvent: "stop" }
    else { ...x, m: { ...s, status: "Stopped", intent: "None", prev: false }, member: if (x.m.prev) Set() else x.member, lastEvent: "stop" }

  // the leader crashes (code 1) while its holder reports it; what it left in its group is killed
  pure def onCrash(x: World): World =
    val f = x.m.fails + 1
    { ...x, m: { ...x.m, live: false, prev: false, fails: f, status: if (f >= LOOP) "Failed" else "Backoff", intent: "None" },
      leader: x.leader.exclude(Set(x.epoch)), member: Set(), lastEvent: "crash" }

  // the stop path ended the group (SIGTERM, SIGKILL after the grace); then the intent
  pure def onStopDone(x: World): World =
    val y = { ...x, m: { ...x.m, live: false, prev: false, status: "Stopped", intent: "None" }, leader: x.leader.exclude(Set(x.m.recEpoch)), member: Set() }
    if (x.m.intent == "Restart") tryStart(y, y.m, "stop_done") else { ...y, lastEvent: "stop_done" }

  // the holder dies: each leader gets SIGHUP; a member that ignores it may live on (an orphan).
  // A running core sees it (Holder_Gone): the orphan is killed, the start policy applies (the
  // start waits a moment for the cleanup, then for a holder: backoff, then waiting).
  pure def onHolderDie(x: World, orphan: bool): World =
    val left = if (orphan) x.member else Set()
    val y = { ...x, holder: "dead", leader: Set(), lastEvent: if (orphan) "holder_die_orphan" else "holder_die" }
    if (x.core == "up" and x.m.live and x.m.status == "Stopping") { ...y, m: { ...x.m, live: false, prev: true }, member: left }
    else if (x.core == "up" and x.m.live)
      { ...y, member: Set(), m: { ...x.m, live: false, prev: false, intent: "None", status: if (x.m.stoppedByUser) "Stopped" else "Backoff" } }
    else { ...y, member: left }

  // the next core: a dead holder is replaced at launch; then the claim (services_claim) and Boot
  pure def onCoreUp(x: World): World =
    val h = if (x.holder == "dead") "up" else x.holder
    val e = if (x.holder == "dead") x.epoch + 1 else x.epoch
    val claimed = x.m.live and h == "up" and x.m.recEpoch == e and e.in(x.leader)
    val away = x.m.live and h == "hung" and x.m.recEpoch == e
    val dead = x.m.live and not(claimed) and not(away)
    // the failure count is the running core's (services.json does not keep it)
    val s = { ...x.m, intent: "None", prev: x.m.prev or dead, live: x.m.live and not(dead), fails: 0 }
    val y = { ...x, core: "up", holder: h, epoch: e }
    if (claimed)
      { ...y, m: if (x.m.stoppedByUser) { ...s, status: "Stopping", intent: "Stop" } else { ...s, status: "Running" }, lastEvent: "boot_claimed" }
    else if (away) { ...y, m: { ...s, status: "Away" }, lastEvent: "boot_away" }
    // the policy (start = deckhand): a start unless a caller stopped it; the last group cleaned up
    else tryStart(y, { ...s, status: "Stopped" }, if (dead) "boot_dead" else "boot")

  action start = all { w.core == "up", w.m.status != "Away", w' = onStart(w) }
  action stop = all { w.core == "up", w' = onStop(w) }
  action healthOk = all {
    w.core == "up", w.holder == "up", w.m.status == "Starting",
    w' = { ...w, m: { ...w.m, status: "Running" }, lastEvent: "health_ok" },
  }
  action crash = all {
    w.core == "up", w.holder == "up", w.m.live, w.m.recEpoch == w.epoch, w.epoch.in(w.leader), w.m.status != "Stopping",
    w' = onCrash(w),
  }
  action stopDone = all { w.core == "up", w.m.status == "Stopping", w' = onStopDone(w) }
  // a backoff ends (the Tick at backoff_at), or a waiting start finds a holder attached
  action tick = all {
    w.core == "up", w.m.status == "Backoff" or (w.m.status == "Waiting" and w.holder == "up"),
    w' = tryStart(w, w.m, "tick"),
  }
  action holderHang = all {
    w.holder == "up",
    w' = { ...w, holder: "hung", lastEvent: "holder_hang",
           m: if (w.core == "up" and (w.m.status == "Starting" or w.m.status == "Running")) { ...w.m, status: "Away" } else w.m },
  }
  // only while no core runs: a running core keeps an away service away until its next start
  action holderResume = all { w.core == "down", w.holder == "hung", w' = { ...w, holder: "up", lastEvent: "holder_resume" } }
  action holderDie = all { w.holder != "dead", nondet orphan = oneOf(Set(true, false)) w' = onHolderDie(w, orphan) }
  // a waiting start wants a holder: a new one (another instance) is launched
  action holderLaunch = all {
    w.core == "up", w.holder == "dead",
    w' = { ...w, holder: "up", epoch: w.epoch + 1, lastEvent: "holder_launch" },
  }
  action coreDown = all { w.core == "up", w' = { ...w, core: "down", lastEvent: "core_down" } }
  action coreUp = all { w.core == "down", w' = onCoreUp(w) }
  // Quit Deckhand and Stop All Sessions: every group ends by the core's stop path, then the holder
  action stopAll = all {
    w.core == "up",
    w' = { ...w, m: { ...w.m, status: "Stopped", intent: "None", live: false, prev: false },
           leader: Set(), member: Set(), holder: "dead", core: "down", lastEvent: "stop_all" },
  }

  action step = any {
    start, stop, healthOk, crash, stopDone, tick,
    holderHang, holderResume, holderDie, holderLaunch,
    coreDown, coreUp, stopAll,
  }

  // never two instances of a service
  val inv_one_leader = w.leader.size() <= 1
  // never a start beside the last group's leader or member
  val inv_no_bad_spawn = not(w.badSpawn)
  // a caller's Stop holds: nothing runs or is due
  val inv_stop_holds = w.core == "down" or not(w.m.stoppedByUser) or w.m.status.in(Set("Stopped", "Stopping", "Away", "Failed"))
  // starting or running: its holder answers and runs its leader, the one recorded
  val inv_running_is_real = w.core == "down" or not(w.m.status.in(Set("Starting", "Running"))) or
    (w.holder == "up" and w.m.live and w.m.recEpoch == w.epoch and w.epoch.in(w.leader))
  // a group to clean up only while a stop finishes
  val inv_prev_only_stopping = w.core == "down" or not(w.m.prev) or w.m.status == "Stopping"
  // away: its holder doesn't answer (until the next core start)
  val inv_away_has_holder = w.core == "down" or w.m.status != "Away" or w.holder == "hung"

  val inv_all = inv_one_leader and inv_no_bad_spawn and inv_stop_holds and inv_running_is_real and
    inv_prev_only_stopping and inv_away_has_holder
}
