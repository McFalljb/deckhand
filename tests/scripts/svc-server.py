#!/usr/bin/env python3
"""A stand-in for a user's service (tests/scripts/services-*.sh): an HTTP server on 127.0.0.1 that
answers every GET with "ok <pid>". Never a real agent, never the network.

  --port P        the port (127.0.0.1 only)
  --tag T         anything (the scene's run dir: its own processes are found by it)
  --ignore-hup    SIGHUP ignored (an orphan when its holder goes)
  --ignore-term   SIGTERM ignored (Stop needs SIGKILL)
  --member        a child in the same process group holds the port; the leader waits on it
  --daemonize     the same, then the leader exits 0 at once (the port stays with the child)
  --crash-after S exit 3 after S seconds

Each line it prints goes to the service's log (svc-run puts its stdout there).

Usage: svc-server.py --port P [--tag T] [options]
"""
import http.server
import os
import resource
import signal
import socketserver
import sys
import time

args = sys.argv[1:]
port = int(args[args.index("--port") + 1])
if "--ignore-hup" in args:
    signal.signal(signal.SIGHUP, signal.SIG_IGN)
if "--ignore-term" in args:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)


class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = f"ok {os.getpid()}\n".encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *a):
        pass


class S(socketserver.TCPServer):
    allow_reuse_address = True


def serve(who):
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    print(f"svc-server {who} nofile {soft} {hard}", flush=True)
    srv = S(("127.0.0.1", port), H)
    print(f"svc-server {who} pid {os.getpid()} pgid {os.getpgrp()} listening on {srv.server_address[1]}", flush=True)
    if "--crash-after" in args:
        signal.signal(signal.SIGALRM, lambda *_: os._exit(3))
        signal.alarm(int(args[args.index("--crash-after") + 1]))
    srv.serve_forever()


if "--member" in args or "--daemonize" in args:
    child = os.fork()
    if child == 0:
        serve("member")
        os._exit(0)
    print(f"svc-server leader pid {os.getpid()} started member {child}", flush=True)
    if "--daemonize" in args:
        time.sleep(0.5)  # the member is listening
        sys.exit(0)
    while True:
        try:
            os.waitpid(child, 0)
            break
        except ChildProcessError:
            break
        except InterruptedError:
            continue
    sys.exit(0)
serve("leader")
