# Wrap a listing of the model (`gpu-model/dcu/asm/*.s`) the way DTK's tools take it, so that it can be assembled and
# linked for a card of gfx928 and loaded there:
#
#   clang -x assembler -target amdgcn-amd-amdhsa -mcpu=gfx928:sramecc+ -c X.s -o X.o
#   ld.lld -shared -o X.co X.o
#
# What the card runs is then the listing's instructions, one for one, with six changes. Each stands for something that
# the model has and a card has not, or the other way round:
#
#   1. The model's memory is the words 0, 1, 2, ...; a card addresses bytes. The words of the model are put at the
#      device address `H * 2 ^ 32`, so that the low word of an address is what the listing makes of it, and a high
#      word, which the listing makes 0, is `H`. The high word of every pair a global access reads is set to `H` before
#      the first instruction: in the model a register that nothing wrote holds 0 (`State`), and some of these are read
#      before the listing writes them. A pair of SGPRs that a scalar access reads (`s_load_dwordx2`) is written by the
#      listing itself: `{high}` stands there for the high word, `H`, where the model has 0.
#   2. `.fence system` is not an instruction: it stands for what a compiler writes for `__threadfence_system()`.
#      What the compiler of DTK writes for it on gfx928 is given with `--fence`.
#   3. A wave starts with all 64 lanes at work on a card, and the model launches one with `n` at work. With `--lanes
#      n`, n below 64, `s_and_saveexec_b64 s[16:17], mask` comes before the listing, where `mask` is the n least bits;
#      where n is above 32 the mask is wider than a number the assembler takes there, and is made in `s[24:25]` first.
#   4. The share of a work-group holds 0 where a launch starts in the model; on a card it holds what a work-group that
#      is over left, and no kernel of another launch can put it to 0 for it. With `--lds BYTES` above 0, a prologue
#      puts the share to 0 in every wave of the launch itself, and the waves meet at a barrier.
#   5. A load answers later than the next instruction on a card: a read of the register before then has what was
#      there. In the model a load answers at once. After each `global_load_*` and each `flat_load_*` comes
#      `s_waitcnt vmcnt(0)`, and after each `s_load_*`, each `ds_read_*` and each `ds_*_rtn_*` comes
#      `s_waitcnt lgkmcnt(0)`, as the compiler puts them.
#   6. The second source of a VOP2 instruction of 32 bits is a vector register alone, as DTK's assembler takes it on
#      gfx928: neither a number nor an SGPR; and a VOP3 instruction takes no literal. Where a listing has a number or
#      an SGPR there (`v_add_u32_e32 v4, v1, 800`), it is made the first, for the instructions whose sources change
#      places; the compiler puts it first as well. What the listing says of the instruction is the same.
#
# The prologues write s[16:17], s[24:25], s20, v30 and v31 alone, above every register the listings use and above
# `s[10:11]`, which the code object reserves for the XNACK mask.
#
# Around the instructions comes what the compiler writes for a small kernel of HIP on gfx928 (hipcc -S): the kernel
# descriptor, which the assembler turns into the 64 bytes the loader reads (`workgroup_id_x` alone of the system SGPRs,
# in `s[6]`; the work-item id in X in `v0`; six user SGPRs, the private segment buffer and the kernarg segment
# pointer), and the block of metadata at the end, `.amdgpu_metadata`, which tells the runtime the kernel's name: the
# assembler makes no note of a kernel by itself. A kernel of HIP without an argument has four user SGPRs from the
# compiler, and its work-group id in `s[4]`: the six are kept for a kernel without one, as `State.entry` has the
# work-group id in `s[6]`; `s[4:5]` then holds the pointer of a segment of no byte, where the model has 0. The share
# is of the size given with `--lds`.
#
# With `--no-wait`, no `s_waitcnt` comes after a load: what a card makes of a load that nothing waits for is then
# what it leaves (`waits.batch`).
#
# Usage: python3 gen.py --high H -o out.s [--lanes N] [--lds BYTES] [--no-wait] [--fence "INSN; INSN"]
#                        [--set name=value ...] listing.s
#        `--set` gives the numbers that `{...}` in the listing stands for: `a`, `b`, `c`, `src`, `out`; `{high}` is `H`.
import argparse
import re
import sys

