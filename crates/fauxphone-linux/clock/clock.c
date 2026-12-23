/* The Fauxphone clock: loaded with LD_PRELOAD in a program, it makes time run faster and lets the wall clock jump.
 *
 * Every function of the C library that reads a clock or waits for a time is replaced: clocks are converted from real to
 * world time, waits from world to real time. The kernel is not changed. What is therefore NOT covered: programs linked
 * statically, system calls made without the C library, CPU time clocks, dates of files, and the kernel's own timers
 * (TCP retransmission, keep-alive). docs/LINUX.md has the list, tests/clock_calls.c checks it.
 *
 * World time is a function of the real CLOCK_MONOTONIC and of the shared page below, so all the programs of a world
 * have the same time. The layout is also written by src/clock.rs. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/futex.h>
#include <poll.h>
#include <pthread.h>
#include <semaphore.h>
#include <signal.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/epoll.h>
#include <sys/mman.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/timerfd.h>
#include <threads.h>
#include <time.h>
#include <unistd.h>

#define API __attribute__((visibility("default")))
#define SEC 1000000000LL

struct page {
    int64_t speed;            /* world seconds per real second */
    int64_t origin;           /* real CLOCK_MONOTONIC when the world was made, in ns */
    int64_t wall;             /* world wall clock at the origin, in ns */
    _Atomic int64_t jump;     /* added to the wall clock */
    _Atomic int64_t attached; /* programs that loaded this library */
};

static struct page still = {.speed = 1};
static _Atomic(struct page *) page;
static int (*real_gettime)(clockid_t, struct timespec *);
static long (*real_syscall)(long, ...);

/* RTLD_NEXT alone may give the oldest version of a symbol; the condition variables have an incompatible one. */
static void *next(const char *name, const char *version) {
    void *f = version ? dlvsym(RTLD_NEXT, name, version) : NULL;
    return f ? f : dlsym(RTLD_NEXT, name);
}

