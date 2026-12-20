# What `Dcu` claims, and on what

`Dcu` is a formal model of a Hygon DCU compute device, written in AnTT, with kernels that are checked and proved
against it. The checker admits all of it: 34 modules, 364 declarations, none rejected. This page says what that
means, what the model takes for granted of a device, and what has not been established. Read it before relying on
anything under [`antt/`](antt/README.md).

> [!WARNING]
> Every statement here is a statement about the model. Nothing in this folder compares the model with a DCU: not
> with Hygon's ISA or DTK documentation, and not with a device. A theorem says what the model does with a code, not
> what a DCU does with it. The step from the model to the device is not made, and it is not begun.

## 1. What a statement here means

"Verified" is used for three different things under `antt/`, and for a fourth under [`stated/`](stated/README.md).

| Kind | Where | What stands behind it | What it holds for |
|---|---|---|---|
| Definition | `Base`, `Insn`, `State`, `Exec`, `Memory`, and the programs and kernels of `Examples` and `Theory` | Nothing. It says what the model is | — |
| Computed claim | 97 declarations: 85 in `Examples`, 10 in `Base.Word`, 2 in `Theory` | The checker evaluates both sides of a statement that names fixed values, and finds them equal | One kernel, one launch, one memory, one fuel |
| Theorem | the rest of `Theory` | A proof term the checker checks: `refl` for five of them | Everything its type quantifies over |
| Stated | `stated/`: 10 declarations | A hole. The checker admits the type with `--allow-holes` and refuses it without | Nothing may use them |

A **computed claim** about a launch is an exhaustive enumeration: the checker runs every order of the waves and
every way the memory may answer, up to the fuel in the claim, and compares the words left. It is a test that covers
every interleaving of one small launch, and nothing more.

What tells a theorem from a computed claim is the statement, not the proof term. Five theorems have `refl` for their
whole body, as computed claims do: `vadd-code-to-code`, which says of every three places that the code of `vadd` is
the code of its program, and four lemmas of [`Theory.Straight`](antt/Dcu/Theory/Straight.antt).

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
  and 1. The one exception is `vadd-code-lanes-64`, which runs one wave with 64 lanes.
- It is for the places and the input words written in it, and for a memory that is empty elsewhere.
- It is bounded by the fuel, which is a few steps past what the kernel needs. What the model would do with more
  steps is not asked.
- It is found by the checker's evaluator, which is trusted code.

For `vadd` the claims are proved at every place, every wave and every fuel instead ([`Theory.Vadd`](antt/Dcu/Theory/Vadd.antt)); for
`sb` at the waves 0 and 1 ([`Theory.Sb`](antt/Dcu/Theory/Sb.antt)). For the other kernels, that the code is the kernel is computed at
the places of the claims ([`Examples/Programs`](antt/Dcu/Examples/Programs.antt)) and stated for every place
([`stated`](stated/README.md)), not proved.

## 3. What the model takes for granted of a device

Each of these is a choice made in writing the model, from public descriptions of the GCN instruction set and of the
HIP memory model. None was checked against Hygon's documents or against hardware. Where a device differs, a theorem
here is still true of the model and may be false of the device.

**The instruction set** ([`Insn/Insn`](antt/Dcu/Insn/Insn.antt)) has 25 forms, for words alone.

- No floating point. No branch to an address in a register, no call and return, no indirect access to a register, no
  traps or exceptions, no scratch, no `M0`.
- Each instruction in the one form a kernel needs: a load of one word, a store of one word, an atomic of one word.
- A branch goes to an instruction by its index in the code. The code is a list, and where an index names no
  instruction the wave is `stuck`.
- Of the 25 forms, 7 are used by a theorem, 6 by computed claims only (`s-cmp`, `s-cbranch`, `s-branch`,
  `s-and-saveexec`, `s-barrier`, `v-atomic`), and 12 by nothing: `s-alu`, `s-add-u32`, `s-addc-u32`, `s-mov-b64`,
  `s-waitcnt`, `s-nop`, `s-load-dwordx2`, `v-add-co-u32`, `v-addc-co-u32`, `v-cmp`, `v-cndmask-b32`,
  `v-readfirstlane-b32`. The model gives the 12 a meaning, and no claim, theorem or negative test says whether it is
  the device's.

**What an instruction does** ([`Exec/Interp`](antt/Dcu/Exec/Interp.antt)).

- A load answers when it is asked. `s_waitcnt` changes nothing. There are no caches, no latency and no scoreboards.
- A vector instruction runs for each lane at work, the least first. Its load, store or atomic is one request a lane,
  so between two lanes' requests of one instruction the other waves may run.
- Registers are as many as an index names, and hold 0 until written. Scalar registers and vector registers are 32
  bits; EXEC and VCC are 64.
- Arithmetic wraps at `2 ^ 32`.

**What a launch makes of a wave** ([`State.entry`](antt/Dcu/State/State.antt)). `s[0]` holds the wave, `s[1]` its work-group and
`v[0]` of each lane the lane; the lanes `0` to `n - 1` are at work; nothing else was written. This is a contract with
the kernel. The code object's ABI names other registers for them, and nothing here relates the two: a compiler that
keeps to this convention is assumed, not modelled.

**Where the model makes no claim.** A wave that runs past its fuel, past the end of its code, or to a byte address at
which no word lies is `stuck`. Such a wave has not ended its kernel: a launch with one shows nothing and does not
end. The `half-*` and `lost-code-*` claims find it so, and [`Theory.Lost`](antt/Dcu/Theory/Lost.antt) proves it of a code.

**Memory** ([`Base/Event`](antt/Dcu/Base/Event.antt), [`Memory`](antt/Dcu/Memory)).

