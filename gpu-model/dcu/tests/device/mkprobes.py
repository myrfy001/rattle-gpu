# The kernels a probe of the card needs beyond the listings of the model, written by hand: their bodies, for
# mkprobe.py. They are in the instructions of gfx928 as the tools of DTK write them; the first line is the kernel's
# label. `{high}` stands for the high word of the address of the word 0 of the model, as `{...}` does in a listing.
# Each writes what it read to the memory of the model, in the order said here.
#
# Usage: python3 mkprobes.py DIR     writes DIR/<name>.body and DIR/<name>.args for each
import os
import sys


# What leaves something in every register a launch may not set, before a probe reads them at its entry: VCC, `scc`,
# v1 to v34 and s7 to s39. Launched over the whole card, in blocks of 256 threads, so that the waves of the probe that
# comes after find what it left wherever they start. It writes no memory. VCC is set from EXEC, all ones in a wave
# of a full block.
def dirty():
    out = ["dirty:", "\ts_mov_b64 vcc, exec", "\ts_cmp_gt_u32 1, 0"]
    for r in range(1, 35):
        out.append("\tv_add_u32_e32 v%d, %d, v0" % (r, 0x1000 * r))
    for r in range(7, 40):
        out.append("\ts_mov_b32 s%d, 0x%x" % (r, 0x5a000000 + r))
    out.append("\ts_endpgm")
    return "\n".join(out) + "\n"


# What a wave holds at its entry, each lane for itself, in 43 words at `(s6 * 128 + v0) * 43`: v0; the lane, from the
# count of the lanes at work below it; s0 to s31; v1 to v4; EXEC; VCC; SCC. Nothing that comes before a word is read
# may change it, so SCC comes first, by a branch, then EXEC and VCC are copied; the count of VCC is in EXEC, which no
# instruction before it changes. The registers s32 to s40 and v31 to v34 are what the probe writes; v0 to v4 and s0 to
# s31 are only read. Launched with 128 threads to a block, so that `v0` is 0 to 127 where the work-item id is in X
# alone; the same body under the name `entry100` is launched with 100, for the EXEC of a wave that is not full.
def entry():
    out = [
        "entry:",
        "\ts_mov_b32 s40, 1",
        "\ts_cbranch_scc1 .Lscc",
        "\ts_mov_b32 s40, 0",
        ".Lscc:",
        "\ts_mov_b64 s[36:37], exec",
        "\ts_mov_b64 s[38:39], vcc",
        "\tv_mov_b32_e32 v33, {high}",
        "\tv_mbcnt_lo_u32_b32 v31, exec_lo, 0",
        "\tv_mbcnt_hi_u32_b32 v31, exec_hi, v31",
        "\ts_lshl_b32 s32, s6, 7",
        "\tv_add_u32_e32 v32, s32, v0",
        "\tv_mul_lo_u32 v32, v32, 43",
        "\tv_lshlrev_b32_e32 v32, 2, v32",
        "\tglobal_store_dword v[32:33], v0, off",
        "\tglobal_store_dword v[32:33], v31, off offset:4",
    ]
    k = 2
    for r in range(32):
        out += ["\tv_mov_b32_e32 v34, s%d" % r, "\tglobal_store_dword v[32:33], v34, off offset:%d" % (4 * k)]
        k += 1
    for r in range(1, 5):
        out.append("\tglobal_store_dword v[32:33], v%d, off offset:%d" % (r, 4 * k))
        k += 1
    for r in (36, 37, 38, 39, 40):
        out += ["\tv_mov_b32_e32 v34, s%d" % r, "\tglobal_store_dword v[32:33], v34, off offset:%d" % (4 * k)]
        k += 1
    out.append("\ts_endpgm")
    assert k == 43
    return "\n".join(out) + "\n"


PROBES = {"dirty": (dirty(), 0, 0), "entry": (entry(), 0, 0), "entry100": (entry(), 0, 0)}  # body, kernarg bytes,
# bytes of the share


def main():
    d = sys.argv[1]
    for name, (body, kernarg, lds) in PROBES.items():
        with open(os.path.join(d, name + ".body"), "w", encoding="utf-8", newline="\n") as f:
            f.write(body)
        with open(os.path.join(d, name + ".args"), "w", encoding="utf-8", newline="\n") as f:
            f.write("--kernarg %d --lds %d\n" % (kernarg, lds))
    print(" ".join(sorted(PROBES)))


if __name__ == "__main__":
    sys.exit(main())