#define REAL(name, version)                                                                                            \
    static __typeof__(name) *real;                                                                                     \
    if (!real) real = (__typeof__(name) *)next(#name, version)

__attribute__((constructor)) static void setup(void) {
    if (atomic_load(&page)) return;
    real_syscall = (long (*)(long, ...))next("syscall", NULL);
    real_gettime = (int (*)(clockid_t, struct timespec *))next("clock_gettime", NULL);
    struct page *p = &still;
    const char *path = getenv("FAUXPHONE_CLOCK");
    int fd = path ? open(path, O_RDWR | O_CLOEXEC) : -1;
    if (fd >= 0) {
        void *m = mmap(NULL, sizeof *p, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
        if (m != MAP_FAILED) p = m;
        close(fd);
    }
    struct page *none = NULL;
    if (atomic_compare_exchange_strong(&page, &none, p) && p != &still) atomic_fetch_add(&p->attached, 1);
}

/* Another library may read the time before the constructor above has run. */
static struct page *world(void) {
    struct page *p = atomic_load_explicit(&page, memory_order_acquire);
    if (p) return p;
    setup();
    return atomic_load(&page);
}

static int off(void) { return world() == &still; }

static int64_t ns(const struct timespec *t) { return (int64_t)t->tv_sec * SEC + t->tv_nsec; }
static struct timespec ts(int64_t n) {
    if (n < 0) n = 0;
    return (struct timespec){.tv_sec = n / SEC, .tv_nsec = n % SEC};
}
static int64_t real_now(clockid_t c) {
    struct timespec t = {0};
    real_gettime(c, &t);
    return ns(&t);
}

enum kind { OTHER, ELAPSED, WALL };
static enum kind kind_of(clockid_t c) {
    switch (c) {
    case CLOCK_MONOTONIC: case CLOCK_MONOTONIC_RAW: case CLOCK_MONOTONIC_COARSE: case CLOCK_BOOTTIME:
    case CLOCK_BOOTTIME_ALARM: return ELAPSED;
    case CLOCK_REALTIME: case CLOCK_REALTIME_COARSE: case CLOCK_REALTIME_ALARM: case CLOCK_TAI: return WALL;
    default: return OTHER;
    }
}

/* World time of a clock, in ns. */
static int64_t world_now(enum kind k) {
    struct page *p = world();
    int64_t gone = (real_now(CLOCK_MONOTONIC) - p->origin) * p->speed;
    return k == WALL ? p->wall + atomic_load(&p->jump) + gone : p->origin + gone;
}

/* A real duration for a world duration, rounded up so that nobody wakes before the time. */
static int64_t shorter(int64_t world_ns) {
    int64_t s = world()->speed;
    return world_ns <= 0 ? 0 : world_ns / s + (world_ns % s != 0);
}

/* Real time left until an absolute world time. */
static int64_t left(enum kind k, const struct timespec *t) { return shorter(ns(t) - world_now(k)); }

/* The same instant on a real clock, for the calls that want an absolute time. */
static struct timespec real_deadline(clockid_t real_clock, enum kind k, const struct timespec *t) {
    return ts(real_now(real_clock) + left(k, t));
}

/* ---- Reading clocks ---- */

API int clock_gettime(clockid_t c, struct timespec *t) {
    if (off() || kind_of(c) == OTHER) return real_gettime(c, t);
    *t = ts(world_now(kind_of(c)));
    return 0;
}

API int gettimeofday(struct timeval *restrict v, void *restrict zone) {
    (void)zone;
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    *v = (struct timeval){.tv_sec = t.tv_sec, .tv_usec = t.tv_nsec / 1000};
    return 0;
}

API time_t time(time_t *out) {
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    if (out) *out = t.tv_sec;
    return t.tv_sec;
}

API int timespec_get(struct timespec *t, int base) {
    if (base != TIME_UTC) return 0;
    clock_gettime(CLOCK_REALTIME, t);
    return base;
}

/* ---- Sleeping ---- */

API int clock_nanosleep(clockid_t c, int flags, const struct timespec *t, struct timespec *rest) {
    REAL(clock_nanosleep, "GLIBC_2.17");
    enum kind k = kind_of(c);
    if (off() || k == OTHER || !t || t->tv_nsec < 0 || t->tv_nsec >= SEC) return real(c, flags, t, rest);
    struct timespec x = ts(flags & TIMER_ABSTIME ? left(k, t) : shorter(ns(t))), r = {0};
    int e = real(CLOCK_MONOTONIC, 0, &x, &r);
    if (e == EINTR && rest && !(flags & TIMER_ABSTIME)) *rest = ts(ns(&r) * world()->speed);
    return e;
}

API int nanosleep(const struct timespec *t, struct timespec *rest) {
    int e = clock_nanosleep(CLOCK_MONOTONIC, 0, t, rest);
    if (e) errno = e;
    return e ? -1 : 0;
}

API int usleep(useconds_t us) {
    struct timespec t = ts((int64_t)us * 1000);
    return nanosleep(&t, NULL);
}

API unsigned sleep(unsigned s) {
    struct timespec t = {.tv_sec = s}, rest = {0};
    return nanosleep(&t, &rest) ? (unsigned)rest.tv_sec + (rest.tv_nsec > 0) : 0;
}

API int thrd_sleep(const struct timespec *t, struct timespec *rest) {
    int e = clock_nanosleep(CLOCK_MONOTONIC, 0, t, rest);
    return e == 0 ? 0 : e == EINTR ? -1 : -2;
}

/* ---- Waiting for files ---- */

API int ppoll(struct pollfd *f, nfds_t n, const struct timespec *t, const sigset_t *mask) {
    REAL(ppoll, NULL);
    if (off() || !t) return real(f, n, t, mask);
    struct timespec x = ts(shorter(ns(t)));
    return real(f, n, &x, mask);
}

API int poll(struct pollfd *f, nfds_t n, int ms) {
    struct timespec t = ts((int64_t)ms * 1000000);
    return ppoll(f, n, ms < 0 ? NULL : &t, NULL);
}

/* The names used by programs compiled with _FORTIFY_SOURCE. */
API int __poll_chk(struct pollfd *f, nfds_t n, int ms, size_t size) {
    if (size / sizeof *f < n) abort();
    return poll(f, n, ms);
}
API int __ppoll_chk(struct pollfd *f, nfds_t n, const struct timespec *t, const sigset_t *mask, size_t size) {
    if (size / sizeof *f < n) abort();
    return ppoll(f, n, t, mask);
}

API int pselect(int n, fd_set *restrict r, fd_set *restrict w, fd_set *restrict e, const struct timespec *restrict t,
                const sigset_t *restrict mask) {
    REAL(pselect, NULL);
    if (off() || !t) return real(n, r, w, e, t, mask);
    struct timespec x = ts(shorter(ns(t)));
    return real(n, r, w, e, &x, mask);
}

API int select(int n, fd_set *restrict r, fd_set *restrict w, fd_set *restrict e, struct timeval *restrict t) {
    REAL(select, NULL);
    if (off() || !t) return real(n, r, w, e, t);
    int64_t us = shorter((int64_t)t->tv_sec * 1000000 + t->tv_usec);
    struct timeval x = {.tv_sec = us / 1000000, .tv_usec = us % 1000000};
    int result = real(n, r, w, e, &x);
    /* Linux writes the time that was left. */
    us = ((int64_t)x.tv_sec * 1000000 + x.tv_usec) * world()->speed;
    *t = (struct timeval){.tv_sec = us / 1000000, .tv_usec = us % 1000000};
    return result;
}

static int epoll_ns(int fd, struct epoll_event *ev, int max, int64_t real_ns, const sigset_t *mask) {
    typedef int pwait2(int, struct epoll_event *, int, const struct timespec *, const sigset_t *);
    static pwait2 *precise;
    static _Atomic int looked;
    if (!looked) {
        precise = (pwait2 *)next("epoll_pwait2", NULL);
        looked = 1;
    }
    if (precise) {
        struct timespec x = ts(real_ns);
        int result = precise(fd, ev, max, &x, mask);
        if (result >= 0 || errno != ENOSYS) return result;
        precise = NULL;
    }
    static int (*coarse)(int, struct epoll_event *, int, int, const sigset_t *);
    if (!coarse) coarse = (int (*)(int, struct epoll_event *, int, int, const sigset_t *))next("epoll_pwait", NULL);
    return coarse(fd, ev, max, (int)((real_ns + 999999) / 1000000), mask);
}

API int epoll_pwait(int fd, struct epoll_event *ev, int max, int ms, const sigset_t *mask) {
    REAL(epoll_pwait, NULL);
    if (off() || ms <= 0) return real(fd, ev, max, ms, mask);
    return epoll_ns(fd, ev, max, shorter((int64_t)ms * 1000000), mask);
}

API int epoll_wait(int fd, struct epoll_event *ev, int max, int ms) { return epoll_pwait(fd, ev, max, ms, NULL); }

API int epoll_pwait2(int fd, struct epoll_event *ev, int max, const struct timespec *t, const sigset_t *mask) {
    if (!t) return epoll_pwait(fd, ev, max, -1, mask);
    return epoll_ns(fd, ev, max, shorter(ns(t)), mask);
}

/* ---- Waiting for other threads ---- */

API int pthread_cond_clockwait(pthread_cond_t *c, pthread_mutex_t *m, clockid_t clock, const struct timespec *t) {
    REAL(pthread_cond_clockwait, NULL);
    if (off() || kind_of(clock) == OTHER) return real(c, m, clock, t);
    struct timespec x = real_deadline(CLOCK_MONOTONIC, kind_of(clock), t);
    return real(c, m, CLOCK_MONOTONIC, &x);
}

API int pthread_cond_timedwait(pthread_cond_t *restrict c, pthread_mutex_t *restrict m,
                               const struct timespec *restrict t) {
    REAL(pthread_cond_timedwait, "GLIBC_2.3.2");
    if (off()) return real(c, m, t);
#ifdef __GLIBC__
    /* The clock chosen by pthread_condattr_setclock is bit 1 of this field (glibc 2.25 and later, nptl/pthread_cond_init.c).
     * There is no function to read it back. tests/clock_calls.c fails if this changes. */
    clockid_t clock = c->__data.__wrefs & 2 ? CLOCK_MONOTONIC : CLOCK_REALTIME;
#else
    clockid_t clock = CLOCK_REALTIME;
#endif
    struct timespec x = real_deadline(clock, kind_of(clock), t);
    return real(c, m, &x);
}

API int cnd_timedwait(cnd_t *restrict c, mtx_t *restrict m, const struct timespec *restrict t) {
    REAL(cnd_timedwait, NULL);
    if (off()) return real(c, m, t);
    struct timespec x = real_deadline(CLOCK_REALTIME, WALL, t);
    return real(c, m, &x);
}

API int pthread_mutex_timedlock(pthread_mutex_t *restrict m, const struct timespec *restrict t) {
    REAL(pthread_mutex_timedlock, NULL);
    if (off()) return real(m, t);
    struct timespec x = real_deadline(CLOCK_REALTIME, WALL, t);
    return real(m, &x);
}

API int sem_timedwait(sem_t *restrict s, const struct timespec *restrict t) {
    REAL(sem_timedwait, NULL);
    if (off()) return real(s, t);
    struct timespec x = real_deadline(CLOCK_REALTIME, WALL, t);
    return real(s, &x);
}

API int sem_clockwait(sem_t *restrict s, clockid_t clock, const struct timespec *restrict t) {
    REAL(sem_clockwait, NULL);
    if (off() || kind_of(clock) == OTHER) return real(s, clock, t);
    struct timespec x = real_deadline(CLOCK_MONOTONIC, kind_of(clock), t);
    return real(s, CLOCK_MONOTONIC, &x);
}

API int sigtimedwait(const sigset_t *restrict set, siginfo_t *restrict info, const struct timespec *restrict t) {
    REAL(sigtimedwait, NULL);
    if (off() || !t) return real(set, info, t);
    struct timespec x = ts(shorter(ns(t)));
    return real(set, info, &x);
}

/* ---- Timers of the kernel ---- */

/* The real timer always counts on CLOCK_MONOTONIC. Remember which world clock the program asked for. */
#define MAX_FD 4096
static _Atomic unsigned char timer_wall[MAX_FD];

API int timerfd_create(clockid_t c, int flags) {
    REAL(timerfd_create, NULL);
    if (off() || kind_of(c) == OTHER) return real(c, flags);
    int fd = real(CLOCK_MONOTONIC, flags);
    if (fd >= 0 && fd < MAX_FD) timer_wall[fd] = kind_of(c) == WALL;
    return fd;
}

static int64_t at_least_1(int64_t n) { return n > 0 ? n : 1; } /* 0 would disarm the timer */

static struct itimerspec faster(const struct itimerspec *n, int absolute, enum kind k) {
    struct itimerspec x = {0};
    if (ns(&n->it_value)) x.it_value = ts(at_least_1(absolute ? left(k, &n->it_value) : shorter(ns(&n->it_value))));
    if (ns(&n->it_interval)) x.it_interval = ts(at_least_1(shorter(ns(&n->it_interval))));
    return x;
}

static void slower(struct itimerspec *t) {
    t->it_value = ts(ns(&t->it_value) * world()->speed);
    t->it_interval = ts(ns(&t->it_interval) * world()->speed);
}

API int timerfd_settime(int fd, int flags, const struct itimerspec *n, struct itimerspec *old) {
    REAL(timerfd_settime, NULL);
    if (off() || !n) return real(fd, flags, n, old);
    enum kind k = fd >= 0 && fd < MAX_FD && timer_wall[fd] ? WALL : ELAPSED;
    struct itimerspec x = faster(n, flags & TFD_TIMER_ABSTIME, k);
    int result = real(fd, 0, &x, old);
    if (!result && old) slower(old);
    return result;
}

API int timerfd_gettime(int fd, struct itimerspec *t) {
    REAL(timerfd_gettime, NULL);
    int result = real(fd, t);
    if (!result && !off()) slower(t);
    return result;
}

/* An absolute time on a POSIX timer is taken as elapsed time: the clock of the timer is not known here. */
API int timer_settime(timer_t id, int flags, const struct itimerspec *restrict n, struct itimerspec *restrict old) {
    REAL(timer_settime, "GLIBC_2.3.3");
    if (off() || !n) return real(id, flags, n, old);
    struct itimerspec x = faster(n, flags & TIMER_ABSTIME, ELAPSED);
    int result = real(id, 0, &x, old);
    if (!result && old) slower(old);
    return result;
}

API int setitimer(__itimer_which_t which, const struct itimerval *restrict n, struct itimerval *restrict old) {
    REAL(setitimer, NULL);
    if (off() || which != ITIMER_REAL || !n) return real(which, n, old);
    int64_t v = shorter((int64_t)n->it_value.tv_sec * 1000000 + n->it_value.tv_usec);
    int64_t i = shorter((int64_t)n->it_interval.tv_sec * 1000000 + n->it_interval.tv_usec);
    struct itimerval x = {.it_value = {v / 1000000, v % 1000000}, .it_interval = {i / 1000000, i % 1000000}};
    return real(which, &x, old);
}

API unsigned alarm(unsigned s) {
    struct itimerval n = {.it_value = {.tv_sec = s}}, old = {0};
    setitimer(ITIMER_REAL, &n, &old);
    return (unsigned)(old.it_value.tv_sec * world()->speed);
}

API int setsockopt(int fd, int level, int name, const void *value, socklen_t size) {
    REAL(setsockopt, NULL);
    if (off() || level != SOL_SOCKET || (name != SO_RCVTIMEO && name != SO_SNDTIMEO) || size < sizeof(struct timeval))
        return real(fd, level, name, value, size);
    const struct timeval *t = value;
    int64_t us = shorter((int64_t)t->tv_sec * 1000000 + t->tv_usec);
    struct timeval x = {.tv_sec = us / 1000000, .tv_usec = us % 1000000};
    return real(fd, level, name, &x, sizeof x);
}

/* ---- System calls through syscall(): GLib, the Rust and C++ libraries wait on futexes this way ---- */

API long syscall(long number, ...) {
    va_list l;
    va_start(l, number);
    long a = va_arg(l, long), b = va_arg(l, long), c = va_arg(l, long), d = va_arg(l, long), e = va_arg(l, long),
         f = va_arg(l, long);
    va_end(l);
    struct timespec x; /* used by the call at the end */
    if (!off()) {
        const struct timespec *t = (const struct timespec *)d;
        int op = (int)b & FUTEX_CMD_MASK;
        switch (number) {
        case SYS_futex:
            if (t && op == FUTEX_WAIT) {
                x = ts(shorter(ns(t)));
                d = (long)&x;
            } else if (t && op == FUTEX_WAIT_BITSET) {
                x = real_deadline(CLOCK_MONOTONIC, b & FUTEX_CLOCK_REALTIME ? WALL : ELAPSED, t);
                b &= ~(long)FUTEX_CLOCK_REALTIME;
                d = (long)&x;
            } else if (t && op == FUTEX_LOCK_PI) {
                x = real_deadline(CLOCK_REALTIME, WALL, t);
                d = (long)&x;
            }
            break;
        case SYS_clock_gettime: return clock_gettime((clockid_t)a, (struct timespec *)b);
#ifdef SYS_gettimeofday
        case SYS_gettimeofday: return gettimeofday((struct timeval *)a, NULL);
#endif
        case SYS_nanosleep: return nanosleep((const struct timespec *)a, (struct timespec *)b);
        }
    }
    return real_syscall(number, a, b, c, d, e, f);
}