- Two spaces: device memory, which every work-group shares, and the share of one work-group. No flat, scratch,
  private or constant address space.
- Words of 32 bits. A word lies at a byte address divisible by 4 and nowhere else. An address is a number with no
  bound, every word exists, and one nothing wrote holds 0.
- An atomic takes effect at once for every wave and answers the word it found. So it is a strong one. What a DCU's
  relaxed atomic promises is not shown here.
- A fence shows what the wave wrote: to its work-group, or to every wave. A barrier is one request to come and one to
  go on; it opens when every wave of the work-group has come.
- Once every wave has ended its kernel, all that was written has landed: what a wave still held lands then, in every
  order. The memory is shown only then.

**How the waves run.** A step is one request of one wave, and at each step any wave may be the one to run. The model
does not say which waves share a compute unit, or how many run at once: every order is a run. No fairness is
assumed; a wave that is never given a turn is a run that does not end, and the `-ends` claims refuse it.

**The memory with scopes** ([`Memory/Scoped`](antt/Dcu/Memory/Scoped.antt)) is written to be weak. A write is its wave's own until a
fence or a barrier shows it; it may make its way by itself at any time or never; a reader may find another lane's
write that has not been shown. Whether it is weak enough for a DCU is not shown: that is [`scoped-covers`, a
hole](stated/README.md#scoped-covers). Until it is proved, a claim on `Scoped` is a claim about a model that may
forbid what a device allows.

**The code of the kernels** ([`Examples/Code`](antt/Dcu/Examples/Code.antt)) was written by hand, in the way a compiler for DTK
might write it. None of it is the output of DTK's compiler, and no verified compiler makes any of it.

## 4. The trusted base

What a theorem stands on, besides its proof:

1. **The AnTT checker**: its kernel and its evaluator. AnTT is unverified ([`antt/README.md`](../../antt/README.md#trusted-base)).
2. **The native arithmetic on `ℕ`** (`native-extensions: ["nat"]` in the project file). The checker answered with
   native code in the checks of about 1,300 kernel items of `Dcu` and of what it reaches. That code is trusted.
3. **The `X86` base library** (`X86.Init`, `X86.Base.Table`, `X86.Std`), mounted from `x86-model/`. `Dcu` uses its
   lists, tables and numbers. It does not use the x86 processor model.
4. **The definitions of the model.** Nothing checks them against a device.
5. **The entry-state convention and the hand-written code** of section 3.
6. **The negative tests**, whose mutations and expected refusals were chosen by hand.

The work was done on Windows, with a checker built from a port of AnTT to that platform. The port is in
[`antt/`](../../antt/README.md), beside this folder in the history of this repository, and is not part of Anthropic's
release. It is not audited, and the tree with it has not been built on any other system. `Dcu` is plain AnTT and does
not depend on it.

## 5. Validation

```sh
cd gpu-model/dcu/antt && antt check --no-cache Dcu                  # 34 modules, 364 declarations admitted, none rejected
cd gpu-model/dcu/stated && antt check --allow-holes --no-cache src  # exit 0: the ten holes
                           antt check --no-cache src                # exit 1: the same ten refused
cd gpu-model/dcu/tests && python -I negative.py                     # 54 of 54 mutations refused
```

### The negative tests

[`tests/negative.py`](tests/negative.py) changes the model in a copy, in one place, and requires that the checker
then refuse a claim or a theorem that stands on the change, elsewhere than in the file changed, and admit everything
again once the copy is as the tree. A mutation the checker accepts would be a theorem that says less than it seems
to, or a model that does not say what it seems to.

| Group | Mutations | What stands on them |
|---|---|---|
| The code of a kernel | 8 | `*-code-to-code`, which is `refl`, then the theorems about the kernel |
| What an instruction does, and the state | 10 | `Theory.Straight`, `Theory.Interp` |
| The fuel | 1 | `straight-cut` alone |
| The interleaving memory | 9 | the computed claims |
| The memory with scopes | 14 | the computed claims, `Examples.Asks` |
| How a launch runs | 6 | the computed claims |
| The barrier, and the words | 6 | the computed claims |

All 54 are refused where expected. They are a sample, chosen by hand after a look at what the claims covered; a
claim that refuses all of them may still say less than it seems to.

### What the validation found

Four things, each of which changed the model or the claims.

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
   | Scoped: an atomic does not show what its wave wrote first | `atomic-shows` |
   | Running: `all-ended` asks whether no wave waits for good | `none-ended` |
   | Running: the memory is shown though a wave has not ended | `half-interleave-ends`, `half-interleave-shows`, `lost-code-interleave-shows` |
   | Running: `done` is always true | `half-interleave-ends`, `half-scoped-ends` |

4. **The claims did not say that every run ends.** A claim `alike (leaves …) [ … ]` was true of a launch of which
   some orders never ended, as long as the orders that ended left the words listed. Only `vadd` had a claim to the
   contrary. Every kernel and memory has an `-ends` claim now, and three mutations in `negative.py` let some orders
   of a launch end and leave the others waiting for good. Two of them, a memory that never answers one store of
   `vadd` once another has landed (on each memory), are refused by the `-ends` claims and by nothing else; the
   third, a launch that stops answering once the first wave has ended, by those and by one claim more.

## 6. What is not established

- **That a DCU is as the model says.** Not the instruction meanings, not the memory, not the entry state, not that
  a kernel's writes have landed when it ends.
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

As a statement about the model, with the trusted base of section 4: the theorems of [`Theory`](antt/README.md#what-is-proved)
at every place, wave and fuel they name, and the computed claims at the launches they name. As a statement about a
Hygon DCU: nothing yet. The first step towards that is not more proofs here but a comparison of `Exec.Interp` and of
`Memory.Scoped` with Hygon's ISA and memory-model documentation, which this work did not have.
