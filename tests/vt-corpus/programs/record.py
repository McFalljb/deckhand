"""Records what real programs print, for the terminal tests: record.py FOLDER, on Linux with vim, less, top and zsh.

Each runs in a home of its own that is made here and removed at the end, at 80 by 24 cells of 8 by 16 pixels, and is
typed to. Nothing answers it, so what it asks its terminal is in the recording. The user's and the machine's name
are replaced by others as long as they are.
"""
import fcntl
import os
import pty
import pwd
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import time

QUIET = 0.4  # seconds without output: it waits to be typed to
CODE = "".join(
    f"/// Says how far row {n} is.\nfn row_{n}(seen: &mut Vec<u32>, name: &str) -> Option<usize> {{\n"
    f"    let far = {n * 37 % 101} + name.len(); // tab\there, \u65e5\u672c\u8a9e, \U0001f469\u200d\U0001f467, e\u0301\n"
    f"    seen.push(0x{n:04x});\n    if far > {n} {{ Some(far) }} else {{ None }}\n}}\n\n"
    for n in range(60)
)
VIMRC = """set nocompatible termguicolors number mouse=a incsearch hlsearch laststatus=2 title ruler showcmd
filetype plugin indent on
syntax on
"""
ZSHRC = """PROMPT=$'%{\\e]133;A\\a%}%F{green}%~%f %B%#%b %{\\e]133;B\\a%}'
RPROMPT='%F{8}[%?]%f'
preexec() { print -n '\\e]133;C\\a'; print -n "\\e]2;$1\\a" }
precmd() { print -n "\\e]133;D;$?\\a"; print -n "\\e]7;file://localhost$PWD\\a" }
autoload -Uz compinit && compinit -D
zstyle ':completion:*' menu select
zstyle ':completion:*' list-colors 'di=1;34:*.rs=33'
bindkey -e
"""
ESC, CTRL_R, UP, LEFT = "\x1b", "\x12", "\x1b[A", "\x1b[D"
PROGRAMS = {
    "vim": (
        ["vim", "-n", "-i", "NONE", "-u", "vimrc", "code.rs"],
        ["\x06", "\x06", "gg", "/row_1\r", "n", "ihello \u65e5\u672c " + ESC, "3dd", "u", ":split\r", "\x17j", "\x04", "\x05", "V5jy", ESC, "G", "P", ":%s/far/near/g\r", "\x02", "zz", ":q!\r", ":qa!\r"],
    ),
    "less": (["less", "-R", "-N", "code.rs"], [" ", " ", "b", "/Some\r", "n", "N", "G", "g", "j", "j", "k", "-S\r", "F", "\x03", "h\r", "q", "q"]),
    "top": (["top", "-d", "0.3", "-p", "PIDS"], ["z", "x", "1", "c", "V", "t", "m", "M", "h", "q", "q"]),
    "zsh": (
        ["zsh", "-d", "-i"],
        ["ls --color=always\r", "cat co\t\r", "echo one two" + LEFT * 7 + "and \x05 three\r", CTRL_R + "ec", "\r", "for n in 1 2 3; do\r", "echo $n\r", "done\r", "cd so\t\t\t", "\r", "\r", "false\r", UP + UP, "\x15", "print -P '%F{red}red%f'\x0c", "\r", "exit\r"],
    ),
}


def record(argv, keys, home):
    pid, terminal = pty.fork()
    if pid == 0:
        os.chdir(home)
        env = {"HOME": home, "ZDOTDIR": home, "PATH": "/usr/bin:/bin", "TERM": "xterm-256color", "COLORTERM": "truecolor", "LANG": "C.UTF-8", "SHELL": "/bin/sh"}
        signal.alarm(60)  # it ends by itself, whatever becomes of this program
        os.execvpe(argv[0], argv, env)
    fcntl.ioctl(terminal, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 640, 384))
    out, keys, since = b"", list(keys), time.monotonic()
    try:
        while True:
            if select.select([terminal], [], [], 0.05)[0]:
                try:
                    piece = os.read(terminal, 65536)
                except OSError:  # it has ended
                    return out
                if not piece:
                    return out
                out += piece
                since = time.monotonic() if argv[0] != "top" else since
            elif time.monotonic() - since > QUIET:
                if not keys:
                    raise SystemExit(f"{argv[0]} doesn't end: {out[-300:]}")
                os.write(terminal, keys.pop(0).encode())
                since = time.monotonic()
    finally:
        os.close(terminal)
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        os.waitpid(pid, 0)


def main(folder):
    real = {pwd.getpwuid(os.getuid()).pw_name: "somebody", socket.gethostname(): "machine"}
    home = tempfile.mkdtemp(prefix="vt-", dir="/tmp")
    asleep = []
    try:
        os.makedirs(f"{home}/some folder/inner")
        os.makedirs(f"{home}/sources")
        for name, text in (("code.rs", CODE), ("vimrc", VIMRC), (".zshrc", ZSHRC), ("sources/one.txt", "1\n")):
            with open(f"{home}/{name}", "w") as f:
                f.write(text)
        asleep = [subprocess.Popen(["sleep", "50"]) for _ in range(5)]
        for name, (argv, keys) in PROGRAMS.items():
            argv = [",".join(str(it.pid) for it in asleep) if it == "PIDS" else it for it in argv]
            out = record(argv, keys, home)
            for theirs, ours in real.items():
                out = out.replace(theirs.encode(), (ours * len(theirs))[: len(theirs)].encode())
                assert theirs[:5].encode() not in out, f"{name}: {theirs[:5]} is still in it"
            with open(f"{folder}/{name}.bin", "wb") as f:
                f.write(out)
            print(f"{name}: {len(out)} bytes")
    finally:
        for it in asleep:
            it.kill()
            it.wait()
        shutil.rmtree(home)


main(sys.argv[1])
