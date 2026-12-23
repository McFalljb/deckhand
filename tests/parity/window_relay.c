/* Copies bytes between stdin/stdout and a Unix socket: how the runner stands in for v1's window.
 * v1 takes the user's commands only from a program signed as its window. scripts/sign-window-dev.sh
 * signs a development window the same way (ad hoc, identifier dev.deckhand.app). It runs in the
 * runner's sandbox, so it can only reach the throwaway core. Usage: window_relay SOCKET */
#include <poll.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

static int copy(int from, int to) {
  static char b[1 << 16];
  ssize_t n = read(from, b, sizeof b);
  if (n <= 0) return 0;
  for (ssize_t at = 0; at < n;) {
    ssize_t w = write(to, b + at, (size_t)(n - at));
    if (w <= 0) return 0;
    at += w;
  }
  return 1;
}

int main(int argc, char **argv) {
  struct sockaddr_un a = {.sun_family = AF_UNIX};
  if (argc != 2 || strlen(argv[1]) >= sizeof a.sun_path) return 2;
  strcpy(a.sun_path, argv[1]);
  int s = socket(AF_UNIX, SOCK_STREAM, 0);
  if (connect(s, (struct sockaddr *)&a, sizeof a) != 0) return 1;
  struct pollfd p[2] = {{0, POLLIN, 0}, {s, POLLIN, 0}};
  while (poll(p, 2, -1) > 0) {
    if (p[0].revents && !copy(0, s)) return 0;
    if (p[1].revents && !copy(s, 1)) return 0;
  }
  return 0;
}
