# Wrap a kernel written by hand for a probe of the card, the way gen.py wraps a listing: the head, the kernel
# descriptor and the block of metadata the compiler writes for a small kernel of HIP on gfx928, and the body as it
# is, with `{high}` standing for the high word of the address of the word 0 of the model. The descriptor is the one
# of the listings, with a kernel argument of `--kernarg` bytes where the probe takes one, and the share of `--lds`.
#
# Usage: python3 mkprobe.py -o out.s --name NAME --high H [--kernarg BYTES] [--lds BYTES] body.s
#        `body.s` holds the instructions, from the kernel's own label on. Comments start with `;`.
import argparse
import re
import sys

from gen import descriptor, footer, header, lines, metadata

VREG = re.compile(r"\bv(\d+)\b")
SREG = re.compile(r"\bs(\d+)\b")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("body")
    ap.add_argument("-o", "--output", required=True)
    ap.add_argument("--name", required=True)
    ap.add_argument("--high", type=lambda x: int(x, 0), required=True,
                    help="the device address of the word 0 of the model is HIGH * 2 ^ 32")
    ap.add_argument("--kernarg", type=int, default=0)
    ap.add_argument("--lds", type=int, default=0)
    a = ap.parse_args()
    with open(a.body, encoding="utf-8") as f:
        text = "\n".join(l.rstrip().replace("{high}", "0x%x" % a.high) for l in lines(f.read()))
    body = [l for l in text.split("\n") if not l.strip().startswith(a.name + ":")]
    # The registers of the pairs count too: `s[16:17]` writes s17, `v[0:1]` writes v1.
    flat = re.sub(r"[sv]\[(\d+):(\d+)\]", lambda m: " ".join("%s%d" % (m.group(0)[0], int(n)) for n in m.groups()), text)
    vgprs = 1 + max([int(n) for n in VREG.findall(flat)] + [0])
    sgprs = max([int(n) for n in SREG.findall(flat)] + [17]) + 1
    out = [header(a.name), "\n; the probe"] + body + [
        descriptor(a.name, vgprs, a.lds, a.kernarg, sgprs), footer(a.name), metadata(a.name, vgprs, a.lds, a.kernarg, sgprs)]
    with open(a.output, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(out) + "\n")
    print("%s: kernel %s, %d lines, %d VGPRs, %d SGPRs" % (a.output, a.name, len(body), vgprs, sgprs))
    return 0


if __name__ == "__main__":
    sys.exit(main())
