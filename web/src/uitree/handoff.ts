// Explicit handoff (View here / Take Back): which page has the view. Only the user's tap takes it;
// a reconnect or a wake never does. Losing it stops input, drops decisions made before (their
// epoch is gone), keeps drafts here and never replays a send.
export class HandoffGuard {
  owner: boolean;
  epoch = 0;
  takeBackRequested = false; // the user tapped View here / Take Back: the link's next take is theirs
  private controlled: boolean;
  constructor(owner = true) {
    this.owner = owner;
    this.controlled = owner;
  }
  // The user's tap on View here / Take Back: the view comes back only once the link says this page
  // has it (the next follow(true) after the tap), never before the take succeeds.
  requestTakeBack(): void {
    if (!this.owner) this.takeBackRequested = true;
  }
  // The link's controlled flag, each render: losing it loses the view at once; having it regains
  // the view only after the user asked (a reconnect or a wake on its own never does). A take still
  // pending or refused (controlled stays false) keeps the request and sends nothing.
  follow(controlled: boolean): void {
    const was = this.controlled;
    this.controlled = controlled;
    if (was && !controlled) this.lose();
    if (controlled && this.takeBackRequested) {
      this.takeBackRequested = false;
      this.regain(true);
    }
  }
  // Another window, machine or browser has the view now.
  lose(): void {
    if (!this.owner) return;
    this.owner = false;
    this.epoch++;
  }
  // The link came back. byUser: the user tapped View here / Take Back; else (reconnect, wake,
  // a notification) the view stays where it is.
  regain(byUser: boolean): boolean {
    if (this.owner) return true;
    if (!byUser) return false;
    this.owner = true;
    this.epoch++;
    return true;
  }
  // A decision (an answer, an approval) shown at epoch: may it still go?
  current(epoch: number): boolean {
    return this.owner && epoch === this.epoch;
  }
}
