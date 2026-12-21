# What `Dcu` claims, and on what

`Dcu` is a formal model of a GPU compute device, written in AnTT for the Hygon DCU K500SM, and kernels that are checked
and proved against it. Its instruction set is the integer part of gfx928, the instruction set of that card. The names
and the operands are what the tools of DTK print, and what each instruction does is what AMD's ISA manual for CDNA2
says of the instruction of that name: Hygon publishes no ISA manual that this work could find. Nothing in the model
was compared with a device. The checker admits all of it: 37 modules, 565 declarations, none rejected. This page says
what that means, what the model takes for granted of a device, and what has not been established. Read it before
relying on anything under [`antt/`](antt/README.md). [`SOURCES.md`](SOURCES.md) says where each part of the model is
taken from.

> [!WARNING]
> Every statement here is a statement about the model. The model is aimed at the K500SM, and its instructions have the
> names that the tools of DTK print for gfx928; but what each does was read from AMD's manual for another chip, the
> memory is taken from no document of Hygon's or of AMD's, and nothing in this folder compares the model with a DCU:
> not with Hygon's documentation, and not with a device. A theorem says what the model does with a code, not what a
> DCU does with it. The step from the model to the device is not made.

## 1. What a statement here means

"Verified" is used for three different things under `antt/`, and for a fourth under [`stated/`](stated/README.md).

| Kind | Where | What stands behind it | What it holds for |
|---|---|---|---|
| Definition | `Base`, `Insn`, `State`, `Exec`, `Memory`, and the kernels and programs of `Examples` and `Theory` | Nothing. It says what the model is | — |
| Computed claim | 215 declarations: 97 in `Examples.Checked`, 48 in `Examples.Compiled`, 19 in `Examples.Programs`, 14 in `Examples.Measures`, 14 in `Examples.Atoms`, 9 in `Examples.Asks`, 10 in `Base.Word`, 4 in `Theory` | The checker evaluates both sides of a statement that names fixed values, and finds them equal | One kernel, one launch, one memory, one fuel |
| Theorem | 117 declarations: 113 in `Theory`, 4 in `Base.Word` | A proof term the checker checks: `refl` for 44 of them | Everything its type quantifies over |
| Stated | `stated/`: 10 declarations | A hole. The checker admits the type with `--allow-holes` and refuses it without | Nothing may use them |

The 565 declarations the checker counts are the 215 and the 117, and 233 definitions and types.

A **computed claim** about a launch is an exhaustive enumeration: the checker runs every order of the waves and
every way the memory may answer, up to the fuel in the claim, and compares the words left. It is a test that covers
every interleaving of one small launch, and nothing more.

The claims are written with three measures, `within`, `alike` and `snap`, which are definitions like any other. Eight
claims of [`Examples.Measures`](antt/Dcu/Examples/Measures.antt) hold the first two to it on words that tell them apart:
`within [ [ 1 ] ] [ [ 2 ] ] ≡ false`, `alike [ [ 1 ] ] [ [ 1 ], [ 2 ] ] ≡ false`, and the like. A claim that `within`
finds true would find true were `within` to answer true always; these would not, and ten mutations of
[`tests/negative.py`](tests/negative.py) change the measures to make sure.

What tells a theorem from a computed claim is the statement, not the proof term. 44 theorems have `refl` for their
whole body, as computed claims do: `vadd-code-to-code`, which says of every three places that the code of `vadd` is the
code of its program; three lemmas of [`Theory.Straight`](antt/Dcu/Theory/Straight.antt) (`meaning-show`, `asked`,
`entry-src`); 31 lemmas of [`Theory.Interp`](antt/Dcu/Theory/Interp.antt), 24 of which restate what an instruction form
makes the wave ask, one what `s_mov_b64` reads from a pair of SGPRs, and six when a condition holds (`holds-*`); and
nine of [`Theory.Entry`](antt/Dcu/Theory/Entry.antt), which restate what the entry state holds.

