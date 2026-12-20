#!/usr/bin/env python3
# Copyright 2026
# SPDX-License-Identifier: Apache-2.0

# Written for the Windows checkout of this repository.

"""Make a checkout of this repository usable on Windows.

Four things stop a plain `git checkout` here, and this script fixes each:

1. Git's `core.protectNTFS` makes it refuse to write a path whose last component is a
   legacy DOS device name, such as `antt/crates/antt-refiner/src/con.rs`. Since Windows 11
   these names are ordinary, so the script turns the protection off for this repository
   alone. That also stops git from refusing a path with an alternate data stream, so do
   not fetch from a remote that you do not trust.
2. A few tracked files have a `*` in their name, which no Windows file system can hold.
   They are left out of the working tree. Their content stays in git.
3. Over a thousand tracked paths are symbolic links. Without the right to create links,
   git writes each as a small text file holding the link's target. The script replaces
   every one with a copy of its target.
4. Git for Windows ends text files with CRLF by default (`core.autocrlf`). AnTT's reader and
   the shell scripts here want LF, as on Linux. The script turns that off for this
   repository and writes each file again with LF. Nothing but the line ends changes.

The copies and the paths that are left out are marked skip-worktree, so that git reports
a clean tree and commits nothing of them. A copy does not follow later edits of its
target: after a pull that changes a file under `antt/lib`, `antt/port` or
`antt/third_party`, run the script again.

It also fills the role of `x86-model/env.sh` on Windows: the AnTT projects there mount
their libraries through `x86-model/antt.lib`, which `env.sh` makes a link. Here it is a
copy of `antt/lib`.

Run it from anywhere, with the Python that `python` starts:

    python tools/windows/setup_checkout.py

It is safe to run again. It changes no tracked content and commits nothing, and it
writes over no file whose content you changed.
"""

import filecmp
import hashlib
import os
import shutil
import subprocess
import sys

# Characters that no name of a Windows file may hold.
BAD = set('*?"<>|')

# The limit of links to follow: a chain this long is a cycle.
CHAIN = 40


def git(root, *args, data=None):
    done = subprocess.run(["git", "-C", root, *args], input=data, capture_output=True)
    if done.returncode != 0:
        raise SystemExit(
            "git {} failed:\n{}".format(
                " ".join(args), done.stderr.decode("utf-8", "replace")
            )
        )
    return done.stdout


def setting(root, name):
    """A git setting, or None when it is not set."""
    done = subprocess.run(["git", "-C", root, "config", "--get", name], capture_output=True)
    return done.stdout.decode().strip() if done.returncode == 0 else None


def tracked(root):
    """(mode, digest, path) of each tracked path, with git's forward slashes."""
    rows = []
    for entry in git(root, "ls-files", "-s", "-z").split(b"\0"):
        if not entry:
            continue
        meta, path = entry.split(b"\t", 1)
        mode, digest, _stage = meta.split(b" ")
        try:
            name = path.decode("utf-8")
        except UnicodeDecodeError:
            continue
        rows.append((mode.decode(), digest.decode(), name))
    return rows


def blob_digest(form, data):
    """The digest that git gives to a blob holding these bytes, in git's object `form`."""
    return hashlib.new(form, b"blob %d\0" % len(data) + data).hexdigest()


def write_again(root, paths):
    """Let git write the files again from the index, and note their new size and time.

    Git's record of a file counts the bytes it had when git wrote it. A file rewritten
    behind git's back is held as changed until git itself writes it, however equal its
    content is.
    """
    if paths:
        git(
            root, "checkout-index", "--force", "--index", "-z", "--stdin",
            data=b"\0".join(paths) + b"\0",
        )


def lf_again(root, form, rows):
    """Write again with LF each tracked file that git ended with CRLF.

    Returns how many git wrote and how many the script wrote. A file whose content is what
    git holds is written by git, which notes its new size. One that was edited since is
    rewritten here, line ends alone.
    """
    digests = {path.encode("utf-8"): digest for _mode, digest, path in rows}
    by_git, by_hand = [], 0
    for entry in git(root, "ls-files", "--eol", "-z").split(b"\0"):
        if not entry:
            continue
        ends, path = entry.split(b"\t", 1)
        # `i/lf` is the line end in git, `w/crlf` the one in the working tree.
        if not ends.startswith(b"i/lf") or b"w/crlf" not in ends:
            continue
        try:
            name = os.path.join(root, path.decode("utf-8"))
        except UnicodeDecodeError:
            continue
        if not os.path.isfile(name):
            continue
        with open(name, "rb") as held:
            text = held.read()
        if b"\r\n" not in text:
            continue
        text = text.replace(b"\r\n", b"\n")
        if blob_digest(form, text) == digests.get(path):
            by_git.append(path)
        else:
            with open(name, "wb") as held:
                held.write(text)
            by_hand += 1
    write_again(root, by_git)
    return len(by_git), by_hand


def blobs(root, digests):
    """The content of each blob, by digest."""
    asked = "".join(digest + "\n" for digest in digests).encode()
    out = git(root, "cat-file", "--batch", data=asked)
    bodies, at = {}, 0
    while at < len(out):
        end = out.index(b"\n", at)
        digest, _kind, size = out[at:end].split(b" ")
        size = int(size)
        bodies[digest.decode()] = out[end + 1 : end + 1 + size]
        at = end + 1 + size + 1
    return bodies


