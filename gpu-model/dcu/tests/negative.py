# Negative tests for the DCU model. Each one changes the model in a copy of `Dcu`, in one place: the code of a kernel,
# what an instruction does, the fuel, what a memory answers, or how a launch runs. The checker must then refuse the
# claim or the theorem that speaks of it, and must admit everything again once the copy is as the tree. A mutation
# that the checker accepts would be a theorem that says less than it seems to, or a model that does not say what it
# seems to.
#
# A mutation counts as refused only where a claim or a theorem that stands on it is refused, in a file other than the
# one changed: so the changed declaration is one the checker admits, and it is what it means that something notices.
#
# Usage: python -I negative.py            (the checker is `antt` on PATH, or what the variable ANTT names)
import io, json, os, shutil, subprocess, sys, tempfile

tests_dir = os.path.dirname(os.path.abspath(__file__))
antt_dir = os.path.normpath(os.path.join(tests_dir, "..", "antt"))


def path(p):
    return os.path.abspath(p).replace("\\", "/")


CODE, INTERP, STATE = "Examples/Code.antt", "Exec/Interp.antt", "State/State.antt"
INTER, SCOPED, RUNNING, WAVES, MEM = ("Memory/Interleave.antt", "Memory/Scoped.antt", "Memory/Running.antt",
                                      "Memory/Waves.antt", "Memory/Mem.antt")