PAIR = re.compile(r"v\[(\d+):(\d+)\]")
GLOBAL = re.compile(r"^\s*global_\w+\s+(.*)$")
MOV_ZERO = re.compile(r"^\s*v_mov_b32_e32\s+v(\d+),\s*0\s*$")
# A VOP2 instruction of 32 bits with a vector register as its first source and a number or an SGPR as its second.
VOP2 = re.compile(r"^(v_[a-z0-9_]+_e32)\s+(v\d+),\s*([vs]\d+),\s*(-?(?:0x[0-9a-fA-F]+|\d+))$")
# The ones whose sources change places: the sum and the bit-wise ones.
COMMUTE = ("v_add_u32_e32", "v_min_u32_e32", "v_max_u32_e32", "v_and_b32_e32", "v_or_b32_e32", "v_xor_b32_e32")
EXPR_OK = re.compile(r"^[0-9a-z_+\-*/() ]+$")
FENCE = re.compile(r"^\s*\.fence\s+(\w+)\s*$")
LABEL = re.compile(r"^([A-Za-z_.$][\w.$]*):")
VREG = re.compile(r"\bv(\d+)\b")
# The instructions whose answer comes later than the next on a card, by the start of their mnemonic, and what waits
# for each. A scalar load is counted with the reads of the share (`lgkmcnt`), as the compiler waits for its kernarg:
# `vmcnt(0)` does not wait for it (DEVICE.md, section 1).
LATER = ((re.compile(r"^(global_|flat_)load"), "s_waitcnt vmcnt(0)"),
         (re.compile(r"^(global_|flat_)atomic_"), "s_waitcnt vmcnt(0)"),
         (re.compile(r"^s_.*load"), "s_waitcnt lgkmcnt(0)"),
         (re.compile(r"^ds_read"), "s_waitcnt lgkmcnt(0)"),
         (re.compile(r"^ds_.*_rtn"), "s_waitcnt lgkmcnt(0)"))

SAVE = 16  # where the prologue keeps EXEC: s[16:17]
WIDE = 24  # where the prologue keeps a mask of EXEC wider than a word, and VCC while the share is put to 0: s[24:25]
TARGET = "amdgcn-amd-amdhsa--gfx928:sramecc+"

# What the compiler of DTK writes for `__threadfence_system()` on gfx928 (DTK 26.04, dcc 25.10.0).
FENCE_SYSTEM = ["s_waitcnt vmcnt(0) lgkmcnt(0)", "buffer_wbinvl1_vol"]


def header(name):
    # The head of a code object of one kernel, as the compiler writes it.
    return ('\t.text\n\t.amdgcn_target "%s"\n\t.protected\t%s\n\t.globl\t%s\n'
            '\t.p2align\t8\n\t.type\t%s,@function\n%s:' % (TARGET, name, name, name, name))


def footer(name):
    return "\t.text\n.Lfunc_end_%s:\n\t.size\t%s, .Lfunc_end_%s-%s" % (name, name, name, name)


