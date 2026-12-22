# What the entry probe of the card wrote: out/NAME.txt, a word a line, 43 a thread, the places of 128 threads of a
# block after each other. Prints whether v0 is the work-item id in the block, the lane its low six bits and s6 the
# block's number, what each of the 43 words held over all threads, and for the registers that the kernel `dirty`
# writes before the probe, in how many threads the word is what `dirty` would have left in them.
#
# Usage: python3 entrycheck.py out/entry.txt [THREADS IN A BLOCK]
import sys
from collections import Counter

N = 43
STRIDE = 128  # the threads of a block the probe leaves room for
NAMES = (["v0", "lane"] + ["s%d" % r for r in range(32)] + ["v%d" % r for r in range(1, 5)]
         + ["exec_lo", "exec_hi", "vcc_lo", "vcc_hi", "scc"])


def show(v):
    return str(v) if v < 1 << 20 else "0x%x" % v


def main():
    block = int(sys.argv[2]) if len(sys.argv) > 2 else 128
    assert 0 < block <= STRIDE
    with open(sys.argv[1]) as f:
        words = [int(x) for x in f.read().split()]
    assert len(words) % N == 0 and len(NAMES) == N
    # The place of a thread is `(the block * 128 + v0) * 43`: where the block has fewer than 128 threads, the places
    # of the others were not written, and hold what was there, which may look like a thread.
    threads, empty = [], 0
    for i in range(0, len(words), N):
        t = i // N
        if t % STRIDE < block:
            threads.append((t, words[i:i + N]))
        else:
            empty += 1
    print("%d threads, %d words, %d places not written" % (len(threads), len(words), empty))
    bad = 0
    for t, w in threads:
        if w[0] != t % STRIDE or w[1] != w[0] % 64 or w[8] != t // STRIDE:
            bad += 1
            if bad <= 10:
                print("place %d: v0 %u, lane %u, s6 %u" % (t, w[0], w[1], w[8]))
    print("v0 the work-item id in the block, the lane its low six bits, s6 the block's number: %d of %d otherwise" % (
        bad, len(threads)))
    for k, name in enumerate(NAMES):
        c = Counter(w[k] for _, w in threads)
        if len(c) <= 8:
            print("%-8s %s" % (name, ", ".join("%s x %d" % (show(v), n) for v, n in sorted(c.items()))))
        else:
            vs = sorted(c)
            print("%-8s %d values, %s to %s" % (name, len(c), show(vs[0]), show(vs[-1])))
    # What `dirty` leaves in a thread: s_r = 0x5a000000 + r, VCC all ones, SCC 1, and v_r = 0x1000 * r + v0 of a thread
    # of the wave that had the place before, whose v0 is not known: the high 20 bits alone are looked at. In how many
    # threads the word is that, when `dirty` ran before the probe: 0 where the launch sets the register.
    def left(k):
        if 2 <= k <= 33:
            return 0x5a000000 + (k - 2), 0xFFFFFFFF
        if 34 <= k <= 37:
            return 0x1000 * (k - 33), 0xFFFFF000
        if k in (40, 41):
            return 0xFFFFFFFF, 0xFFFFFFFF
        if k == 42:
            return 1, 0xFFFFFFFF
        return None

    print("what `dirty` left, in threads:")
    for k, name in enumerate(NAMES):
        if left(k) is not None:
            want, mask = left(k)
            print("  %-8s %d of %d" % (name, sum(1 for _, w in threads if w[k] & mask == want), len(threads)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
