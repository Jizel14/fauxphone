/* Calls every waiting function for 4 world seconds and prints what really happened. Compiled and run by tests/clock.rs. */
#define _GNU_SOURCE
#include <errno.h>
#include <linux/futex.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <semaphore.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/select.h>
#include <sys/sem.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/timerfd.h>
#include <threads.h>
#include <time.h>
#include <unistd.h>

#define WAIT 4

/* A system call without the C library: what the clock library cannot see. */
static double direct(clockid_t c) {
    struct timespec t;
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(SYS_clock_gettime), "D"(c), "S"(&t) : "rcx", "r11", "memory");
    return r ? -1 : t.tv_sec + t.tv_nsec / 1e9;
}
static double now(clockid_t c) {
    struct timespec t;
    clock_gettime(c, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}
static struct timespec in(clockid_t c, int s) {
    struct timespec t;
    clock_gettime(c, &t);
    t.tv_sec += s;
    return t;
}

static double w0, r0;
static void begin(void) { w0 = now(CLOCK_MONOTONIC), r0 = direct(CLOCK_MONOTONIC); }
static void end(const char *name, int ok) {
    double w = now(CLOCK_MONOTONIC) - w0, r = direct(CLOCK_MONOTONIC) - r0;
    printf("%s %d %.4f %.4f\n", name, ok, w, r);
}
static void nothing(int s) { (void)s; }

#define CHECK(name, call, expected)                                                                                    \
    do {                                                                                                               \
        begin();                                                                                                       \
        errno = 0;                                                                                                     \
        long got = (long)(call);                                                                                       \
        end(name, got == (long)(expected));                                                                            \
    } while (0)

int main(void) {
    struct timespec rel = {.tv_sec = WAIT}, at;
    struct timeval tv = {.tv_sec = WAIT};
    int p[2], s[2];
    if (pipe(p) || socketpair(AF_UNIX, SOCK_STREAM, 0, s)) return 1;
    char byte;

    CHECK("sleep", sleep(WAIT), 0);
    CHECK("usleep", usleep(WAIT * 1000000), 0);
    CHECK("nanosleep", nanosleep(&rel, NULL), 0);
    CHECK("clock_nanosleep", clock_nanosleep(CLOCK_REALTIME, 0, &rel, NULL), 0);
    at = in(CLOCK_MONOTONIC, WAIT);
    CHECK("clock_nanosleep_abs_mono", clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &at, NULL), 0);
    at = in(CLOCK_REALTIME, WAIT);
    CHECK("clock_nanosleep_abs_wall", clock_nanosleep(CLOCK_REALTIME, TIMER_ABSTIME, &at, NULL), 0);
    CHECK("thrd_sleep", thrd_sleep(&rel, NULL), 0);

    struct pollfd pf = {.fd = p[0], .events = POLLIN};
    CHECK("poll", poll(&pf, 1, WAIT * 1000), 0);
    CHECK("ppoll", ppoll(&pf, 1, &rel, NULL), 0);
    fd_set set;
    FD_ZERO(&set);
    FD_SET(p[0], &set);
    CHECK("select", select(p[0] + 1, &set, NULL, NULL, &tv), 0);
    FD_SET(p[0], &set);
    CHECK("pselect", pselect(p[0] + 1, &set, NULL, NULL, &rel, NULL), 0);
    int ep = epoll_create1(0);
    struct epoll_event ev = {.events = EPOLLIN};
    epoll_ctl(ep, EPOLL_CTL_ADD, p[0], &ev);
    CHECK("epoll_wait", epoll_wait(ep, &ev, 1, WAIT * 1000), 0);
    CHECK("epoll_pwait", epoll_pwait(ep, &ev, 1, WAIT * 1000, NULL), 0);
    CHECK("epoll_pwait2", epoll_pwait2(ep, &ev, 1, &rel, NULL), 0);
    tv.tv_sec = WAIT;
    setsockopt(s[0], SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
    CHECK("socket_timeout", recv(s[0], &byte, 1, 0), -1);

    pthread_mutex_t m = PTHREAD_MUTEX_INITIALIZER;
    pthread_mutex_lock(&m);
    pthread_cond_t wall = PTHREAD_COND_INITIALIZER, mono;
    pthread_condattr_t attr;
    pthread_condattr_init(&attr);
    pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    pthread_cond_init(&mono, &attr);
    at = in(CLOCK_REALTIME, WAIT);
    CHECK("cond_timedwait_wall", pthread_cond_timedwait(&wall, &m, &at), ETIMEDOUT);
    at = in(CLOCK_MONOTONIC, WAIT);
    CHECK("cond_timedwait_mono", pthread_cond_timedwait(&mono, &m, &at), ETIMEDOUT);
    at = in(CLOCK_MONOTONIC, WAIT);
    CHECK("cond_clockwait", pthread_cond_clockwait(&wall, &m, CLOCK_MONOTONIC, &at), ETIMEDOUT);
    cnd_t cnd;
    mtx_t mtx;
    cnd_init(&cnd);
    mtx_init(&mtx, mtx_plain);
    mtx_lock(&mtx);
    at = in(CLOCK_REALTIME, WAIT);
    CHECK("cnd_timedwait", cnd_timedwait(&cnd, &mtx, &at), thrd_timedout);
    at = in(CLOCK_REALTIME, WAIT);
    CHECK("mutex_timedlock", pthread_mutex_timedlock(&m, &at), ETIMEDOUT);
    sem_t sem;
    sem_init(&sem, 0, 0);
    at = in(CLOCK_REALTIME, WAIT);
    CHECK("sem_timedwait", sem_timedwait(&sem, &at), -1);
    at = in(CLOCK_MONOTONIC, WAIT);
    CHECK("sem_clockwait", sem_clockwait(&sem, CLOCK_MONOTONIC, &at), -1);
    int word = 0;
    CHECK("futex_wait", syscall(SYS_futex, &word, FUTEX_WAIT_PRIVATE, 0, &rel, NULL, 0), -1);
    at = in(CLOCK_MONOTONIC, WAIT);
    CHECK("futex_bitset_mono", syscall(SYS_futex, &word, FUTEX_WAIT_BITSET_PRIVATE, 0, &at, NULL, ~0u), -1);
    at = in(CLOCK_REALTIME, WAIT);
    CHECK("futex_bitset_wall",
          syscall(SYS_futex, &word, FUTEX_WAIT_BITSET_PRIVATE | FUTEX_CLOCK_REALTIME, 0, &at, NULL, ~0u), -1);

    unsigned long long ticks;
    int tf = timerfd_create(CLOCK_MONOTONIC, 0);
    struct itimerspec it = {.it_value = rel};
    timerfd_settime(tf, 0, &it, NULL);
    CHECK("timerfd", read(tf, &ticks, 8), 8);
    it.it_value = in(CLOCK_MONOTONIC, WAIT);
    timerfd_settime(tf, TFD_TIMER_ABSTIME, &it, NULL);
    CHECK("timerfd_abs_mono", read(tf, &ticks, 8), 8);
    int tw = timerfd_create(CLOCK_REALTIME, 0);
    it.it_value = in(CLOCK_REALTIME, WAIT);
    timerfd_settime(tw, TFD_TIMER_ABSTIME, &it, NULL);
    CHECK("timerfd_abs_wall", read(tw, &ticks, 8), 8);
    signal(SIGALRM, nothing);
    begin();
    alarm(WAIT);
    end("alarm", pause() == -1);
    timer_t tm;
    timer_create(CLOCK_MONOTONIC, &(struct sigevent){.sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGALRM}, &tm);
    it.it_value = rel;
    begin();
    timer_settime(tm, 0, &it, NULL);
    end("timer_settime", pause() == -1);
    sigset_t sigs;
    sigemptyset(&sigs);
    sigaddset(&sigs, SIGUSR1);
    CHECK("sigtimedwait", sigtimedwait(&sigs, NULL, &rel), -1);

    /* What is not covered: these wait MISSED seconds of real time, SPEED times longer for the program. If one of them
     * becomes covered, the test fails so that docs/LINUX.md is corrected. */
#define MISSED 0.2
    struct timespec miss = {.tv_nsec = MISSED * 1e9};
    pthread_mutex_t held = PTHREAD_MUTEX_INITIALIZER;
    pthread_rwlock_t rw = PTHREAD_RWLOCK_INITIALIZER;
    pthread_mutex_lock(&held);
    pthread_rwlock_rdlock(&rw);
    /* An absolute time on a real clock, since that is what these calls compare with. */
#define REAL_IN(c)                                                                                                     \
    (at = (struct timespec){.tv_sec = (time_t)(direct(c) + MISSED), .tv_nsec = (long)(fmod(direct(c) + MISSED, 1) * 1e9)}, \
     &at)
    CHECK("missed_pthread_mutex_clocklock", pthread_mutex_clocklock(&held, CLOCK_MONOTONIC, REAL_IN(CLOCK_MONOTONIC)),
          ETIMEDOUT);
    CHECK("missed_mtx_timedlock", mtx_timedlock(&mtx, REAL_IN(CLOCK_REALTIME)), thrd_timedout);
    CHECK("missed_pthread_rwlock_timedwrlock", pthread_rwlock_timedwrlock(&rw, REAL_IN(CLOCK_REALTIME)), ETIMEDOUT);
    int q = semget(IPC_PRIVATE, 1, 0600);
    struct sembuf take = {.sem_op = -1};
    CHECK("missed_semtimedop", semtimedop(q, &take, 1, &miss), -1);
    semctl(q, 0, IPC_RMID);
    begin();
    __asm__ volatile("syscall" : : "a"(SYS_nanosleep), "D"(&miss), "S"(0) : "rcx", "r11", "memory");
    end("missed_direct_nanosleep", 1);

    /* The clocks agree with each other. */
    struct timeval g;
    gettimeofday(&g, NULL);
    printf("wall %.3f %.3f %ld\n", now(CLOCK_REALTIME), g.tv_sec + g.tv_usec / 1e6, (long)time(NULL));
    printf("direct_wall %.3f\n", direct(CLOCK_REALTIME));
    return 0;
}
