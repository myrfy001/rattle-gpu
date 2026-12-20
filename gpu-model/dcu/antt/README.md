# Dcu: a model of a Hygon DCU compute device, in AnTT

`Dcu` is an AnTT library. It models what a compute device of a Hygon DCU promises a kernel: the instructions a wave
runs, what each makes the wave ask of the memory, two memories that answer, and how the waves of a launch interleave.
On top of it are kernels, the code of them, what the checker finds that the code does, and theorems about code in
general. This page says what is here and what each file claims. [`../CLAIM.md`](../CLAIM.md) says what is checked and
what is not, and where the model is a proposal rather than a description of a device.

```sh
cd gpu-model/dcu/antt && antt check --no-cache Dcu
```

The last line should read: 34 modules, 364 declarations admitted, none rejected. The one note the checker prints, of
`hlevel` in `Base.Event`, is of the way the `X86` library writes its `DecidableEq` instances too
(`eqSpace = ofDiscrete hlevel`). It is not a warning.

## How to read a declaration

Every declaration in `Dcu` is of one of three kinds.

- **A definition.** `Base`, `Insn`, `State`, `Exec` and `Memory` are definitions: the model itself. Nothing in them is
  claimed true of a device; they say what the model is.
- **A computed claim.** Its statement names fixed values and no variable, and its body is `refl` and nothing else.
  The checker evaluates both sides and finds them equal. For a launch, it runs every order of the waves, and every
  way the memory answers, up to the fuel in the claim, and compares the words left in memory with the words written
  in the claim. This is an exhaustive test of one kernel from one memory, not a proof about every kernel. `Examples`
  holds eighty-five; ten more in `Base.Word` are examples of the arithmetic, and two in `Theory` say that a code is
  the code of a program. A claim about a launch speaks of the runs that ended within the fuel, so beside each is a
  claim `-ends` saying that every run ended.
- **A proof.** Its body is a term that the checker checks against its type. It holds for everything its type
  quantifies over. `Theory` holds them. Five have `refl` for a body, as computed claims do, and are proofs by what
  they say: `vadd-code-to-code`, of every three places, and four lemmas of `Straight`.

A claim or a proof about code carries a line `unfolding …` under its signature: the definitions its check may
unfold. They are long, and are best taken from the checker: with the line missing, it refuses the declaration and
prints the line a trial run succeeded with.

## The model

| File | Declarations | What it holds |
|---|---|---|
| `Base/Word` | 38 | A 32-bit word as a number below `2 ^ 32` (`Word`), and its arithmetic, shifts, compares and masks, wrapping as the device's do. Four lemmas: `wrap` keeps a number below `2 ^ 32`, and is the identity below it |
| `Base/Event` | 7 | The two spaces a lane addresses (`vm`, device memory, and `lds`, the share); the scopes of a fence (`workgroup`, `system`); an atomic as a change of one word (`Atom`); and the requests of a wave (`Event`: `load`, `store`, `rmw`, `fence`, `arrive`, `leave`) with the type each answers (`Answer`) |
| `Base/Prog` | 9 | A wave's work as a program: `ret`, `stuck` (the model makes no claim what the wave does next), and `ask`. `Work` is work that ends in nothing: a kernel |
| `Insn/Insn` | 9 | The instruction set: 25 forms, 15 scalar and 10 vector, and their operands |
| `Insn/Arith` | 3 | What `v_alu`, a compare and a carry-out do to words |
| `State/State` | 14 | A wave: `pc`, `sgpr`, `vgpr`, `exec`, the lanes at work, `vcc`, `scc` and the phase of its barrier; and `entry`, the wave as a launch makes it |
| `Exec/Interp` | 13 | `meaning`: what each instruction makes the wave ask, and the wave as it is then; and `run`: a wave running a code for at most `fuel` instructions, until `s_endpgm` |
| `Memory/Mem` | 7 | The words of the two spaces (`Mem`); a write on its way (`Write`); `put`, `first` |
| `Memory/Waves` | 7 | A launch (`Launch`), and the barrier of a work-group: which wave waits where, and when the barrier opens |
| `Memory/Memory` | 1 | What a memory is: each way it may answer a request and what it is then, and each way it holds what was written once every wave has ended |
| `Memory/Interleave` | 4 | The interleaving memory: every request takes effect at once, for every wave, in the order of the turns |
| `Memory/Scoped` | 21 | The memory as the scopes make it, with what each wave has written and shown to no one, what each work-group has been shown, and what every wave has; and how, once every wave has ended, it lands what was still held back, in every order |
| `Memory/Running` | 11 | A launch at work on a memory: `next`, `beyond`, `levels`, `outcomes`, `all-ended`. `ended` says of a wave's work whether it came back from its kernel |

