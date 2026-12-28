#!/usr/bin/env python3
"""The scene runner with disposable programs only. Run with python3 -B tests/scenes_test.py."""
import contextlib
import ctypes
import errno
import hashlib
import io
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import scenes


class Selection(unittest.TestCase):
    def setUp(self):
        self.args = SimpleNamespace(names=[], changed=None, area=None, required=False, pr_smoke=False,
                                    ci=True, shard=None)

    def test_repeated_special_areas_accumulate(self):
        data = "@unit | | | | a b\n@core | | | | c\n@unit | | | | d\n"
        with patch("builtins.open", return_value=io.StringIO(data)):
            _, special = scenes.load()
        self.assertEqual(special, {"@unit": ["a", "b", "d"], "@core": ["c"]})

    def test_pr_smoke_and_file_classification_maps(self):
        all_scenes, special = scenes.load()
        self.args.pr_smoke = True
        picked = scenes.select(self.args, all_scenes, special)
        waits = {s.name for s in all_scenes if s.waits}
        expected = {'menu', 'restore', 'panes', 'no-window', 'fail-fast-test'} - waits
        self.assertEqual({s.name for s in picked}, expected)
        self.assertTrue(all(s.tier == 'required' and 'cef' not in s.tags for s in picked))
        self.args.required, self.args.pr_smoke = True, False
        self.assertTrue({'jobs', 'menus', 'setup'} - waits <= {s.name for s in scenes.select(self.args, all_scenes, special)})
        for path, must_cover in {
            'window/defaults/themes/standard.json': {'polish', 'panels', 'restore'},
            'window/crates/deckhand-editor/src/lib.rs': {'editor', 'markdown', 'changes'},
            'window/defaults/assets/icons/pi.svg': {'buttons', 'sidebar', 'polish'},
            'window/defaults/panels/jobs/main.js': {'jobs', 'remote-atlas'},
        }.items():
            self.assertTrue(must_cover <= {s.name for s in all_scenes if s.covers(path)}, path)

    def test_paths_choose_crates_not_similarly_named_files(self):
        data = '''@core | | | | crates/core/*
@all | | | | Cargo.lock
fast | required | | 1 | crates/editor/*
slow | full | | 1 | crates/edit/* crates/core/src/files/*
smoke | full | smoke | 1 | tests/scripts/smoke.sh
'''
        with patch('builtins.open', return_value=io.StringIO(data)):
            table = scenes.load()
        self.args.changed = 'HEAD'
        for path, want in [('crates/editor/src/lib.rs', {'fast'}), ('crates/edit/src/lib.rs', {'slow'}),
                           ('crates/core/src/files/a.rs', {'slow', 'fast'}), ('Cargo.lock', {'fast', 'slow'})]:
            with patch.object(scenes, 'changed_files', return_value=('HEAD', [path])):
                self.assertEqual({s.name for s in scenes.select(self.args, *table)}, want | {'smoke'})
        self.args.area = ['crates/edit']
        self.assertEqual([s.name for s in scenes.select(self.args, *table)], ['slow'])

    def test_map_requires_rust_not_retired_sources(self):
        with patch.object(scenes, 'git', return_value='src/unused.odin'), contextlib.redirect_stdout(io.StringIO()):
            self.assertTrue(scenes.check_map([], {}))
        with patch.object(scenes, 'git', return_value='crates/new/src/lib.rs'), contextlib.redirect_stdout(io.StringIO()):
            self.assertFalse(scenes.check_map([], {}))

    def test_waits_needs_a_piece_and_is_never_dispatched(self):
        with patch('builtins.open', return_value=io.StringIO('later | full | waits | 1 | x')):
            with self.assertRaisesRegex(SystemExit, 'piece'):
                scenes.load()
        with patch('builtins.open', return_value=io.StringIO('later | required | waits K8,pr-smoke | 1 | x')):
            table = scenes.load()
        for names in ([], ['later']):
            self.args.names = names
            self.assertEqual(scenes.select(self.args, *table), [])
        with tempfile.TemporaryDirectory() as logs, patch.object(scenes, 'LOGS', logs), \
                patch.object(scenes, 'load', return_value=table), patch.object(sys, 'argv', ['scenes.py', 'later']), \
                patch.object(os, 'chdir'), patch.object(os, 'umask'), patch.object(subprocess, 'Popen') as launch, \
                contextlib.redirect_stdout(io.StringIO()) as out:
            scenes.main()
            self.assertIn('1 waits', Path(logs, 'summary.txt').read_text())
        launch.assert_not_called()
        self.assertIn('1 waits', out.getvalue())
        self.assertIn('K8', out.getvalue())