def descriptor(name, vgprs, lds, kernarg=0, sgprs=SAVE + 2):
    # What the compiler writes for a small kernel of HIP on gfx928 (hipcc -S) that takes an argument: the private
    # segment buffer in the first four user SGPRs and the kernarg segment pointer in the next two, of `kernarg` bytes;
    # `workgroup_id_x` alone of the system SGPRs, in `s[6]`; the work-item id in X in `v0`. A kernel without a private
    # segment has the buffer enabled all the same.
    return """	.section	.rodata,#alloc
	.p2align	6, 0x0
	.amdhsa_kernel %s
		.amdhsa_group_segment_fixed_size %d
		.amdhsa_private_segment_fixed_size 0
		.amdhsa_kernarg_size %d
		.amdhsa_user_sgpr_count 6
		.amdhsa_user_sgpr_private_segment_buffer 1
		.amdhsa_user_sgpr_dispatch_ptr 0
		.amdhsa_user_sgpr_queue_ptr 0
		.amdhsa_user_sgpr_kernarg_segment_ptr 1
		.amdhsa_user_sgpr_dispatch_id 0
		.amdhsa_user_sgpr_flat_scratch_init 0
		.amdhsa_user_sgpr_private_segment_size 0
		.amdhsa_uses_dynamic_stack 0
		.amdhsa_system_sgpr_private_segment_wavefront_offset 0
		.amdhsa_system_sgpr_workgroup_id_x 1
		.amdhsa_system_sgpr_workgroup_id_y 0
		.amdhsa_system_sgpr_workgroup_id_z 0
		.amdhsa_system_sgpr_workgroup_info 0
		.amdhsa_system_vgpr_workitem_id 0
		.amdhsa_next_free_vgpr %d
		.amdhsa_next_free_sgpr %d
		.amdhsa_reserve_flat_scratch 0
		.amdhsa_reserve_xnack_mask 1
		.amdhsa_float_round_mode_32 0
		.amdhsa_float_round_mode_16_64 0
		.amdhsa_float_denorm_mode_32 3
		.amdhsa_float_denorm_mode_16_64 3
		.amdhsa_dx10_clamp 1
		.amdhsa_ieee_mode 1
		.amdhsa_fp16_overflow 0
		.amdhsa_exception_fp_ieee_invalid_op 0
		.amdhsa_exception_fp_denorm_src 0
		.amdhsa_exception_fp_ieee_div_zero 0
		.amdhsa_exception_fp_ieee_overflow 0
		.amdhsa_exception_fp_ieee_underflow 0
		.amdhsa_exception_fp_ieee_inexact 0
		.amdhsa_exception_int_div_zero 0
	.end_amdhsa_kernel
""" % (name, lds, kernarg, vgprs, sgprs)


def metadata(name, vgprs, lds, kernarg=0, sgprs=SAVE + 2):
    # The block the compiler ends its assembly with, which the assembler packs into the note the runtime reads for the
    # kernel's name, its argument and its registers: of a kernel of HIP without launch bounds. The argument is a
    # pointer to device memory of `kernarg` bytes.
    if kernarg:
        args = ("  - .args:\n    - .address_space:  global\n      .offset:         0\n      .size:           %d\n"
                "      .value_kind:     global_buffer\n" % kernarg)
        align = 8
    else:
        args, align = "  - .args:           []\n", 4
    return """	.amdgpu_metadata
---
amdhsa.kernels:
%s    .fp64_status:    0
    .group_segment_fixed_size: %d
    .kernarg_segment_align: %d
    .kernarg_segment_size: %d
    .language:       OpenCL C
    .language_version:
      - 2
      - 0
    .max_flat_workgroup_size: 256
    .name:           %s
    .private_segment_fixed_size: 0
    .sgpr_count:     %d
    .sgpr_spill_count: 0
    .symbol:         %s.kd
    .uniform_work_group_size: 1
    .uses_dynamic_stack: false
    .vgpr_count:     %d
    .vgpr_spill_count: 0
    .wavefront_size: 64
amdhsa.target:   '%s'
amdhsa.version:
  - 1
  - 2
...

	.end_amdgpu_metadata
""" % (args, lds, align, kernarg, name, sgprs + 4, name, vgprs, TARGET)


def value(expr, numbers):
    # What `{...}` stands for: a number, or a sum, a difference or a product of those named.
    expr = expr.strip()
    if not EXPR_OK.match(expr):
        raise SystemExit("not an expression of numbers and names: {%s}" % expr)
    for word in re.findall(r"[a-z_]+", expr):
        if word not in numbers:
            raise SystemExit("no number given for {%s}" % expr)
    return eval(expr, {"__builtins__": {}}, dict(numbers))  # checked above: names, digits and + - * ( ) only