## The kernels

`Examples/Kernels` writes each kernel as what a wave asks of the memory, in order; the wave is the last argument.
`Examples/Code` writes the same kernel as code, by hand. Every wave runs the same code; `s[0]` holds the wave, `s[1]`
its work-group and `v[0]` of a lane the lane, as `State.entry` makes them. A place is a word in `Kernels` and a byte
address in `Code`: four bytes to a word, the address in `v[a] v[a + 1]`.

| Kernel | What it does | What it is there for |
|---|---|---|
| `vadd` | `c[i] = a[i] + b[i]`, lane by lane, and a fence of system scope | A kernel with no race. Its code is proved to be the kernel (`Theory.Vadd`) |
| `sb` | Each wave writes 1 to its own word, reads the other wave's, and stores what it read | The store-buffering test. The interleaving memory cannot let both read 0; the memory with scopes can. Its code is proved to be the kernel (`Theory.Sb`) |
| `lds-sum` | Each wave brings a word to the share; a barrier; wave 0 sums them | A barrier makes one wave's write seen by another. Proved as code for the waves 0 and 1 only by computation (`Examples.Programs`) |
| `lds-sum-racy` | The same without the barrier | A race in the share: 1 or 2 |
| `count` | Each wave adds 1 to a word of the share as an atomic; a barrier; wave 0 reports | An atomic and a barrier: the count is 2 |
| `count-racy` | The same without the barrier | A race: 1 or 2 |
| `plain` | One store, and the end of the kernel. No fence | What a wave still holds when its kernel ends lands all the same |
| `clash` | Each wave writes its own number to one word, and ends | Two writes held back to the end land in either order: a race is a race |
| `fetch` | Each wave adds 1 to a word of the share as an atomic, and writes the word it found to its own place | An atomic answers the word it found, not the word it left |
| `lost-code` | A move, then a load from the byte address 1, where no word lies | A wave that cannot go on is not one that has ended its kernel (`Theory.Lost`) |

## What is computed

Each claim of `Examples.Checked` runs a kernel on a launch of two waves from a memory that is empty or holds the
words described, and says what the waves leave. `within ss ts` says every one of `ss` is among `ts`; `alike ss ts`
says the same both ways. The words are those of the runs that ended within the fuel, so beside each claim stands a
claim `-ends` at the same fuel, saying that every run ended. Together they say that the launch ends there and leaves
those words and no others.

| Claim | Fuel | Says |
|---|---|---|
| `vadd-interleave`, `vadd-scoped` | 20, 30 | `vadd` with two lanes at work leaves `11 * (i + 1)` in each `c[i]`, and the memory with scopes leaves the same words |
| `sb-interleave`, `sb-scoped` | 20, 24 | `sb` leaves `[1, 0]`, `[0, 1]` or `[1, 1]` on the interleaving memory, and also `[0, 0]` on the memory with scopes |
| `lds-sum-interleave`, `lds-sum-scoped` | 30, 40 | The sum is 2 on both memories |
| `lds-racy-interleave`, `lds-racy-scoped` | 30, 40 | Without the barrier the sum is 1 or 2 |
| `count-interleave`, `count-scoped` | 20, 24 | The count is 2 on both memories |
| `plain-interleave`, `plain-scoped` | 8, 12 | The store lands, though no fence showed it |
| `clash-interleave`, `clash-scoped` | 8, 12 | Either write may land last |
| `fetch-interleave`, `fetch-scoped` | 30, 40 | One wave finds 0 and the other 1, in either order |
| `half-interleave-ends`, `half-interleave-shows`, `half-scoped-ends`, `half-scoped-shows` | 12 | A launch of which one wave has ended and the other is stuck for good does not end, and shows nothing |
| `none-ended` | 0 | `all-ended` counts the steps: with none to take, nothing has ended |

Each claim in the first eight rows has its `-ends` beside it (`sb-interleave-ends`, `sb-scoped-ends`, …), and
`vadd-ends` and `vadd-scoped-ends` with `vadd`.

`Examples.Compiled` says the same of the code of each kernel, `-ends` claims included, and beside it that the code
leaves what the kernel leaves (`vadd-code-scoped : alike (leaves … of the code) (leaves … of the kernel) ≡ true`).
`lost-code`, which has no kernel, is claimed only here: its launch does not end and shows nothing.

`Examples.Programs` runs the code of one wave, from the entry state, with the fuel that just suffices, and finds the
kernel: `run (count-code 600) 16 (entry 1 0 1) ≡ count 600 1`. It is for the waves 0 and 1, one lane at work, and the
places of the examples.

