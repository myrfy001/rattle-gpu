#!/bin/sh
# On a machine with a K500SM and DTK 26.04, in a folder that holds the files of this folder: makes the runner, and
# runs the batch files in one process, as the code objects hold the address of the memory of the process that built
# them. HCU 3 alone is used, by HIP_VISIBLE_DEVICES: set the variable to the device that is idle. Each kernel prints
# what the card left, and how many times, with `within` or `OUTSIDE` for what the model allows (`DEVICE.md`, in the
# folder above); the last line of a batch counts. Then what the two probes of the entry wrote.
#
# Usage: sh run.sh            with the listings at ../../asm, or ASM=<folder of the listings> sh run.sh
set -u
cd "$(dirname "$0")" || exit 1
mkdir -p obj out run
export HIP_VISIBLE_DEVICES=${HIP_VISIBLE_DEVICES:-3}
echo "== build the runner"
/opt/dtk/bin/hipcc -O2 --offload-arch=gfx928 runner.cu -o run/runner > obj/runner.log 2>&1
echo "rc $? errors: $(grep -c ' error' obj/runner.log)"
echo "== the batches"
./run/runner batch "sh build.sh" listings.batch dirty.batch probes.batch units.batch hip.batch 2>&1 | grep -v '^assembled' | tee run/batches.out
echo "== the entry, 128 threads to a block"
[ -f out/entry.txt ] && python3 -I -B entrycheck.py out/entry.txt 128 | tee run/entry-128.out
echo "== the entry, 100 threads to a block"
[ -f out/entry100.txt ] && python3 -I -B entrycheck.py out/entry100.txt 100 | tee run/entry-100.out
