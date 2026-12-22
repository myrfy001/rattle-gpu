#!/bin/sh
# Makes the code objects: those of the probes by hand, one of each listing of the model, each listing once more
# without the waits after its loads, one of each listing of a single instruction, and that of the kernels of HIP as
# the compiler makes them. The runner runs this after it allocated the memory, with DCU_HIGH in the environment.
# The assembler of DTK makes a file of a kernel's own, with the kernel's places left to fill; the linker makes of it
# the code object the runtime loads, as the compiler does for a kernel of HIP. One line a kernel: `assembled`, or
# `REFUSED` and what the assembler or the linker said first (the whole of it is in obj/NAME.err). A kernel the build
# refuses has no code object: one of a build before would hold the address of a launch before.
#
# ASM names the folder of the listings (`../../asm`), where this folder is not beside it on the machine.
cd "$(dirname "$0")" || exit 1
ASM=${ASM:-../../asm}
mkdir -p obj out run
rm -f obj/*.co
CC="/opt/dtk/llvm/bin/clang -x assembler -target amdgcn-amd-amdhsa -mcpu=gfx928:sramecc+ -c"
if [ -x /opt/dtk/llvm/bin/ld.lld ]; then
	LD="/opt/dtk/llvm/bin/ld.lld -shared"
else
	LD="/opt/dtk/llvm/bin/clang -target amdgcn-amd-amdhsa -mcpu=gfx928:sramecc+ -nostdlib -shared"
fi
build() {
	if ! $CC "obj/$1.s" -o "obj/$1.o" 2> "obj/$1.err"; then echo "REFUSED $1"; head -n 8 "obj/$1.err"; return 1; fi
	if ! $LD -o "obj/$1.co" "obj/$1.o" 2> "obj/$1.err"; then echo "REFUSED $1 by the linker"; head -n 8 "obj/$1.err"; return 1; fi
	echo "assembled $1"
}
probes=$(python3 mkprobes.py obj) || exit 1
for p in $probes; do
	python3 mkprobe.py -o "obj/$p.s" --name "$p" --high "$DCU_HIGH" $(cat "obj/$p.args") "obj/$p.body" > /dev/null || exit 1
	build "$p"
done < /dev/null
while read -r n args; do
	[ -z "$n" ] && continue
	case "$n" in '#'*) continue ;; esac
	python3 gen.py --high "$DCU_HIGH" $args -o "obj/$n.s" "$ASM/$n.s" > /dev/null || exit 1
	build "$n"
	# The listing once more without the waits after the loads, for `waits.batch`: the kernel keeps the listing's name.
	python3 gen.py --high "$DCU_HIGH" --no-wait $args -o "obj/nowait-$n.s" "$ASM/$n.s" > /dev/null || exit 1
	build "nowait-$n"
done < listings.args
# The listings of one instruction each (`units.args`), once, for `units.batch` and `paths.batch`: where a listing has
# a wait of its own, its line there says `--no-wait`, and the wait that stands after its load is the listing's.
while read -r n args; do
	[ -z "$n" ] && continue
	case "$n" in '#'*) continue ;; esac
	python3 gen.py --high "$DCU_HIGH" $args -o "obj/$n.s" "$ASM/$n.s" > /dev/null || exit 1
	build "$n"
done < units.args
# What the compiler of DTK makes of the kernels of HIP (`kernels.hip`), compiled for the device alone. That comes as
# a bundle of clang whose part `hipv4-amdgcn-amd-amdhsa--gfx928` is the code object; `unbundle.py` takes it out, as
# the bundler of DTK makes a bundle of it again.
if [ -f kernels.hip ]; then
	/opt/dtk/bin/hipcc -O2 --offload-arch=gfx928 --offload-device-only -c kernels.hip -o obj/hip-outer.o > obj/hip.log 2>&1 \
		&& python3 -I -B unbundle.py obj/hip-outer.o hipv4-amdgcn-amd-amdhsa--gfx928 > obj/hip.co 2> obj/bundle.log \
		|| { echo "REFUSED hip: by the compiler or by the bundle"; head -n 8 obj/hip.log obj/bundle.log; }
	[ -s obj/hip.co ] && echo "assembled hip by the compiler"
	/opt/dtk/bin/hipcc -O2 --offload-arch=gfx928 -S --offload-device-only kernels.hip -o obj/hip.s > obj/hip-s.log 2>&1
fi
echo "$DCU_HIGH" > obj/high
exit 0
