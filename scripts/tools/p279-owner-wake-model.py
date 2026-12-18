#!/usr/bin/env python3
"""Executable E5 design model, independent of the C scheduler.

Enumerate linearizations of one wait. A completion event means the producer
has released its reference, including close acknowledgement on cancellation.
"""
from dataclasses import dataclass, field
from itertools import permutations


@dataclass
class Wait:
    home: str
    generation: int
    mutation: str = ""
    parked: bool = False
    winner: str = ""
    closed: set = field(default_factory=set)
    ready: list = field(default_factory=list)
    cleanup: list = field(default_factory=list)

    def event(self, op, generation):
        if generation != self.generation and self.mutation != "stale":
            return
        if op == "park":
            self.parked = True
        else:
            if op in self.closed:
                return
            self.closed.add(op)
            if not self.winner or self.mutation == "double":
                self.winner = op
                if self.mutation == "double" or self.parked or self.mutation != "lost":
                    self.ready.append("main" if self.mutation == "sentinel" else self.home)
        # One pending token models a wake before park. Only the owner drains.
        if self.parked and self.ready and (len(self.closed) == 2 or self.mutation == "early"):
            while self.ready:
                self.cleanup.append(self.ready.pop())


def verify(mutation=""):
    count = 0
    for home in ("main", "owner-A", "owner-B"):
        for order in permutations(("park", "complete", "cancel", "stale")):
            wait = Wait(home, 2, mutation)
            for op in order:
                wait.event("cancel" if op == "stale" else op, 1 if op == "stale" else 2)
                if wait.cleanup and (not wait.parked or len(wait.closed) != 2):
                    raise AssertionError(("early release", home, order))
            expected = next(op for op in order if op in ("complete", "cancel"))
            if wait.winner != expected or wait.cleanup != [home] or wait.ready:
                raise AssertionError((home, order, wait))
            count += 1
    return count


if __name__ == "__main__":
    total = verify()
    for fault in ("sentinel", "lost", "double", "stale", "early"):
        try:
            verify(fault)
        except AssertionError:
            continue
        raise AssertionError(f"surviving mutation: {fault}")
    print(f"PASS E5 model: {total} orders, all mutations rejected")