def copy(source, target):
    """Copy, unless the target holds the same already."""
    if os.path.isfile(target) and filecmp.cmp(source, target, shallow=False):
        return
    os.makedirs(os.path.dirname(target), exist_ok=True)
    shutil.copyfile(source, target)


def copy_tree(source, target):
    """Copy a folder, unless the target holds the same already."""
    if os.path.isfile(target):
        os.remove(target)
    for here, _folders, names in os.walk(source):
        room = os.path.join(target, os.path.relpath(here, source))
        os.makedirs(room, exist_ok=True)
        for name in names:
            copy(os.path.join(here, name), os.path.join(room, name))


def materialize(root, rows):
    """Replace each link with a copy of what it names."""
    linked = [(digest, path) for mode, digest, path in rows if mode == "120000"]
    targets = blobs(root, [digest for digest, _path in linked])
    links = {}
    for digest, path in linked:
        # A link's blob holds the path it names.
        links[os.path.normpath(os.path.join(root, path))] = targets[digest].decode(
            "utf-8"
        ).rstrip("\n")
    if not links:
        return [], [], []

    def named(path):
        """The path with every link in it replaced by what the link names."""
        for _ in range(CHAIN):
            best = None
            for link in links:
                if (path == link or path.startswith(link + os.sep)) and (
                    best is None or len(link) > len(best)
                ):
                    best = link
            if best is None:
                return path
            path = os.path.normpath(
                os.path.join(os.path.dirname(best), links[best]) + path[len(best) :]
            )
        raise SystemExit("a chain of {} links starts at {}".format(CHAIN, path))

    files, folders, missing = [], [], []
    for link in links:
        target = named(link)
        if os.path.isfile(target):
            files.append((link, target))
        elif os.path.isdir(target):
            folders.append((link, target))
        else:
            missing.append((link, target))

    # A file comes first: a folder's copy has to hold the files, not their stubs.
    for link, target in files:
        if os.path.isdir(link):
            shutil.rmtree(link)
        copy(target, link)
    for link, target in folders:
        copy_tree(target, link)
    return files, folders, missing


def notes_stale(root, form, rows):
    """Count the files that git holds as changed, and that it can write again unchanged.

    Each holds by now what the index holds, and only git's record of its size or time is
    old. Nothing is written over a file whose content differs from the index.
    """
    listed = git(root, "status", "--porcelain", "-z").split(b"\0")
    held = {entry[3:] for entry in listed if entry}
    differs = set(git(root, "diff", "--name-only", "-z").split(b"\0")) - {b""}
    digests = {path.encode("utf-8"): digest for _mode, digest, path in rows}
    stale = []
    for path in sorted(held - differs):
        try:
            name = os.path.join(root, path.decode("utf-8"))
        except UnicodeDecodeError:
            continue
        if not os.path.isfile(name):
            continue
        with open(name, "rb") as file:
            text = file.read()
        if blob_digest(form, text) == digests.get(path):
            stale.append(path)
    write_again(root, stale)
    return len(stale)


def keep_out_of_status(root, paths):
    """Tell git to trust the index for these paths, and not to look at the tree."""
    if paths:
        git(
            root, "update-index", "--skip-worktree", "-z", "--stdin",
            data=b"\0".join(path.encode("utf-8") for path in paths) + b"\0",
        )


def main():
    try:
        root = git(os.getcwd(), "rev-parse", "--show-toplevel").decode().strip()
    except SystemExit:
        raise SystemExit("run this inside the repository")
    git(root, "config", "core.protectNTFS", "false")
    # A sparse checkout takes the skip-worktree bits for its own, so it stays off. Its
    # command writes that to the per-worktree config, where it wins over the rest.
    git(root, "config", "core.sparseCheckout", "false")
    if setting(root, "extensions.worktreeConfig") == "true":
        git(root, "config", "--worktree", "core.sparseCheckout", "false")
    # Git ends text with CRLF on Windows by default. That goes before anything is copied.
    git(root, "config", "core.autocrlf", "false")

    rows = tracked(root)
    form = git(root, "rev-parse", "--show-object-format").decode().strip()
    left_out = [
        path for _mode, _digest, path in rows if BAD & set(os.path.basename(path))
    ]
    by_git, by_hand = lf_again(root, form, rows)
    files, folders, missing = materialize(root, rows)
    stale = notes_stale(root, form, rows)
    keep_out_of_status(
        root, [path for mode, _digest, path in rows if mode == "120000"] + left_out
    )

    print("{}: {} links are now copies of files, {} of folders".format(
        root, len(files), len(folders)))
    if by_git or by_hand:
        print("{} files are written again with LF by git, {} by this script".format(
            by_git, by_hand))
    if stale:
        print("{} unchanged files are written again, to update git's record of them".format(
            stale))
    if left_out:
        print("{} paths are left out, since Windows cannot hold their names:".format(
            len(left_out)))
        for path in left_out:
            print("  " + path)
    # A link to a path that is left out names nothing here, which is no surprise.
    missing = [
        (link, target) for link, target in missing
        if not BAD & set(os.path.basename(target))
    ]
    if missing:
        print("{} links name nothing that is on disk:".format(len(missing)))
        for link, target in missing:
            print("  {} -> {}".format(os.path.relpath(link, root), target))
        return 1

    # What `x86-model/env.sh` links to ANTT_HOME/lib is a copy of the repository's own.
    copy_tree(os.path.join(root, "antt", "lib"), os.path.join(root, "x86-model", "antt.lib"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