A **theorem** holds for every code, every place and every fuel that its type names. What the theorems of `Dcu` say is
this: the interpreter runs the code of any straight-line program for one lane exactly as the program says, at every
fuel (`straight-cut`), and the cut is never the end of the kernel (`straight-unended`); from that, the code of
`vadd` and of `sb` is those kernels, for every wave and every place below `2 ^ 30`, and a launch of the code leaves
what a launch of the kernel leaves, on any memory of the model. [`antt/README.md`](antt/README.md#what-is-proved)
lists them.

## 2. The computed claims

Two claims stand to a kernel and a memory ([`Examples/Checked`](antt/Dcu/Examples/Checked.antt) for the kernel,
[`Examples/Compiled`](antt/Dcu/Examples/Compiled.antt) for its code).

- **`X-interleave`, `X-scoped`: which words the launch leaves.** `alike (leaves …) [ … ] ≡ true` says that every run
  that ended within the fuel left one of the lines listed, and that each line was left by some run.
- **`X-ends`: that every run ends.** `all-ended fuel (launch-of …) ≡ true` says that no run is still at work when the
  fuel runs out.

The first speaks only of the runs that ended, so on its own it would be true of a launch of which some orders never
end. That was so for every kernel but `vadd` until the `-ends` claims were added. A run that has ended stays where it
is, by the way `levels` is written, so the two claims together say: the launch ends there, and at every larger fuel,
and leaves those words and no others. That last step is by a definition and not by a lemma: nothing in `Theory` states
it as a theorem (see [`stated`](stated/README.md#4-the-store-buffering-test-at-every-fuel)).

What a claim does **not** say:

- It is for the launch in the claim: two waves of one work-group, with the lane 0 alone at work or with the lanes 0
  and 1; for `own` and `own-latest`, one wave with two lanes at work; for `share-apart`, `both-apart` and `held-*`,
  two waves in a work-group each. The one exception is `vadd-code-lanes-64`, which runs one wave with 64 lanes.
- It is for the places and the input words written in it, and for a memory that is empty elsewhere.
- It is bounded by the fuel, which is a few steps past what the kernel needs. What the model would do with more
  steps is not asked.
- It is found by the checker's evaluator, which is trusted code.

For `vadd` the claims are proved at every place, every wave and every fuel instead
([`Theory.Vadd`](antt/Dcu/Theory/Vadd.antt)); for `sb` at the waves 0 and 1 ([`Theory.Sb`](antt/Dcu/Theory/Sb.antt)).
For the other kernels, that the code is the kernel is computed at the places of the claims
([`Examples/Programs`](antt/Dcu/Examples/Programs.antt)) and stated for every place ([`stated`](stated/README.md)), not
proved.

## 3. What the model takes for granted of a device

The instruction set, the syntax and the layout of the registers at entry are taken from documents, which
[`SOURCES.md`](SOURCES.md) names; the memory is not taken from a document. None of it was checked against a device.
Where a device differs, a theorem here is still true of the model and may be false of the device.

**The instruction set** ([`Insn/Insn`](antt/Dcu/Insn/Insn.antt)) has 26 forms, for words alone. Each stands for one
instruction of gfx928, or for a family of instructions that do the same
([`SOURCES.md`, section 3](SOURCES.md#3-the-instructions-one-by-one)).

- No floating point. No branch to an address in a register, no call and return, no indirect access to a register, no
  traps or exceptions, no scratch, no `M0`.
- Each instruction in the one form a kernel needs: a load of one word, or of two in a row (`s-load-dwordx2`), a store
  of one word, an atomic of one word. No modifier (`glc`, `slc`, `sdwa`, `dpp`); no carry, compare or mask kept in a
  pair of SGPRs; and nothing done to 64 bits but `s-mov-b64` and `s-and-saveexec-b64`, which move them whole.
- A branch goes to an instruction by its index in the code. The code is a list, and where an index names no
  instruction the wave is `stuck`.
- Of the 26 forms, 6 are in a program that a theorem speaks of, the code of `vadd` and of `sb`: `s-endpgm`, `s-fence`,
  `v-alu`, `v-load-dword`, `v-mov-b32` and `v-store-dword`. 9 more are in a listing that only computed claims
  run: `s-alu`, `s-and-saveexec-b64`, `s-barrier`, `s-branch`, `s-cbranch`, `s-cmp`, `s-mov-b32`, `v-atomic` and
  `v-readfirstlane-b32`. And 11 are in no listing: `s-mul-i32`, `s-add-u32`, `s-addc-u32`, `s-mov-b64`, `s-waitcnt`,
  `s-nop`, `s-load-dwordx2`, `v-add-co-u32`, `v-addc-co-u32`, `v-cmp`, `v-cndmask-b32`. Every form is restated by a
  lemma of [`Theory.Interp`](antt/Dcu/Theory/Interp.antt), and each has a mutation in
  [`tests/negative.py`](tests/negative.py). For the 11 that no listing uses, that lemma is all that stands on the
  meaning ([section 5](#places-not-guarded)).
- The 26 forms read 64.9 % of the instruction lines of the gfx928 code there was at hand, and refuse the rest by name
  ([`SOURCES.md`, section 6](SOURCES.md#6-the-census)).

**What an instruction does** ([`Exec/Interp`](antt/Dcu/Exec/Interp.antt)).

- What an instruction does to words, to `scc`, to VCC and to EXEC is what AMD's ISA manual for CDNA2 says of the
  instruction of that name. That gfx928 does the same is an assumption
  ([`SOURCES.md`, section 4](SOURCES.md#4-what-is-an-assumption)).
- A load answers when it is asked. `s_waitcnt` changes nothing. There are no caches, no latency and no scoreboards.
- A vector instruction runs for each lane at work, the least first. Its load, store or atomic is one request a lane,
  so between two lanes' requests of one instruction the other waves may run. Two lanes of one instruction that write
  one word land in the order of the lanes, on the interleaving memory.
- Registers are as many as an index names, and hold 0 until written. Scalar registers and vector registers are 32
  bits; EXEC and VCC are 64.
- Arithmetic wraps at `2 ^ 32`.

**What a launch makes of a wave** ([`State.entry`](antt/Dcu/State/State.antt)). `s[6]` holds the number of the
work-group and `v[0]` of each lane the work-item id of the lane, as LLVM lays out the registers of a kernel and as
the kernel descriptors of the listings at hand enable them
([`SOURCES.md`, section 2](SOURCES.md#2-what-is-taken-from-where)).
The lane `l` of the wave `w` holds the work-item `64 * w + l`: the HSA manual assigns the work-items of a work-group
to its wavefronts so, and the runtime of DTK is taken to do the same. The lanes `0` to `n - 1` are at work, and
nothing else was written: `s[4:5]`, where the kernarg pointer would be, hold 0, as the model has no kernel arguments.
This is a contract with the kernel, read from documents and not from a device.

**Where the model makes no claim.** A wave that runs past its fuel, past the end of its code, or to a byte address at
which no word lies is `stuck`. Such a wave has not ended its kernel: a launch with one shows nothing and does not end.
The `half-*` and `lost-code-*` claims find it so, and [`Theory.Lost`](antt/Dcu/Theory/Lost.antt) proves it of a code.

**Memory** ([`Base/Event`](antt/Dcu/Base/Event.antt), [`Memory`](antt/Dcu/Memory)).

- Two spaces: device memory, which every work-group shares, and the share, one for each work-group. A wave reads and
  writes the share of its own work-group alone: what one work-group writes to its share, no wave of another
  work-group reads, on either memory (`share-apart-*`, `held-lds-apart-*`). No flat, scratch, private or constant
  address space.
- Words of 32 bits. A word lies at a byte address divisible by 4 and nowhere else. An address is a number with no
  bound, every word exists, and one nothing wrote holds 0.
- An atomic on the interleaving memory takes effect at once for every wave and answers the word it found.
- An atomic on the memory with scopes answers in three kinds of way. As one that first shows what its wave wrote to
  every wave, as a fence of system scope does: that is the effect of an atomic with release at system scope, which
  the relaxed atomic of a device does not have. As one that shows nothing of what its wave wrote, and finds the word
  as a load of its lane would. And as one that finds a write of another lane on its way to the place. The first way
  is kept beside the second because a write may make its way at any time, and so at that time: a kernel gets both
  from the model, and neither alone. `atomic-may-show` and `atomic-may-hold` refuse a model with one of the first two
  ways alone.
- A fence shows what the wave wrote: to its work-group, or to every wave. A barrier is one request to come and one to
  go on; it opens when every wave of the work-group has come, and shows what each wave's lanes wrote to the
  work-group. The ISA manual says of `s_barrier` that it waits on the waves that survive; of a wave that ended before
  the barrier the model says nothing.
- Once every wave has ended its kernel, all that was written has landed: what a wave still held lands then, at each
  place as the last word any one lane wrote there. The memory is shown only then.

**How the waves run.** A step is one request of one wave, and at each step any wave may be the one to run. The model
does not say which waves share a compute unit, or how many run at once: every order is a run. No fairness is
assumed; a wave that is never given a turn is a run that does not end, and the `-ends` claims refuse it.

**The memory with scopes** ([`Memory/Scoped`](antt/Dcu/Memory/Scoped.antt)) is written to be weak.

- A write is its lane's own until a fence or a barrier shows it to its work-group, and the work-group's until a fence
  of system scope shows it to every wave.
- It may make its way by itself at any time or never, a lane's oldest first. A reader may find a write of another
  lane that has not been shown; and in device memory, what another work-group has been shown.
- A lane reads first what it wrote last to the place, then the last word that any one lane of its work-group was
  shown there, and then what every wave has. A lane's writes to one place keep their order until they land, and it
  does not read its own older word back where it has written the place since.
- An atomic answers in the ways above.

Whether it is weak enough for a DCU is not shown: that is [`scoped-covers`, a hole](stated/README.md#scoped-covers).
It was found too strong three times by computation, and changed each time ([section 5](#what-the-validation-found));
once more it is, and is left as it is ([section 5](#places-not-guarded)). Until it is proved, a claim on `Scoped` is a
claim about a model that may forbid what a device allows.

**The code of the kernels** ([`Examples/Code`](antt/Dcu/Examples/Code.antt)) was read by
[`tests/gfx928.py`](tests/gfx928.py) out of the listings in [`asm/`](asm/), which were written by hand in the syntax
that the tools of DTK print. None is the output of DTK's compiler, none was assembled, and no verified compiler makes
any of it. [`tests/asmcheck.py`](tests/asmcheck.py) reads the listings again and holds the module to what they make.

## 4. The trusted base

What a theorem stands on, besides its proof:

1. **The AnTT checker**: its kernel and its evaluator. AnTT is unverified
   ([`antt/README.md`](../../antt/README.md#trusted-base)).
2. **The native arithmetic on `ℕ`** (`native-extensions: ["nat"]` in the project file). The checker answered with
   native code in the checks of 1,609 kernel items of `Dcu` and of what it reaches. That code is trusted.
3. **The `X86` base library** (`X86.Init`, `X86.Base.Table`, `X86.Std`), mounted from `x86-model/`. `Dcu` uses its
   lists, tables and numbers. It does not use the x86 processor model.
4. **The definitions of the model.** Nothing checks them against a device.
5. **The entry-state convention and the listings** of section 3.
6. **The readings.** What [`SOURCES.md`](SOURCES.md) says that the ISA manual, the LLVM guide, the HSA manual and the
   records of runs on the card say was read by the author of the model. Nothing in the tree checks a sentence of it
   against its document, and the records are not in the repository.
7. **The loader**, [`tests/gfx928.py`](tests/gfx928.py): a listing is what it makes of it. That it reads a line as the
   tools of DTK do is not checked against any compiler but by the listings it was written next to.
8. **The negative tests**: 175 mutations in [`tests/negative.py`](tests/negative.py), with the refusals expected of
   them, were chosen by the author of the claims; 16 changes in [`tests/auditprobe.py`](tests/auditprobe.py) were
   chosen by an audit.

The work was done on Windows, with a checker built from a port of AnTT to that platform. The port is in
[`antt/`](../../antt/README.md), beside this folder in the history of this repository, and is not part of Anthropic's
release. It is not audited, and the tree with it has not been built on any other system. `Dcu` is plain AnTT and does
not depend on it.

## 5. Validation

```sh
cd gpu-model/dcu/antt && antt check --no-cache Dcu               # 37 modules, 565 declarations admitted, none rejected
cd gpu-model/dcu/stated && antt check --allow-holes --no-cache src  # exit 0: the ten holes
                           antt check --no-cache src             # exit 1: the same ten refused
cd gpu-model/dcu/tests && python -I -B asmcheck.py               # 12 listings, 12 lists in the module: the same
                           python -I -B negative.py               # 175 of 175 mutations refused
                           python -I -B auditprobe.py . path/to/antt # 0 of 16 changes missed
```

### The negative tests

[`tests/negative.py`](tests/negative.py) changes the model in a copy, in one place, and requires that the checker
then refuse a claim or a theorem that stands on the change, elsewhere than in the file changed, and admit everything
again once the copy is as the tree. A mutation the checker accepts would be a theorem that says less than it seems
to, or a model that does not say what it seems to.

| Group | Mutations | What stands on them |
|---|---|---|
| The code of a kernel | 13 | `*-code-to-code`, `run-vadd-code`, `run-sb-code`, and the computed claims of the code |
| The requests a kernel makes | 12 | the computed claims of the kernels, and of their code |
| What an instruction does | 28 | the lemmas of `Theory.Interp` that restate it, `Theory.Straight`, the computed claims of one wave's run |
| What the arithmetic of each kind is, and what an access does | 28 | `alu-show`, `mul-show`, `nonzero-0`, `nonzero-1`, `v-add-co-show`, `barrier-show`, `load-lanes-at`, `atomic-lanes-at`, `place-four`, `lane-put-lane`, `src-scalar`, `Theory.Straight` |
| The fuel | 1 | `straight-cut` alone |
| What a wave enters with | 10 | `Theory.Entry`, `Theory.Straight`, `Theory.Interp`, the computed claims of one wave's run |
| What an atomic makes of a word | 11 | `Examples.Atoms`, `Theory.Words`, the computed claims |
| The interleaving memory | 11 | the computed claims |
| The memory with scopes | 36 | the computed claims, `Examples.Asks` |
| How a launch runs | 6 | the computed claims |
| The waves of a work-group, and their barrier | 4 | the computed claims |
| The words of the two memories | 5 | the computed claims, `Examples.Asks` |
| The measures of the claims | 10 | `Examples.Measures`, the computed claims |

All 175 are refused where expected. They are a sample: each was made up by the author of the claims, after a look at
what the claims covered. An audit made up sixteen changes of its own, and found fifteen of them noticed by nothing
([below](#what-the-validation-found)). Each is noticed now, and [`tests/auditprobe.py`](tests/auditprobe.py) repeats
them, in the audit's form; five of its entries are re-anchored to text that has changed since. A claim that refuses
all 175 and all 16 may still say less than it seems to.

### What the validation found

Seven things, each of which changed the model or the claims.

1. **The fuel.** A wave out of fuel is `stuck`, and so is a wave that cannot go on. Nothing said that such a wave
   had not ended its kernel; the memory took it for one only because `stuck` and `ret` happened to differ. The
   theorem about straight-line code is now stated at every fuel and says that the cut is never the end
   (`straight-cut`, `straight-unended`).

2. **Writes held back at the end of a kernel.** The memory with scopes let a write that a wave still held when its
   kernel ended never land. No claim noticed, because every kernel ended with a fence of system scope. The kernel
   `plain`, which writes and ends, found it. The model now lands all that was written, in every order (`clash`).

3. **Eight changes to the memories and to the running of a launch that nothing noticed.** A probe of 22 changes left
   these eight unrefused. Each has a claim or a theorem now.

   | The change | Refused now by |
   |---|---|
   | Interleave: an atomic answers the new word | `fetch-interleave` |
   | Scoped: a fence of work-group scope shows nothing | `wg-fence-shows` |
   | Scoped: what another work-group has been shown reaches no one | `other-group-may-see` |
   | Scoped: the memory at the end drops what was held back | `plain-scoped`, `clash-scoped`, `plain-code-scoped` |
   | Scoped: an atomic does not show what its wave wrote first | `atomic-may-show` |
   | Running: `all-ended` asks whether no wave waits for good | `none-ended` |
   | Running: the memory is shown though a wave has not ended | `half-interleave-ends`, `half-interleave-shows`, `lost-code-interleave-shows` |
   | Running: `done` is always true | `half-interleave-ends`, `half-scoped-ends` |

4. **The claims did not say that every run ends.** A claim `alike (leaves …) [ … ]` was true of a launch of which
   some orders never ended, as long as the orders that ended left the words listed. Only `vadd` had a claim to the
   contrary. Every kernel and memory has an `-ends` claim now, and three mutations in `negative.py` let some orders
   of a launch end and leave the others waiting for good. Two of them, a memory that never answers one store of
   `vadd` once another has landed (on each memory), are refused by the `-ends` claims and by nothing else; the
   third, a launch that stops answering once the first wave has ended, by those and by one claim more.

5. **The changes of an audit.** Sixteen, made up apart from `negative.py`; fifteen were noticed by nothing. Each has
   a claim or a lemma now, and `tests/auditprobe.py` finds none missed.

   | The change | Refused now by |
   |---|---|
   | `within` is always true | `within-apart`, `within-more`, `within-swapped`, `alike-apart`, `alike-one-way`, `alike-other-way` |
   | `s_cmp` compares the operands the other way round | `cmp-show`, `least-code-interleave`, `least-code-scoped` |
   | `s_and_saveexec_b64` does not save EXEC | `saveexec-show` |
   | `s_barrier` does not count the phase | `barrier-show`, `twice-code-scoped`, `twice-code-ends` |
   | `v_atomic` ignores the offset | `atomic-lanes-at`, `offset-code-interleave`, `offset-code-scoped` |
   | An atomic `sub` adds | `atoms-interleave`, `atoms-scoped`, `sub-takes`, `minus-borrows` |
   | Atomic `min` and `max` are swapped | `atoms-interleave`, `atoms-scoped`, `min-takes`, `max-takes` |
   | SCC is set when the wave enters | `entry-scc` |
   | EXEC is 1 when the wave enters, every lane still at work | `entry-exec`, `entry-marked` |
   | The store buffer is kept per wave, not per lane | `own-scoped` |
   | An atomic does not see other lanes' writes on their way | `atomic-way-may-show` |
   | A write that makes its way is shown to every wave, whatever its work-group | `sighting-may-see`, `sighting-stays` |
   | Other lanes of the same wave do not see a lane's write | `own-scoped` |
   | A lane reads what its work-group was shown before its own buffer | `in-turn-scoped`, `own-latest-scoped` |
   | A lane's held writes are no longer first in, first seen | `latest-scoped`, `in-turn-scoped`, `lds-sum-scoped`, `lds-racy-scoped` |
   | `snap` reads the share, not device memory | `snap-words`, `plain-code-scoped`, `own-code-interleave` |

6. **Three ways the memory with scopes was too strong**, found by computation while the audit's changes were being
   refused. Each is pinned by a kernel and its claims.

   - The share was one table for every work-group: a wave of one work-group read what another wrote to its share.
     There is a share for each now (`share-apart-*`, `both-apart-*`, `held-lds-apart-*`).
   - A lane's writes to one place did not keep their order: what it wrote last could land first, and a reader of the
     same wave could find its older word after finding its newer. They keep it now (`latest`, `in-turn`).
   - What a work-group had been shown of two lanes' writes to one place landed in one order only, and a reader saw
     one word only. So `scoped-covers` was false. Of two waves that write one word, come to a barrier and read it,
     the interleaving memory left the word as 1 or 2 with what the wave 0 read, `[ 1, 1 ]` among its lines; the
     memory with scopes left `[ 1, 2 ]` and `[ 2, 2 ]` only: the wave 0 could not read its own write and have it
     land last. Each lane's last word may land now, and may be read (`clash-read`).

7. **Three wrong meanings of the instructions, found by reading AMD's ISA manual against the model, and by no test.**
   The instructions on bits (`s_and_b32` to `s_ashr_i32`) left `scc` as it was, where the manual says they write
   whether their result is not 0; `s_and_saveexec_b64` left `scc` as it was, where the manual says it writes whether
   any lane is left at work; and `s_mul_i32` was taken as one of the instructions on bits, where the manual says it
   writes nothing to `scc`. Nothing noticed because no kernel and no lemma looked at `scc` after them. Each is
   stated now (`alu-show`, `saveexec-show`, `mul-show`, and `nonzero-0`, `nonzero-1` for the test of 0), and each has
   mutations in `negative.py`. [`SOURCES.md`](SOURCES.md#3-the-instructions-one-by-one) says this of each form.

### Places not guarded

These are known, and nothing in the tree refuses a change that makes them worse or better.

- **The 11 instruction forms that no listing uses.** What each does is restated by a lemma of `Theory.Interp`, and by
  nothing else: a mutation of `s_waitcnt` or of `s_nop` is refused by that lemma alone. A change to the interpreter
  and to its lemma together is refused by nothing.
- **The readings.** That the manual says of an instruction what `SOURCES.md` says is checked by nothing in the tree.
  A reading that is wrong makes the model wrong, and every lemma with it.
- **That the loader reads a line as the tools do.** It was written next to the listings of the records and reads
  20,111 of their lines; what it makes of a line was not compared with what a compiler or a device makes of it.
- **A lane reads the word its work-group was shown, and not what another work-group has put at the place since.**
  After a write to a place has been shown to its work-group and to no one else, a wave of another work-group may
  change the place, by an atomic or by a write that it shows to every wave. The lanes of the first work-group keep
  reading their work-group's word, and never the other's; and when their work-group's word is shown to every wave,
  it lands last. Found by computation for the atomic, on a state made by hand; those claims are not in the tree, and
  the case of a plain write was not computed. A device may show the other reading and the other landing, so here the
  model forbids what a device allows.
- **Two lanes' writes to one word in one instruction** land in the order of the lanes on the interleaving memory. A
  device may land them either way.
- **Every larger fuel** shows the same words, by the way `levels` is written and not by a lemma.
- **The negative tests** are 175 mutations of the author's and 16 of an audit's, not every change that could be
  made.

## 6. What is not established

- **That the K500SM is as the model says.** The model is aimed at that card and at gfx928, but what an instruction
  does is AMD's word for CDNA2, the memory is from no document, and nothing was compared with a device. That an
  instruction of gfx928 does what the instruction of the same name does on CDNA2 is an assumption
  ([`SOURCES.md`, section 4](SOURCES.md#4-what-is-an-assumption)).
- **That the listings are what DTK would write for the kernels.** They were written by hand, in the syntax the tools
  print; no output of DTK's compiler was at hand for these kernels, and none of the listings was assembled.
- **That a kernel with arguments is the model's kernel.** The model has no kernarg segment: a kernel of the model
  takes its places as constants of its code, where a kernel of HIP would read them through `s[4:5]`.
- **That the memory with scopes covers what a DCU may do** (`scoped-covers`), or that the interleaving memory and it
  leave the same words for a kernel with no race (`vadd-code-64-alike`).
- **That the code of `lds-sum`, `count` and their races is the kernel**, at any place but those of the claims. What it
  takes is a theorem about a branch, about a cut of EXEC, about a barrier and about an atomic: see
  [`stated`](stated/README.md#1-the-code-of-each-kernel-is-its-kernel).
- **That every run of a launch ends**, for any kernel, at every input. It is computed for the launches of the claims
  and proved for none. For `vadd` it is within reach: each wave's run is its program at every fuel past the length
  (`straight-from`), so every wave ends after as many requests as the program makes.
- **Anything for a lane but the lane 0 in a theorem**, and anything with a branch or a loop in a theorem.
- **Anything of floating point**, of the other address spaces, of latency, of occupancy.
- **Anything in Rattle.** No kernel is written in Rattle, compiled for a DCU and verified end to end; the model is
  not connected to Rattle's program logic; no verified backend emits DCU code. [`RATTLE.md`](../RATTLE.md) is a
  design note for that, and nothing in it is implemented.
- **That the model is efficient or scalable.** A launch is explored by enumerating every interleaving; two waves and
  a fuel of a few steps past the kernel are what the claims use.

## 7. What may be relied on, and how

As a statement about the model, with the trusted base of section 4: the theorems of
[`Theory`](antt/README.md#what-is-proved) at every place, wave and fuel they name, and the computed claims at the
launches they name. As a statement about a Hygon DCU: nothing yet. The target is fixed, the K500SM with gfx928, and
the instructions are read from AMD's manual for CDNA2. What is not begun is the comparison with the card: code that
DTK's compiler wrote for the kernels of the model, run on a device next to the model, and a memory model from Hygon.