`Examples.Asks` does not run a kernel. It asks the memory with scopes for one request from a state made by hand, where
no kernel asks it: that a fence of work-group scope shows the wave's writes to its work-group (`wg-fence-shows`), that
a fence of system scope shows them to every wave (`system-fence-shows`), that what a work-group has been shown may
make its way to a wave of another work-group (`other-group-may-see`), and that an atomic shows what its wave wrote
first (`atomic-shows`).

## What is proved

`Theory` holds what holds for every code, every place and every fuel. It is checked, not computed.

- **`Words`.** Every operation of `Arith.alu` gives a word from two words.
- **`Interp`.** The interpreter, one instruction at a time. An instruction that asks nothing moves the wave to the
  state it gives (`run-pure`); one that asks shows its request, and the run goes on from where the instruction leaves
  the wave, not from where it found it (`run-ask`, `run-meaning`); `s_endpgm` ends the kernel (`run-end`); a load or a
  store of a wave with the one lane 0 at work is one request (`load-one`, `store-one`); a byte address that is four
  times a number names that word (`place-four`, `place-pair-four`).
- **`Launch`.** A kernel that is another kernel, wave by wave, begins alike and leaves alike, on any memory of the
  model. This carries a theorem about one wave's code to a whole launch.
- **`Straight`.** A straight-line program for one lane as a program of its own (`Stmt`: a move, the arithmetic of two
  registers or of a register and a scalar, a load, a store, and the fence). The theorem, `straight-cut`: the
  instruction set runs the code of such a program, for the one lane at work, exactly as the program says, **at every
  fuel**: the run is the program cut where the fuel ends. And `straight-unended`: the cut is never the end of the
  kernel. With fuel to spare the run is the program itself (`straight-from`, `run-straight`), and a launch of it
  leaves what the program leaves (`straight-leaves`). It holds wherever the wave is in the code and whatever the
  memory holds. Nothing here branches, and nothing here is for a lane but the lane 0.
- **`Lost`.** The code of `lost-code` is a program of two statements whose load names no word. So, from the second
  instruction on, the run is stuck, with any fuel left or none: the wave has not ended its kernel (`run-lost-code`,
  `ended-lost-code`).
- **`Vadd`.** The code of `vadd` is the kernel `vadd`, for the lane 0 of any wave, wherever the places stay below
  `2 ^ 30` and the words of memory are whatever they are (`run-vadd-code`); and a launch of the code leaves what a
  launch of the kernel leaves, on any memory of the model, for any number of waves (`vadd-code-leaves`).
- **`Sb`.** The same for `sb`, for the waves 0 and 1 (`run-sb-code`, `sb-code-leaves`). What it adds is a place made
  by a subtraction, which wraps past `2 ^ 32` for the wave 1 and comes back (`sb-minus`).

The theorems of `Vadd`, `Sb` and `Lost` stand on `Straight`: each states its kernel as a program of `Stmt`, finds
that the code of `Examples.Code` is the code of it (which is `refl`), and is left with the arithmetic of the places.

## Adding a kernel

1. Write the kernel in `Examples/Kernels`: what a wave asks, in order, with the wave for last argument.
2. Write its code in `Examples/Code`, in bytes. `Examples.Programs` will tell whether you have: a claim
   `run code fuel (entry w 0 1) ≡ kernel … w` is `refl` only if the code is the kernel.
3. Claim what a launch leaves in `Examples.Checked`, with `refl` for the body, and beside the claim that every run
   ends (`-ends`). Start from a neighbouring claim: its `unfolding` line, with the kernel's name at the end. Run the
   checker; if it refuses, it prints what is missing.
4. Claim the same of the code in `Examples.Compiled`, and that the code leaves what the kernel leaves.
5. Change the code in one place in `tests/negative.py`, and name the claims that must then be refused.
6. To prove the code rather than compute it, state the kernel as a program of `Stmt` in a module of `Theory`, as
   `Vadd` does. This works while the kernel is straight-line and for one lane.

The checker computes every interleaving, so the cost grows with the fuel: two waves and a fuel a few steps past what
the kernel needs is what the claims here use. A claim `-ends` says whether every run ended within the fuel; a run that
has not ended leaves nothing for the claim beside it to see.

## What this page does not say

What the model assumes of a device, which instruction forms nothing exercises, what the fuel bounds, and what the
negative tests found: [`../CLAIM.md`](../CLAIM.md). What is stated against the model and not proved:
[`../stated/README.md`](../stated/README.md).