def lines(text):
    # The lines of a listing that are not comments, with the comment of a line taken off.
    for raw in text.split("\n"):
        if raw.lstrip().startswith((";", "#")):
            continue
        line = raw.split("//")[0].rstrip()
        if line.strip():
            yield line


def commute(s):
    # What DTK's assembler takes of a VOP2 instruction with a number as its second source: the number first, for the
    # instructions whose sources change places; for the others there is nothing to do but to say so.
    m = VOP2.match(s)
    if not m or m.group(4)[0] == "v":
        return s
    if m.group(1) not in COMMUTE:
        raise SystemExit("the assembler takes a vector register alone as the second source of a VOP2 instruction: %s" % s)
    return "%s\t%s, %s, %s" % (m.group(1), m.group(2), m.group(4), m.group(3))


def wait(s):
    # What the compiler puts after an instruction whose answer comes later than the next: nothing after the others.
    words = s.split()
    for pattern, insn in LATER:
        if words and pattern.match(words[0]):
            return "\t" + insn
    return None


def zeroing(lds):
    # What puts the share to 0 before the instructions of a launch: every lane below the count of the words writes 0
    # where its number says, 256 bytes apart, and the waves meet at a barrier. EXEC and VCC are as they were after it,
    # and `scc` says no.
    words = (lds + 3) // 4
    return [
        "\ts_mov_b64 s[24:25], vcc",
        "\ts_mov_b32 s20, %d" % words,
        "\tv_mbcnt_lo_u32_b32 v30, exec_lo, 0",
        "\tv_mbcnt_hi_u32_b32 v30, exec_hi, v30",
        "\tv_cmp_gt_u32_e32 vcc, s20, v30",
        "\ts_and_saveexec_b64 s[16:17], vcc",
        "\tv_lshlrev_b32_e32 v30, 2, v30",
        "\tv_xor_b32_e32 v31, v31, v31",
        "\ts_mov_b32 s20, 0",
        ".Lzero:",
        "\tds_write_b32 v30, v31",
        "\tv_add_u32_e32 v30, 256, v30",
        "\ts_add_u32 s20, s20, 1",
        "\ts_cmp_lt_u32 s20, %d" % ((words + 63) // 64),
        "\ts_cbranch_scc1 .Lzero",
        "\ts_waitcnt lgkmcnt(0)",
        "\ts_barrier",
        "\ts_or_b64 exec, exec, s[16:17]",
        "\ts_mov_b64 vcc, s[24:25]",
        "\ts_cmp_lt_u32 s20, s20",
    ]


def wrap(text, high, lanes, fence, numbers, waits=True):
    # The kernel's name, the lines before the listing's, and the listing's lines, changed as said above.
    name, highs, out = None, set(), list(lines(text))
    for line in out:
        m = LABEL.match(line.strip())
        if m and name is None:
            name = m.group(1)
        m = GLOBAL.match(line)
        if m:
            highs.update(int(b) for _, b in PAIR.findall(m.group(1)))
    if name is None:
        raise SystemExit("no label in the listing")
    body = []
    for line in out:
        s = line.strip()
        if s == name + ":":
            continue  # the kernel's own label: the header has it
        f = FENCE.match(line)
        if f:
            if f.group(1) != "system":
                raise SystemExit("a fence of a scope this does not know: %s" % s)
            body.extend("\t" + i for i in fence)
            continue
        for m in re.finditer(r"\{([^}]*)\}", s):
            s = s.replace(m.group(0), str(value(m.group(1), numbers)))
        s = commute(s)
        z = MOV_ZERO.match(s)
        if z and int(z.group(1)) in highs:
            s = "v_mov_b32_e32\tv%s, 0x%x" % (z.group(1), high)
        body.append(s if LABEL.match(s) else "\t" + s)
        w = wait(s) if waits else None
        if w:
            body.append(w)
    prologue = []
    if 0 < lanes < 64:
        if lanes <= 32:
            prologue.append("\ts_and_saveexec_b64 s[%d:%d], 0x%x" % (SAVE, SAVE + 1, (1 << lanes) - 1))
        else:
            # More lanes than a word has bits: the assembler takes no number wider than a word there, so the mask is
            # made in a pair of the prologue's own, and the kernel is said to use the registers up to it (26).
            prologue.extend([
                "\ts_mov_b32 s%d, -1" % WIDE, "\ts_mov_b32 s%d, 0x%x" % (WIDE + 1, (1 << (lanes - 32)) - 1),
                "\ts_and_saveexec_b64 s[%d:%d], s[%d:%d]" % (SAVE, SAVE + 1, WIDE, WIDE + 1)])
    prologue.extend("\tv_mov_b32_e32\tv%d, 0x%x" % (r, high) for r in sorted(highs))
    vgprs = 1 + max([int(n) for n in VREG.findall("\n".join(body))] + [0])
    return name, prologue, body, vgprs, 32 < lanes < 64


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("listing")
    ap.add_argument("-o", "--output", required=True)
    ap.add_argument("--high", type=lambda x: int(x, 0), required=True,
                    help="the device address of the word 0 of the model is HIGH * 2 ^ 32")
    ap.add_argument("--lanes", type=int, default=64, help="the lanes at work, from 0 on; 64 is all")
    ap.add_argument("--lds", type=int, default=0, help="the bytes of the share")
    ap.add_argument("--fence", default="; ".join(FENCE_SYSTEM), help="what a `.fence system` stands for")
    ap.add_argument("--no-wait", action="store_true", help="no `s_waitcnt` after a load")
    ap.add_argument("--set", action="append", default=[], help="name=a whole number, for a {...} of the listing")
    a = ap.parse_args()
    numbers = {}
    for kv in a.set:
        k, sep, v = kv.partition("=")
        if not sep or not re.match(r"^\d+$", v):
            raise SystemExit("--set takes name=a whole number: %s" % kv)
        numbers[k.strip()] = int(v)
    numbers["high"] = a.high  # what `{high}` stands for: no `--set` gives it
    if not 0 <= a.lanes <= 64:
        raise SystemExit("--lanes takes 0 to 64")
    if a.lds < 0 or a.lds % 4:
        raise SystemExit("--lds takes a multiple of 4")
    fence = [i.strip() for i in a.fence.split(";") if i.strip()]
    with open(a.listing, encoding="utf-8") as f:
        name, prologue, body, vgprs, wide = wrap(f.read(), a.high, a.lanes, fence, numbers, not a.no_wait)
    sgprs = SAVE + 2
    out = [header(name)]
    if a.lds or wide:
        if a.lds:
            out.append("\n; what the launch of the model has and a card has not: the share holds 0")
            out.extend(zeroing(a.lds))
        vgprs, sgprs = max(vgprs, 32), WIDE + 2
    if prologue:
        out.append("\n; what the launch of the model has and a wave of the card has not")
        out.extend(prologue)
    out.append("\n; the instructions of the listing")
    out.extend(body)
    out.append(descriptor(name, vgprs, a.lds, 0, sgprs))
    out.append(footer(name))
    out.append(metadata(name, vgprs, a.lds, 0, sgprs))
    with open(a.output, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(out) + "\n")
    print("%s: kernel %s, %d lines of prologue, %d of the listing, %d VGPRs, %d bytes of the share%s" % (
        a.output, name, len(prologue) + (len(zeroing(a.lds)) if a.lds else 0), len(body), vgprs, a.lds,
        ", without the waits" if a.no_wait else ""))


if __name__ == "__main__":
    sys.exit(main())