mutations = [
    # The code of a kernel. The theorem about the kernel stands on the code being the code of its program, which is
    # `refl`: so each of these is refused there first.
    (CODE, "sb: sub becomes add, and the other wave's place is 4 + 4 * w",
     [("  v-alu sub 3 (vreg 3) (vreg 0),\n", "  v-alu add 3 (vreg 3) (vreg 0),\n")],
     ["sb-code-to-code", "run-sb-code", "sb-code-leaves"]),
    (CODE, "sb: the second store stores 1, not the word read",
     [("  v-alu add 4 (vreg 0) (same (k 8)),\n  v-store-dword vm 4 0 (vreg 3),\n",
       "  v-alu add 4 (vreg 0) (same (k 8)),\n  v-store-dword vm 4 0 (vreg 2),\n")],
     ["sb-code-to-code", "run-sb-code", "sb-code-leaves"]),
    (CODE, "sb: the fence is gone",
     [("  v-alu add 4 (vreg 0) (same (k 8)),\n  v-store-dword vm 4 0 (vreg 3),\n  s-fence system,\n  s-endpgm ]",
       "  v-alu add 4 (vreg 0) (same (k 8)),\n  v-store-dword vm 4 0 (vreg 3),\n  s-endpgm ]")],
     ["sb-code-to-code", "run-sb-code", "sb-code-leaves"]),
    (CODE, "sb: the first store stores 0",
     [("  v-mov-b32 2 (same one),\n  v-store-dword vm 0 0 (vreg 2),\n",
       "  v-mov-b32 2 (same zero),\n  v-store-dword vm 0 0 (vreg 2),\n")],
     ["sb-code-to-code", "run-sb-code", "sb-code-leaves"]),
    (CODE, "sb: the shift makes 8 bytes to a word",
     [("  v-alu lshl 0 (vreg 0) (same (k 2)),\n  v-mov-b32 1 (same zero),\n",
       "  v-alu lshl 0 (vreg 0) (same (k 3)),\n  v-mov-b32 1 (same zero),\n")],
     ["sb-code-to-code", "run-sb-code", "sb-code-leaves"]),
    (CODE, "vadd: the second load loads from a again",
     [("  v-alu add 4 (vreg 1) (same (k (4 * (b - a)))),\n", "  v-alu add 4 (vreg 1) (same (k 0)),\n")],
     ["vadd-code-to-code", "run-vadd-code", "vadd-code-leaves"]),
    (CODE, "vadd: the store stores the first word, not the sum",
     [("  v-store-dword vm 6 0 (vreg 5),\n", "  v-store-dword vm 6 0 (vreg 3),\n")],
     ["vadd-code-to-code", "run-vadd-code", "vadd-code-leaves"]),
    (CODE, "vadd: the shift makes 8 bytes to a word",
     [("  v-alu lshl 1 (vreg 1) (same (k 2)),\n", "  v-alu lshl 1 (vreg 1) (same (k 3)),\n")],
     ["vadd-code-to-code", "run-vadd-code", "vadd-code-leaves"]),
    # What an instruction does. The theorem about every straight-line program (`Theory.Straight`, `straight-cut`) says of
    # each kind of instruction what the interpreter does with it for the one lane at work, and of the fuel what it cuts;
    # so each of these is refused there, whatever kernel is written.
    (INTERP, "v_alu takes the operands the other way round",
     [("alu op (vsrc s a l) (vsrc s b l)) s))", "alu op (vsrc s b l) (vsrc s a l)) s))")],
     ["meaning-alu-rr", "meaning-alu-rs"]),
    (INTERP, "v_mov writes the next register",
     [("lanes-put n (λ l. vsrc s a l) s))", "lanes-put (suc n) (λ l. vsrc s a l) s))")],
     ["meaning-mov"]),
    (INTERP, "an instruction that asks nothing does not move the wave on",
     [("onward s = record s { pc = suc s.pc }", "onward s = record s { pc = s.pc }")],
     ["straight-cut"]),
    (INTERP, "s_fence asks nothing",
     [("meaning (s-fence scope) s = do\n  request (fence scope)\n  pure (onward s)",
       "meaning (s-fence scope) s = pure (onward s)")],
     ["meaning-show"]),
    (INTERP, "the run goes on from where the wave was, not from where the instruction left it",
     [("  t ← meaning i s\n  go t\n", "  t ← meaning i s\n  go s\n")],
     ["step-at-pure", "step-at-ask", "step-at-meaning"]),
    (INTERP, "s_endpgm does not end the kernel",
     [("ends (s-endpgm) = true", "ends (s-endpgm) = false")],
     ["run-end", "straight-cut"]),
    (STATE, "the two words of an address are taken the other way round",
     [("address s a off l = pair (lane s l (suc a)) (lane s l a) + off",
       "address s a off l = pair (lane s l a) (lane s l (suc a)) + off")],
     ["straight-cut"]),
    (STATE, "a word lies one past where it does: the word at 4 * x is x + 1",
     [("then some (x / 4) else none", "then some ((x + 4) / 4) else none")],
     ["place-four", "place-pair-four"]),
    (STATE, "a write to v[n] of a lane lands in the next register",
     [("put-lane l n v s = record s { vgpr = set s.vgpr (l, n) v }",
       "put-lane l n v s = record s { vgpr = set s.vgpr (l, suc n) v }")],
     ["lane-put-lane", "rel-put"]),
    (STATE, "a constant source reads 0",
     [("src s (k v) = v\n", "src s (k v) = 0\n")],
     ["src-scalar"]),
    # The fuel. The theorems about the kernels say what a run gives with fuel to spare; the first of these says nothing
    # was known of a run with none left, which the memory would have taken for a wave that had ended its kernel.
    (INTERP, "a wave that ran out of fuel has ended its kernel, quietly",
     [("run code zero s = stuck", "run code zero s = pure tt")],
     ["straight-cut"]),
    # The interleaving memory. What it answers is what the computed claims of `Examples.Checked` and
    # `Examples.Compiled` run it for.
    (INTER, "a store lands nowhere",
     [("i-ask L a (store l sp x v) s = some (tt, record s { mem = put sp x v s.mem })",
       "i-ask L a (store l sp x v) s = some (tt, s)")],
     ["plain-interleave", "sb-interleave"]),
    (INTER, "a load answers 0",
     [("i-ask L a (load l sp x) s = some (get (words sp s.mem) x, s)",
       "i-ask L a (load l sp x) s = some (0, s)")],
     ["sb-interleave", "vadd-interleave"]),
    (INTER, "a fence is refused",
     [("i-ask L a (fence scope) s = some (tt, s)", "i-ask L a (fence scope) s = none")],
     ["vadd-ends", "fetch-interleave"]),
    (INTER, "the memory shows nothing at the end",
     [("    image = λ s. [ s.mem ];", "    image = λ s. [];")],
     ["plain-interleave", "vadd-scoped"]),
    (INTER, "the barrier never opens",
     [("  i-came L a k s (w, true) = record s { barrier = opens L k a w }",
       "  i-came L a k s (w, true) = record s { barrier = w }")],
     ["lds-sum-interleave", "count-interleave"]),
    (INTER, "a wave may leave a barrier it never came to",
     [("i-ask L a (leave k) s = if get s.barrier.passed a == suc k then some (tt, s) else none",
       "i-ask L a (leave k) s = some (tt, s)")],
     ["lds-sum-interleave", "count-interleave"]),
    (INTER, "an atomic adds nothing",
     [("    some (old, record s { mem = put sp x (applied op old) s.mem })",
       "    some (old, s)")],
     ["count-interleave", "fetch-interleave"]),
    (INTER, "an atomic answers the new word, not the old",
     [("    some (old, record s { mem = put sp x (applied op old) s.mem })",
       "    some (applied op old, record s { mem = put sp x (applied op old) s.mem })")],
     ["fetch-interleave"]),
    # A memory that lets some orders of the waves end and leaves the others waiting for good: the runs that end leave
    # what they always did, so only the claims `-ends` notice. In `vadd` the lane 0 of the wave 1 stores 715 and that
    # of the wave 0 stores 11.
    (INTER, "the store of 715 is never answered once 11 has landed: the orders of `vadd` that store that way round do not end",
     [("  i-ask L a (store l sp x v) s = some (tt, record s { mem = put sp x v s.mem })",
       "  i-ask L a (store l sp x v) s =\n"
       "    if v == 715 then (if get s.mem.vm 100 == 11 then none else some (tt, record s { mem = put sp x v s.mem }))\n"
       "    else some (tt, record s { mem = put sp x v s.mem })")],
     ["vadd-ends", "vadd-code-ends"]),
    # The memory with scopes. `Examples.Asks` asks of it what no kernel asks; the kernels `plain`, `clash` and `fetch`
    # are there for the writes it holds back to the end and for what an atomic answers.
    (SCOPED, "a fence of system scope shows nothing",
     [("  s-ask L a (fence system) s = [ (tt, publish L a (show L a s)) ]", "  s-ask L a (fence system) s = [ (tt, s) ]")],
     ["system-fence-shows", "sb-scoped"]),
    (SCOPED, "a fence of system scope shows the wave's writes to its work-group only",
     [("  s-ask L a (fence system) s = [ (tt, publish L a (show L a s)) ]", "  s-ask L a (fence system) s = [ (tt, show L a s) ]")],
     ["system-fence-shows", "vadd-scoped"]),
    (SCOPED, "a fence of work-group scope shows nothing",
     [("  s-ask L a (fence workgroup) s = [ (tt, show L a s) ]", "  s-ask L a (fence workgroup) s = [ (tt, s) ]")],
     ["wg-fence-shows"]),
    (SCOPED, "a barrier that opens shows nothing",
     [("  s-came L a k s (w, true) = List.foldl (λ t c. show L c t) (record s { barrier = opens L k a w }) (mates L a)",
       "  s-came L a k s (w, true) = record s { barrier = opens L k a w }")],
     ["lds-sum-scoped"]),
    (SCOPED, "no write makes its way by itself: a load finds only what it is shown",
     [("    List.flatMap (λ d. List.flatMap (λ c. if d == a && c == l then [] else\n"
       "      List.map (λ p. (p.0, departed L a d c p.1 p.2 s)) (departures sp x (get s.buf (d, c)))) (get s.pend d)) L.waves",
       "    []")],
     ["sb-scoped", "lds-racy-scoped"]),
    (SCOPED, "what another work-group has been shown goes to no one: a load does not find it",
     [("  logged L a sp x s = List.flatMap (λ d. elim (first sp x (get s.gimg (L.group d))) [\n"
       "    none ↦ []\n"
       "    | some v ↦ [ (v, publish L a (publish L d s)) ] ]) (others L a)",
       "  logged L a sp x s = []")],
     ["other-group-may-see"]),
    (SCOPED, "a store is shown to its work-group at once",
     [("  s-ask L a (store l sp x v) s = [ (tt, keep a l (record { lane = l; space = sp; at = x; val = v }) s) ]",
       "  s-ask L a (store l sp x v) s = [ (tt, show L a (keep a l (record { lane = l; space = sp; at = x; val = v }) s)) ]")],
     ["sb-scoped"]),
    (SCOPED, "a wave's own write is not the first thing its lane reads",
     [("  s-read L a l sp x s =\n    elim (first sp x (get s.buf (a, l))) [\n      some v ↦ v\n      | none ↦",
       "  s-read L a l sp x s =\n    elim (none) [\n      some v ↦ v\n      | none ↦")],
     ["lds-sum-scoped", "lds-racy-scoped"]),
    (SCOPED, "an atomic does not show what the wave wrote first",
     [("    let shown = publish L a (show L a s) in", "    let shown = s in")],
     ["atomic-shows"]),
    (SCOPED, "an atomic answers the new word, not the old",
     [("    (old, record shown { glob = put sp x (applied op old) shown.glob })",
       "    (applied op old, record shown { glob = put sp x (applied op old) shown.glob })")],
     ["fetch-scoped"]),
    (SCOPED, "the memory at the end drops what was still held back",
     [("    combines (List.flatMap (λ a. held a s) L.waves ++ List.flatMap (λ d. get s.gimg (L.group d)) (firsts L.waves)) s.glob",
       "    [ s.glob ]")],
     ["plain-scoped", "clash-scoped", "plain-code-scoped"]),
    (SCOPED, "a write a wave still holds when its kernel ends may never land",
     [("combines ws m = List.map (λ os. List.foldl (λ n w. put w.space w.at w.val n) m os) (orders ws)",
       "combines [] m = [ m ]\ncombines (w ∷ ws) m = combines ws m ++ List.map (λ n. put w.space w.at w.val n) (combines ws m)")],
     ["plain-scoped", "clash-scoped", "plain-code-scoped"]),
    (SCOPED, "the writes still held back land in one order only",
     [("orders (w ∷ ws) = List.flatMap (λ os. inserts w os) (orders ws)",
       "orders (w ∷ ws) = List.map (λ os. w ∷ os) (orders ws)")],
     ["clash-scoped"]),
    (SCOPED, "the store of 715 is never answered once 11 has landed, as above on the memory with scopes",
     [("  s-ask L a (store l sp x v) s = [ (tt, keep a l (record { lane = l; space = sp; at = x; val = v }) s) ]",
       "  s-ask L a (store l sp x v) s =\n"
       "    if v == 715 && get s.glob.vm 100 == 11 then [] else\n"
       "    [ (tt, keep a l (record { lane = l; space = sp; at = x; val = v }) s) ]")],
     ["vadd-scoped-ends", "vadd-code-scoped-ends"]),
    # How a launch runs. A wave that cannot go on is not one that has ended its kernel: `Examples.Checked` and
    # `Examples.Compiled` launch one such wave beside one that has ended, and `Theory.Lost` proves a run stuck.
    (RUNNING, "where no wave can go on, the memory is shown though a wave has not ended",
     [("  halt s = if done s then List.map (λ m. inl m) (M.image s.mem) else [ inr s ]",
       "  halt s = List.map (λ m. inl m) (M.image s.mem)")],
     ["half-interleave-ends", "half-interleave-shows", "lost-code-interleave-shows"]),
    (RUNNING, "a wave that cannot go on counts as having ended its kernel",
     [("ended stuck = false", "ended stuck = true")],
     ["half-interleave-ends", "half-scoped-shows"]),
    (RUNNING, "a wave that asks is as one that has ended its kernel, for `done`",
     [("  done s = List.all s.launch.waves (λ a. ended (get s.work a))", "  done s = true")],
     ["half-interleave-ends", "half-scoped-ends"]),
    (RUNNING, "`all-ended` asks whether no wave waits for good, not whether every run has ended",
     [("  all-ended fuel s = List.all (levels fuel [ inr s ]) (λ r. elim r [ inl _ ↦ true | inr _ ↦ false ])",
       "  all-ended fuel s = List.all (levels fuel [ inr s ]) (λ r. elim r [ inl _ ↦ true | inr t ↦ done t ])")],
     ["none-ended"]),
    (RUNNING, "a request a wave makes changes nothing of its work",
     [("ask e k ↦ List.map (λ p. record s { mem = p.1; work = set s.work a (k p.0) }) (M.ask s.launch a e s.mem) ]",
       "ask e k ↦ List.map (λ p. record s { mem = p.1 }) (M.ask s.launch a e s.mem) ]")],
     ["vadd-ends", "vadd-interleave"]),
    (RUNNING, "the launch stops answering a wave once the first wave has ended its kernel: the orders in which that wave ends first do not end",
     [("ask e k ↦ List.map (λ p. record s { mem = p.1; work = set s.work a (k p.0) }) (M.ask s.launch a e s.mem) ]",
       "ask e k ↦ if elim s.launch.waves [ [] ↦ false | b ∷ _ ↦ ended (get s.work b) ] then [] else\n"
       "      List.map (λ p. record s { mem = p.1; work = set s.work a (k p.0) }) (M.ask s.launch a e s.mem) ]")],
     ["sb-interleave-ends", "plain-interleave-ends", "vadd-ends"]),
    # The waves of a work-group, and their barrier.
    (WAVES, "the barrier opens as soon as one wave of the work-group has come",
     [("    (w, all-wait L k a w)", "    (w, get w.waiting a == some k)")],
     ["lds-sum-interleave", "count-interleave", "lds-sum-scoped", "count-scoped"]),
    (WAVES, "a wave that passes a barrier stays in its phase",
     [("passed = set c.passed w (suc k) }) b (mates L a)", "passed = c.passed }) b (mates L a)")],
     ["lds-sum-interleave", "count-interleave"]),
    (WAVES, "the work-group of a wave is the wave alone",
     [("  mates L a = List.filter (λ b. L.group b == L.group a) L.waves",
       "  mates L a = List.filter (λ b. b == a) L.waves")],
     ["lds-sum-interleave", "count-scoped"]),
    # The words of the two memories.
    (MEM, "a write to the share lands in device memory",
     [("put lds x v m = record m { lds = set m.lds x v }", "put lds x v m = record m { vm = set m.vm x v }")],
     ["lds-sum-interleave", "count-interleave", "fetch-interleave"]),
    (MEM, "the words of device memory are the share's",
     [("words vm m = m.vm", "words vm m = m.lds")],
     ["vadd-interleave", "system-fence-shows"]),
    (MEM, "no write is found where it was written: `first` finds nothing",
     [("first s x (w ∷ rest) = if w.space == s && w.at == x then some w.val else first s x rest",
       "first s x (w ∷ rest) = first s x rest")],
     ["wg-fence-shows", "other-group-may-see", "lds-sum-scoped"]),
]


