# Takes one part out of a bundle of clang (the file `__CLANG_OFFLOAD_BUNDLE__` begins), on the way the bundler of DTK
# does not take: a part is its place, its size, the length of its name and its name, each 64 bits, and the part that
# a name names is what lies at its place. The output is the part alone, as bytes.
#
# Usage: python3 -I -B unbundle.py FILE NAME_OF_THE_PART > OUT
import struct
import sys

MAGIC = b"__CLANG_OFFLOAD_BUNDLE__"


def part(data, name):
    # The bytes of the part called `name`, or None.
    i = 0
    while True:
        i = data.find(name, i)
        if i < 24:
            return None
        size, length = struct.unpack_from("<QQ", data, i - 16)
        if length == len(name):
            at, = struct.unpack_from("<Q", data, i - 24)
            return data[at:at + size]
        i += 1


def main():
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    data = open(sys.argv[1], "rb").read()
    if not data.startswith(MAGIC):
        print("%s is not a bundle of clang" % sys.argv[1], file=sys.stderr)
        return 1
    got = part(data, sys.argv[2].encode())
    if got is None:
        print("%s has no part called %s" % (sys.argv[1], sys.argv[2]), file=sys.stderr)
        return 1
    sys.stdout.buffer.write(got)
    return 0


if __name__ == "__main__":
    sys.exit(main())
