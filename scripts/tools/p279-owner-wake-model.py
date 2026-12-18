#!/usr/bin/env python3
"""E5 wait protocol. Enumerate legal orders, including registration teardown.

Each event is a linearization point. A late callback carries a ticket, never
a pointer to a retired frame. The model makes no memory-ordering claims.
"""
from dataclasses import dataclass, field, replace
from itertools import permutations


@dataclass(frozen=True)
class Ticket:
    slot: str
    owner: int
    wait: int


@dataclass
class Wait:
    ticket: Ticket
    fault: str = ""
    parked: bool = False
    winner: str = ""
    registered: bool = True
    in_flight: bool = False
    closed: bool = False
    delivered: int = 0
    ready: list = field(default_factory=list)
    cleanup: list = field(default_factory=list)

    def event(self, op, key):
        if key.slot != self.ticket.slot:
            return
        if key.owner != self.ticket.owner and self.fault != "owner":
            return
        if key.wait != self.ticket.wait and self.fault != "wait":
            return
        if op == "park":
            self.parked = True
        elif op == "unregister":
            if self.fault != "leak":
                self.registered = False
        elif op == "request":
            self.in_flight = self.registered
        elif op == "close":
            self.closed = True
        elif op == "cancel":
            if not self.in_flight and self.fault != "late":
                return
            self.delivered += 1
            self.in_flight = False
            self.elect(op)
        elif op == "complete":
            self.elect(op)
        else:
            raise ValueError(op)
        drained = not self.registered and (not self.in_flight or self.fault == "drain")
        if self.parked and drained and (self.closed or self.fault == "early"):
            self.cleanup.extend(self.ready)
            self.ready.clear()

    def elect(self, op):
        if self.winner and self.fault != "double":
            return
        self.winner = op
        if self.parked or self.fault != "lost":
            self.ready.append("main" if self.fault == "sentinel" else self.ticket.slot)


def check(wait, order):
    """Independent prefix oracle, derived only from event positions."""
    key = wait.ticket
    for i, op in enumerate(order, 1):
        prefix = order[:i]
        wait.event(op, key)
        first = next((e for e in prefix if e in ("complete", "cancel")), "")
        pending = ("request" in prefix and "cancel" not in prefix
                   and prefix.index("request") < order.index("unregister"))
        done = all(e in prefix for e in ("park", "close", "unregister")) and not pending
        delivered = int("cancel" in prefix and prefix.index("request") < order.index("unregister"))
        if (wait.delivered != delivered or wait.winner != first or wait.in_flight != pending
                or wait.registered != ("unregister" not in prefix)
                or wait.cleanup != ([key.slot] if done else [])
                or wait.ready != ([key.slot] if first and not done else [])):
            raise AssertionError((prefix, wait))


def orders(cancel):
    events = ("park", "complete", "close", "unregister")
    if cancel:
        events += ("request", "cancel")
    for seq in permutations(events):
        if cancel and seq.index("request") > seq.index("cancel"):
            continue
        if seq.index("close") < seq.index("complete"):
            continue
        if not any(e in ("complete", "cancel") for e in seq[:seq.index("unregister")]):
            continue
        yield seq


def verify(fault=""):
    original = normal = racing = stale = 0
    for home in ("main", "owner-A", "owner-B"):
        key = Ticket(home, 1, 1)
        # Preserve the original four-event projection (24 orders per home).
        for seq in permutations(("park", "complete", "cancel", "stale")):
            trial = Wait(key, fault)
            trial.event("request", key)
            for op in seq:
                if op == "stale":
                    trial.event("cancel", replace(key, wait=0))
                else:
                    trial.event(op, key)
            trial.event("unregister", key)
            trial.event("close", key)
            first = next(op for op in seq if op in ("complete", "cancel"))
            if trial.winner != first or trial.cleanup != [home] or trial.ready:
                raise AssertionError((seq, trial))
            original += 1
        for cancel in (False, True):
            for seq in orders(cancel):
                old = Wait(key, fault)
                check(old, seq)
                if cancel:
                    racing += 1
                else:
                    normal += 1
                # A detached cancellation callback can arrive after cleanup.
                before = repr(old)
                old.event("cancel", key)
                if repr(old) != before:
                    raise AssertionError(("late callback", old))
        # Same slot. Vary just ONE generation so neither check masks the other.
        for new in (replace(key, owner=2), replace(key, wait=2)):
            for op in ("complete", "request", "cancel", "close"):
                for pos in range(5):
                    current = Wait(new, fault)
                    seq = ("park", "complete", "unregister", "close")
                    for event in seq[:pos]:
                        current.event(event, new)
                    before = repr(current)
                    current.event(op, key)
                    if repr(current) != before:
                        raise AssertionError(("stale ticket", key, op, current))
                    for event in seq[pos:]:
                        current.event(event, new)
                    if current.cleanup != [home]:
                        raise AssertionError(("reuse", current))
                    stale += 1
    return original, normal, racing, stale


if __name__ == "__main__":
    counts = verify()
    if counts != (72, 24, 378, 120):
        raise AssertionError(("incomplete coverage", counts))
    for fault in ("sentinel", "lost", "double", "owner", "wait", "early",
                  "leak", "drain", "late"):
        try:
            verify(fault)
        except AssertionError:
            continue
        raise AssertionError(f"surviving mutation: {fault}")
    print("PASS E5 model: %d original, %d normal, %d cancellation, %d reuse" % counts)