def run(exe, lib):
    # From the folder of the copy, with the copy for the target: as `antt check Dcu` does in the tree, the checker then
    # checks the copy and what it reaches of its mounts, and not each mount whole.
    p = subprocess.run([exe, "check", "--no-cache", "Dcu"], cwd=lib, env=dict(os.environ, TERM="dumb"), capture_output=True,
                       text=True, encoding="utf-8", errors="replace")
    out = [l for l in (p.stdout + p.stderr).splitlines() if l.strip()]
    refused = []
    for l in out:
        if ".antt:" in l and " in `" in l:
            at, name = l.split(".antt:")[0].replace("\\", "/") + ".antt", l.split(" in `")[1].split("`")[0]
            if "declaration(s)" not in l and (at, name) not in refused:
                refused.append((at, name))
    last = [l for l in out if "library checked together" in l]
    return p.returncode, refused, (last[-1] if last else (out[-1] if out else ""))


def tail(summary):
    # What the checker summed up, from the word `library` on where it says so.
    i = summary.find("library `")
    return summary[i:][-150:] if i >= 0 else summary[-150:]


def main():
    # The titles carry characters that a console of the system's code page cannot print.
    sys.stdout.reconfigure(errors="replace")
    exe = os.environ.get("ANTT", "antt")
    tmp = tempfile.mkdtemp(prefix="dcu-negative-")
    lib, src = os.path.join(tmp, "antt"), os.path.join(tmp, "src")
    ok = True
    try:
        shutil.copytree(os.path.join(antt_dir, "Dcu"), os.path.join(lib, "Dcu"))
        os.makedirs(src)
        io.open(os.path.join(src, "Lib.antt"), "w", encoding="utf-8", newline="").write("")
        project = json.load(io.open(os.path.join(antt_dir, "antt-project.json"), encoding="utf-8"))
        for name in ("X86", "std", "native"):
            project["mounts"][name] = path(os.path.join(antt_dir, project["mounts"][name]))
        io.open(os.path.join(lib, "antt-project.json"), "w", encoding="utf-8", newline="").write(
            json.dumps(project, indent=2) + "\n")
        io.open(os.path.join(tmp, "antt-project.json"), "w", encoding="utf-8", newline="").write(json.dumps({
            "name": "Negative", "src": "src",
            "mounts": {"Dcu": path(lib), "X86": project["mounts"]["X86"], "std": project["mounts"]["std"],
                       "native": project["mounts"]["native"]},
            "native-extensions": project["native-extensions"]}, indent=2) + "\n")
        originals = {f: io.open(os.path.join(lib, "Dcu", f), encoding="utf-8", newline="").read()
                     for f in {m[0] for m in mutations}}
        rc, refused, summary = run(exe, lib)
        print("as the tree: exit=%d %s" % (rc, tail(summary)))
        ok = rc == 0
        caught_n = 0
        for f, title, edits, expected in mutations:
            text = originals[f]
            for a, b in edits:
                if text.count(a) != 1:
                    print("CANNOT APPLY  %s: %d occurrences of %r" % (title, text.count(a), a[:50]))
                    ok = False
                    break
                text = text.replace(a, b)
            else:
                io.open(os.path.join(lib, "Dcu", f), "w", encoding="utf-8", newline="").write(text)
                rc, refused, summary = run(exe, lib)
                names = [n for _, n in refused]
                # Caught where a claim or a theorem is refused, and with nothing refused in the file that was changed.
                caught = (rc != 0 and any(n in names for n in expected)
                          and not any(at == "Dcu/" + f for at, _ in refused))
                ok = ok and caught
                caught_n = caught_n + (1 if caught else 0)
                others = [n for n in names if n not in expected]
                if not caught:
                    print("      refused: %s" % (", ".join(("%s (in the file changed)" % n) if at == "Dcu/" + f else n
                                                           for at, n in refused) or "nothing"))
                print("%s  %s\n      exit=%d; refused where expected: %s; besides, %d more (computed claims, and what stands on these)" % (
                    "REFUSED " if caught else "ACCEPTED", title, rc,
                    ", ".join([n for n in names if n in expected]) or "none", len(others)))
                io.open(os.path.join(lib, "Dcu", f), "w", encoding="utf-8", newline="").write(originals[f])
        rc, refused, summary = run(exe, lib)
        ok = ok and rc == 0
        print("restored: exit=%d %s" % (rc, tail(summary)))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("%d of %d mutations refused; the tree%s checks clean" % (
        caught_n, len(mutations), "" if ok else " does not"))
    print("ALL GOOD" if ok else "SOMETHING WRONG")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