# No build products, PATH entries, or scripts from the real checkout are used here.
BUILD = '''import json, sys
from pathlib import Path
assert "build" in sys.argv and "--locked" in sys.argv
print("devbox: preparing the environment")
window = "--manifest" not in sys.argv
for name in (["deckhand"] if window else ["deckhand-core-serve", "deckhand-core", "deckhand-cli", "deckhand-fake-app"]):
    path = Path("window" if window else ".", "target/debug", name).absolute()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/sh\\necho built\\n")
    if name == "deckhand-core-serve":
        path.write_bytes(Path("core").read_bytes())
    path.chmod(0o700)
    print(json.dumps(dict(reason="compiler-artifact", target=dict(name=name, kind=["bin"]), executable=str(path))))
'''


class Attempts(unittest.TestCase):
    def setUp(self):
        self.stack = contextlib.ExitStack()
        self.addCleanup(self.stack.close)
        self.tmp = Path(self.stack.enter_context(tempfile.TemporaryDirectory(dir='/tmp')))
        self.stack.enter_context(patch.dict(os.environ, {'PATH': '/usr/bin:/bin'}, clear=True))
        self.stack.enter_context(patch.object(scenes, 'ROOT', str(self.tmp)))
        self.stack.enter_context(patch.object(scenes, 'LOGS', str(self.tmp)))
        self.stack.enter_context(patch.object(scenes, 'TIMES', str(self.tmp / 'times.json')))
        self.stack.enter_context(contextlib.redirect_stdout(io.StringIO()))

    def checkout(self, name, body):
        root = self.tmp / name
        (root / 'tests/scripts').mkdir(parents=True)
        (root / 'scripts').mkdir()
        (root / 'scripts/window_cargo.py').write_text(BUILD)
        shutil.copy(scenes.__file__, root / 'tests/scenes.py')
        (root / 'tests/scenes.txt').write_text('go | required | | 1 | x\nlater | required | waits K8 | 1 | y\n')
        script = root / 'tests/scripts/go.sh'
        script.write_text('#!/bin/sh\nexec "$DECKHAND_CORE"\n')
        (root / 'core').write_text(f'#!{sys.executable}\nimport json, os, signal, socket, time\nfrom pathlib import Path\nsignal.alarm(4)\n' + body)
        script.chmod(0o700)
        return root

    def start(self, root, *args):
        p = subprocess.Popen([sys.executable, '-B', 'tests/scenes.py', 'go', *args], cwd=root,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        def stop():
            if p.poll() is None:
                p.kill()
            p.communicate(timeout=2)
        self.addCleanup(stop)
        return p

    def test_two_checkouts_leave_one_another_and_a_third_core_alone(self):
        listen = self.stack.enter_context(socket.socket(socket.AF_UNIX))
        listen.bind(str(self.tmp / 'ready'))
        listen.listen()
        listen.settimeout(2)
        third = self.tmp / 'third/build'
        third.mkdir(parents=True)
        core = third / 'deckhand-core-serve'
        core.write_text(f'#!{sys.executable}\nimport signal\nsignal.alarm(5)\nsignal.pause()\n')
        core.chmod(0o700)
        bystander = subprocess.Popen([core, 'serve', '--run', third, '--data', third / 'go'])
        self.addCleanup(lambda: (bystander.kill(), bystander.wait(timeout=2)))
        body = '''record = json.loads(Path(os.environ['DECKHAND_SCENE_RECORD']).read_text())
assert any(p['pid'] == os.getpid() and p['birth'] for p in record['processes'])
s = socket.socket(socket.AF_UNIX)
s.connect('../ready')
s.sendall(Path.cwd().name.encode())
assert s.recv(1) == b'x'
'''
        roots = [self.checkout(name, body) for name in ['one', 'two']]
        procs = [self.start(root) for root in roots]
        peers = {}
        for _ in procs:
            s = self.stack.enter_context(listen.accept()[0])
            s.settimeout(2)
            peers[s.recv(16).decode()] = s
        records = [json.loads((r / 'build/scenes/go.launch.json').read_text()) for r in roots]
        for key in ['home', 'data', 'run']:
            self.assertNotEqual(records[0][key], records[1][key])
        for r in records:
            self.assertGreater(r['deadline'], time.monotonic())
            self.assertEqual(set(r['programs']), {'window', 'core', 'holder', 'cli', 'fake_app'})
            for item in r['programs'].values():
                self.assertEqual(hashlib.sha256(Path(item['path']).read_bytes()).hexdigest(), item['sha256'])
        peers['one'].sendall(b'x')
        out = procs[0].communicate(timeout=2)[0]
        self.assertEqual(procs[0].returncode, 0, out)
        self.assertIn('1 waits', (roots[0] / 'build/scenes/summary.txt').read_text())
        self.assertIsNone(procs[1].poll())
        procs[1].kill()  # no finally clause in the runner can clean up this attempt
        procs[1].communicate(timeout=2)
        self.assertEqual(peers['two'].recv(1), b'')
        self.assertIsNone(bystander.poll())

    def scene(self, name, command):
        return scenes.Scene(name, 'full', set(), 1, [], command)

    def run_scenes(self, command, *rest, timeout=2, budget=0):
        chosen = [self.scene('a', command), *rest]
        runner = scenes.Runner(chosen, 1, 1, 1, timeout, budget=budget)
        runner.run()
        self.assertFalse(runner.running)
        return runner.results

    def test_descendant_is_reaped_before_retry_and_the_first_failed_line_is_kept(self):
        body = '''import os, signal, sys
from pathlib import Path
signal.alarm(4)
if Path('pid').exists():
    try: os.kill(int(Path('pid').read_text()), 0)
    except ProcessLookupError: sys.exit(0)
    except PermissionError: sys.exit(2)
    sys.exit(1)
read, write = os.pipe()
if os.fork() == 0:
    os.setsid()
    if os.fork(): os._exit(0)
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    signal.alarm(4)
    Path('pid').write_text(str(os.getpid()))
    os.write(write, b'x')
    signal.pause()
os.read(read, 1)
Path(os.environ['DECKHAND_SCRIPT_STEP']).write_text('line 7')
print('ASSERT FAILED at line 7')
sys.exit(1)'''
        result = self.run_scenes(shlex.join([sys.executable, '-c', body]))['a']
        self.assertEqual(result['result'], 'FLAKY', (self.tmp / 'a.log').read_text())
        self.assertIn('ASSERT FAILED at line 7', (self.tmp / 'a.1.log').read_text())
        first, second = [json.loads((self.tmp / f'a{x}.launch.json').read_text()) for x in ['', '.retry']]
        self.assertNotEqual(first['home'], second['home'])
        self.assertIn(int((self.tmp / 'pid').read_text()), [p['pid'] for p in first['processes'] if p['birth']])

    if scenes.MAC:
        def test_scene_can_start_its_own_sandbox(self):
            cmd = "/usr/bin/sandbox-exec -p '(version 1)(allow default)' /usr/bin/true"
            self.assertEqual(self.run_scenes(cmd)['a']['result'], 'pass', (self.tmp / 'a.log').read_text())

        def test_disclaimed_holder_and_empty_env_children_are_reaped(self):
            (self.tmp / 'scenes.py').symlink_to(scenes.__file__)
            script = self.tmp / 'scene.py'
            script.write_text('''import ctypes, json, os, signal, subprocess, sys
from pathlib import Path
from scenes import mac_process, mac_still_running
signal.alarm(4)
pids = Path(__file__).with_name('pids')
if pids.exists():
    alive = [pid for pid, born, version in json.loads(pids.read_text()) if mac_still_running(pid, born, version)]
    assert not alive, alive
    sys.exit(0)
if len(sys.argv) == 1:
    read, write = os.pipe()
    if os.fork():
        os.close(write)
        assert os.read(read, 1) == b'!'
        sys.exit(1)
    lock = os.open(Path(os.environ['DECKHAND_RUNTIME_DIR'], 'holder.lock'), os.O_CREAT | os.O_RDWR)
    os.set_inheritable(lock, True)
    os.set_inheritable(write, True)
    libc = ctypes.CDLL(None)
    attr = ctypes.byref(ctypes.c_void_p())
    assert not libc.posix_spawnattr_init(attr)
    assert not libc.posix_spawnattr_setflags(attr, 0x40)  # POSIX_SPAWN_SETEXEC
    assert not libc.responsibility_spawnattrs_setdisclaim(attr, 1)
    argv = (ctypes.c_char_p * 4)(os.fsencode(sys.executable), os.fsencode(__file__), str(write).encode())
    raise OSError(libc.posix_spawn(None, argv[0], None, attr, argv, (ctypes.c_char_p * 1)()))
os.setsid()
os.chdir('/')
def sleeper():
    null = subprocess.DEVNULL
    return subprocess.Popen(['/bin/sleep', '4'], env={}, start_new_session=True, close_fds=True,
                            stdin=null, stdout=null, stderr=null).pid
detached = pids.with_name('detached')
mid = os.fork()
if not mid:
    detached.write_text(str(sleeper()))
    os._exit(0)
assert os.waitpid(mid, 0)[1] == 0
children = [os.getpid(), sleeper(), int(detached.read_text())]
identities = []
for pid in children:
    born, *_, version = mac_process(pid)
    identities.append((pid, born, version))
pids.write_text(json.dumps(identities))
os.write(int(sys.argv[1]), b'!')
signal.pause()
''')
            bystander = subprocess.Popen(['/bin/sleep', '4'])
            self.addCleanup(lambda: (bystander.kill(), bystander.wait(timeout=2)))
            identities = self.tmp / 'pids'
            def cleanup():
                if identities.exists():
                    for pid, _, version in reversed(json.loads(identities.read_text())):
                        with contextlib.suppress(ProcessLookupError):
                            scenes.mac_signal(pid, version, signal.SIGKILL)
            self.addCleanup(cleanup)
            result = self.run_scenes(shlex.join([sys.executable, '-B', str(script)]))['a']
            expected = {(pid, born) for pid, born, _ in json.loads(identities.read_text())}
            self.assertEqual(len(expected), 3)
            record = json.loads((self.tmp / 'a.launch.json').read_text())
            self.assertLessEqual(expected, {(p['pid'], p['birth']) for p in record['processes']})
            self.assertIsNone(bystander.poll())
            self.assertEqual(result['result'], 'FLAKY', (self.tmp / 'a.log').read_text())

    def test_retry_distinguishes_a_surviving_child_from_a_recycled_pid_or_zombie(self):
        def info(pid, flavor, arg, buf, size):
            if pid in (106, 107):
                ctypes.set_errno(errno.ESRCH if pid == 106 else errno.EPERM)
                return 0
            buf[1] = {102: 4, 103: 5}.get(pid, 2)  # stopped, zombie, running
            buf[3], buf[5], buf[30], buf[42] = pid, os.getuid(), 2 if pid == 104 else 1, 7 if pid == 105 else 6
            return size
        with patch.object(scenes, 'LIBC', SimpleNamespace(proc_pidinfo=info)), patch.object(os, 'kill') as kill:
            for pid in (101, 102, 103, 104, 105, 106):
                self.assertEqual(scenes.mac_still_running(pid, 1_000_000, 6), pid in (101, 102), pid)
            with self.assertRaises(PermissionError):
                scenes.mac_still_running(107, 1_000_000, 6)
            kill.assert_not_called()

    def test_recycled_pids_are_not_recorded_or_signalled(self):
        path = self.tmp / 'launch.json'
        record = {'home': str(self.tmp / 'home'), 'processes': [{'pid': os.getpid(), 'birth': 1}]}
        probes, signals = [], []
        def pids(kind, uid, buf, size):
            if signals and signals[-1][-1] == signal.SIGKILL:
                buf[0] = os.getpid()
                return 4
            if probes:
                buf[:2] = [103, 104]
                return 8
            buf[:4] = [101, 102, 103, 104]
            return 16
        def info(pid, flavor, arg, buf, size):
            probes.append(pid)
            if pid == 101:
                ctypes.set_errno(errno.EPERM)
                return 0
            data = (ctypes.c_uint32 * 48)()
            data[3], data[5], data[25] = pid, os.getuid(), os.getpid()
            data[30], data[42] = probes.count(pid) if pid == 102 else 1, pid + 1000
            ctypes.memmove(buf, data, size)
            return size
        def send(token, sig):
            pid = token[5]
            signals.append((pid, token[7], sig))
            self.assertIn(pid, [p['pid'] for p in json.loads(path.read_text())['processes']])
            return errno.EPERM if pid == 103 and sig == signal.SIGKILL else 0
        kernel = SimpleNamespace(proc_listpids=pids, proc_pidinfo=info, proc_signal_with_audittoken=send,
                                 responsibility_get_pid_responsible_for_pid=lambda pid: os.getpid())
        with patch.object(scenes, 'MAC', True), patch.object(scenes, 'LIBC', kernel), patch.object(os, 'kill') as kill:
            scenes.clean(path, record)
        kill.assert_not_called()
        self.assertEqual([p['pid'] for p in record['processes'][1:]], [103, 104])
        self.assertEqual(signals, [(p, p + 1000, sig) for sig in [signal.SIGSTOP, signal.SIGKILL] for p in [103, 104]])

    def test_start_exits_before_the_guard_opens_the_gate(self):
        popen = subprocess.Popen
        def expired(argv, **kwargs):
            argv[4] = '0'
            child = popen(argv, **kwargs)
            # Leave START waitable: on Linux its birth is still readable but its pipe is shut.
            if scenes.MAC:
                self.assertEqual(child.wait(timeout=1), 124)
            else:
                self.assertEqual(os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOWAIT).si_status, 124)
            return child
        record = scenes.prepare({}, 'false', time.monotonic() + 2)
        with patch.object(subprocess, 'Popen', expired), patch.object(scenes, 'clean'), \
                patch.object(scenes.io_select, 'select', return_value=([], [], [])):
            self.assertEqual(scenes.run_child(self.tmp / 'launch.json', record), 124)

    def test_a_killed_scene_is_not_retried(self):
        # Startup under load can take longer than the short timeout. Check that the
        # guard armed the real timer across exec, then shorten it only once ready.
        body = '''import os, signal
from pathlib import Path
signal.signal(signal.SIGTERM, signal.SIG_IGN)
if not 0 < signal.getitimer(signal.ITIMER_REAL)[0] <= 5:
    raise SystemExit('missing scene deadline')
Path(os.environ['DECKHAND_SCRIPT_STEP']).write_text('blocked')
signal.setitimer(signal.ITIMER_REAL, .025)
signal.pause()'''
        res = self.run_scenes(shlex.join([sys.executable, '-I', '-c', body]), timeout=5)['a']
        self.assertEqual((res['result'], res['killed'], len(res['times']), res['step']), ('FAIL', True, 1, 'blocked'))
        self.assertIn('killed after', (self.tmp / 'a.log').read_text())

    def test_a_child_reporting_its_own_timeout_is_not_retried(self):
        res = self.run_scenes("sh -c 'exit 124'")['a']
        self.assertEqual((res['result'], res['killed'], len(res['times'])), ('FAIL', True, 1))

    def test_a_replaced_build_cannot_run_on_the_retry(self):
        body = """Path('target/debug/deckhand-cli').write_text('different build')
if Path('ran').exists():
    raise SystemExit(0)
Path('ran').touch()
raise SystemExit(1)
"""
        root = self.checkout('replace', body)
        p = self.start(root)
        out = p.communicate(timeout=3)[0]
        self.assertEqual(p.returncode, 1, out)
        self.assertIn('cli changed since the build', out)
        self.assertTrue((root / 'ran').exists())

    def test_the_budget_leaves_the_rest_unstarted(self):
        res = self.run_scenes('sleep 4', self.scene('b', 'true'), budget=.25)
        self.assertEqual((res['a']['result'], res['a']['killed']), ('FAIL', True))
        self.assertEqual((res['b']['result'], res['b']['times']), ('NOT RUN', []))
        self.assertIn('budget', (self.tmp / 'a.log').read_text())

    def test_unconfirmed_child_stops_dispatch(self):
        # A dead guard cannot certify the cleanup, even when its child exits too.
        failed = [sys.executable, '-c', 'import sys; sys.stdin.readline(); sys.exit(125)']
        with patch.object(scenes, 'guard_command', return_value=failed) as launch:
            res = self.run_scenes('false', self.scene('b', 'touch ran'))
        launch.assert_called_once()
        self.assertEqual(res['a']['result'], 'FAIL')
        self.assertIn('unconfirmed', res['a']['step'])
        self.assertEqual(res['b']['result'], 'NOT RUN')
        self.assertNotIn('budget', res['b']['step'])
        self.assertFalse((self.tmp / 'ran').exists())

    def test_missing_logs_and_soft_failures(self):
        chosen = [self.scene('missing', 'true'), self.scene('retry', '''sh -c 'echo ${DECKHAND_SCRIPT_STEP##*/} > "$DECKHAND_SCRIPT_STEP"; exit 1' ''')]
        replace, attempt = os.replace, scenes.Runner.attempt
        def fail_promotion(src, dst):
            if str(src).endswith('.retry.log'):
                raise OSError('promotion failed')
            replace(src, dst)
        def setup(r, s, name):
            if name == 'missing':
                raise OSError('setup failed before log creation')
            return attempt(r, s, name)
        with patch.object(scenes, 'load', return_value=(chosen, {})), patch.object(sys, 'argv', ['scenes.py', 'missing', 'retry', '-j', '1', '--soft-tier', 'full']), \
                patch.object(scenes.Runner, 'attempt', setup), patch.object(os, 'umask'), patch.object(os, 'chdir'), \
                patch.object(scenes, 'build', return_value={}), patch.object(scenes, 'GHA', True), \
                patch.object(os, 'replace', fail_promotion), contextlib.redirect_stdout(io.StringIO()) as out:
            scenes.main()
        for tok in ('log unavailable', '::warning::scene retry failed', 'retry.retry.step; runner: promotion failed'):
            self.assertIn(tok, out.getvalue())
        for name in ('retry.log', 'retry.retry.log'):
            self.assertIn('exit 1 after', (self.tmp / name).read_text())

    def test_budget_expires_during_setup_and_cancellation_releases_worker(self):
        for started in (0, 1):
            for at_header in (False, True):
                with self.subTest(started=started, at_header=at_header), patch.object(scenes, 'time', wraps=time) as clock:
                    now = time.monotonic()
                    clock.monotonic.return_value = now
                    cmd = '''sh -c 'echo original > "$DECKHAND_SCRIPT_STEP"; exit 1' '''
                    r = scenes.Runner([self.scene('late', cmd)], 1, 1, 1, 1, budget=1)
                    r.running['late'] = r.pending.pop()
                    prepare = scenes.prepare
                    def expire(*args):
                        if (self.tmp / 'late.log').exists() == bool(started):
                            clock.monotonic.return_value = now + 1
                        return prepare(*args)
                    def header():
                        if (self.tmp / 'late.retry.log').exists() == bool(started):
                            clock.monotonic.return_value = now + 1
                        return (0, 0, 0)
                    remove = os.remove
                    def cleanup(path):
                        if str(path).endswith('.retry.log'):
                            raise PermissionError('cleanup refused')
                        remove(path)
                    with patch.object(os, 'getloadavg', header if at_header else os.getloadavg), patch.object(os, 'remove', cleanup), \
                            patch.object(scenes, 'prepare', prepare if at_header else expire), \
                            patch.object(r.cv, 'notify_all', wraps=r.cv.notify_all) as notify:
                        r.run_one(r.running['late'])
                    res = r.results['late']
                    self.assertFalse(r.running)
                    notify.assert_called_once()
                    self.assertEqual((res['result'], len(res['times'])), ('FAIL' if started else 'NOT RUN', started))
                    if started:
                        self.assertEqual(scenes.last_step('late'), 'original')
                        self.assertIn('exit 1', (self.tmp / 'late.log').read_text())
                        if at_header:
                            self.assertIn('cleanup refused', res['step'])
                    else:
                        self.assertFalse((self.tmp / 'late.log').exists())

    def test_cleanup_restores_access_without_following_links(self):
        outside = self.tmp / 'outside'
        outside.mkdir(mode=0o500)
        cmd = '''sh -ec 'mkdir -p "$HOME/a/b"; touch "$HOME/a/b/file"; ln -s "$PWD/outside" "$HOME/link";
            chmod 000 "$HOME/a/b/file" "$HOME/a/b"; chmod 500 "$HOME/a"' '''
        result = self.run_scenes(cmd)['a']
        base = Path(json.loads((self.tmp / 'a.launch.json').read_text())['home']).parent
        try:
            self.assertEqual(result['result'], 'pass', (self.tmp / 'a.log').read_text())
            self.assertFalse(base.exists())
            self.assertEqual(outside.stat().st_mode & 0o777, 0o500)
        finally:
            if base.exists():
                (base / 'home/a').chmod(0o700)
                (base / 'home/a/b').chmod(0o700)
                shutil.rmtree(base)

    def test_runtime_folders_are_private_short_removed_and_never_inherited(self):
        cmd = '''sh -c 'printf "%s\\n" "$HOME" "$DECKHAND_DATA_DIR" "$DECKHAND_RUNTIME_DIR" "$PATH" > seen; for d in "$HOME" "$DECKHAND_DATA_DIR" "$DECKHAND_RUNTIME_DIR"; do ls -ld "$d"; done' '''
        self.assertEqual(self.run_scenes(cmd)['a']['result'], 'pass')
        home, data, run, path = (self.tmp / 'seen').read_text().splitlines()
        self.assertEqual(len({home, data, run}), 3)
        self.assertEqual(path, '/usr/bin:/bin')
        for d in [home, data, run]:
            self.assertTrue(d.startswith('/tmp/dks-') and len(d) <= 40, d)
            self.assertFalse(os.path.exists(d))
        self.assertEqual((self.tmp / 'a.log').read_text().count('drwx------'), 3)
        for key in ('DECKHAND_RUNTIME_DIR', 'DECKHAND_DATA_DIR'):
            with patch.dict(os.environ, {key: str(self.tmp)}), self.assertRaisesRegex(ValueError, key):
                self.run_scenes('touch ran')
            self.assertFalse((self.tmp / 'ran').exists())


if __name__ == '__main__':
    unittest.main()
