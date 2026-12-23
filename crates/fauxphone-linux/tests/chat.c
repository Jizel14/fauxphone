/* Test program for tests/world.rs. "chat server": prints an event for each message. "chat client": sends a message each
 * second on a new connection, with a limit of 3 seconds, and prints how it went. A line "die" on the input ends it. */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

static long ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

static int server(void) {
    struct sockaddr_in a = {.sin_family = AF_INET, .sin_port = htons(7000)};
    int one = 1, s = socket(AF_INET, SOCK_STREAM, 0);
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
    if (bind(s, (void *)&a, sizeof a) || listen(s, 50)) return 2;
    for (;;) {
        char text[64] = {0};
        int c = accept(s, NULL, NULL);
        if (read(c, text, sizeof text - 1) > 0) {
            printf("@fauxphone {\"event\":\"received\",\"n\":%d}\n", atoi(text));
            if (write(c, "ok", 2) != 2) return 3;
        }
        close(c);
    }
}

static const char *send_one(int n) {
    struct addrinfo *a, want = {.ai_family = AF_INET, .ai_socktype = SOCK_STREAM};
    if (getaddrinfo("server", "7000", &want, &a)) return "no address";
    int s = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0), e = 0;
    socklen_t size = sizeof e;
    struct pollfd p = {.fd = s, .events = POLLOUT};
    const char *result = "ok";
    char text[16];
    if (connect(s, a->ai_addr, a->ai_addrlen) && errno != EINPROGRESS) result = "refused at once";
    else if (poll(&p, 1, 3000) != 1) result = "timeout";
    else if (getsockopt(s, SOL_SOCKET, SO_ERROR, &e, &size) || e) result = "error";
    else {
        p.events = POLLIN;
        int size = sprintf(text, "%d", n);
        if (write(s, text, size) != size || poll(&p, 1, 3000) != 1) result = "timeout";
    }
    close(s);
    freeaddrinfo(a);
    return result;
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IOLBF, 0);
    if (argc > 1 && !strcmp(argv[1], "server")) return server();
    printf("hello\n@fauxphone {\"event\":\"started\",\"wall\":%ld}\n", (long)time(NULL));
    for (int n = 1;; n++) {
        long t = ms();
        const char *result = send_one(n);
        printf("@fauxphone {\"event\":\"sent\",\"n\":%d,\"result\":\"%s\",\"ms\":%ld,\"wall\":%ld}\n", n, result, ms() - t,
               (long)time(NULL));
        struct pollfd in = {.fd = 0, .events = POLLIN};
        if (poll(&in, 1, 1000) == 1) {
            char line[256] = {0};
            if (read(0, line, sizeof line - 1) > 0 && strstr(line, "die")) abort();
        }
    }
}
