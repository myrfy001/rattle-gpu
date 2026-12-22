#!/bin/sh
# The two batches apart from the count of `run.sh`, whose `OUTSIDE` on the card is the finding: `waits.batch`, the
# listings without the `s_waitcnt` after their loads, and `paths.batch`, the listings of one instruction each whose
# words the card leaves otherwise than the model allows (`units.py`, `APART`). `run.sh` made the runner. The batch
# builds the code objects again, for the address of this process.
#
# Usage: sh apart.sh
set -u
cd "$(dirname "$0")" || exit 1
export HIP_VISIBLE_DEVICES=${HIP_VISIBLE_DEVICES:-3}
./run/runner batch "sh build.sh" waits.batch paths.batch 2>&1 | grep -v '^assembled' | tee run/apart.out
