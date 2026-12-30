// The signal handler of COMPILER_SPEC, The crash funnel: a thread a fatal signal stops hands the signal's number, and
// the bytes of memory it was refused last, to the thread waiting in `nya_signal_wait`, which writes the report in
// ordinary code, and never runs on. The handler calls only what POSIX lists as async-signal-safe and runs on the
// alternate stack Rust's runtime gives every thread, so an overflowed stack is reported too.

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <signal.h>
#include <stddef.h>
#include <unistd.h>

// What LLVM or lld ends a process with: a bad access, a trap instruction, and the `abort` of a fatal error.
static const int FATAL[] = {SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT, SIGTRAP};
enum { FATAL_COUNT = sizeof(FATAL) / sizeof(FATAL[0]) };
// How long the report may take before SIGALRM ends the process, should it wait for what the stopped thread holds.
enum { REPORT_SECONDS_MAX = 30 };
// `cli::EXIT_INTERNAL`.
enum { EXIT_CODE_INTERNAL = 4 };
static const char REPORT_LATE[] = "nya: internal error: a signal stopped the compiler, and its crash report hangs\n";

static struct sigaction previous[FATAL_COUNT];
static struct sigaction previous_alarm;
static int channel[2] = {-1, -1};
// Called on the stopped thread, and touches thread-local words alone.
static size_t (*refused_bytes_take)(void);

struct Stop {
    size_t refused_bytes;
    int number;
};
// So that no write is split between two threads that stop at once.
_Static_assert(sizeof(struct Stop) <= _POSIX_PIPE_BUF, "a stop is written whole");

static void signal_hand_over(int number) {
    struct Stop stop = {.refused_bytes = refused_bytes_take(), .number = number};
    alarm(REPORT_SECONDS_MAX);
    if (write(channel[1], &stop, sizeof(stop)) != sizeof(stop)) {
        signal(number, SIG_DFL);
        raise(number);
        return;
    }
    for (;;) {
        pause();
    }
}

static void report_give_up(int number) {
    (void)number;
    (void)!write(STDERR_FILENO, REPORT_LATE, sizeof(REPORT_LATE) - 1);
    _exit(EXIT_CODE_INTERNAL);
}

// Puts back the handlers of before; the channel stays open for the waiting thread.
void nya_signals_release(void) {
    for (size_t index = 0; index < FATAL_COUNT; index++) {
        sigaction(FATAL[index], &previous[index], NULL);
    }
    sigaction(SIGALRM, &previous_alarm, NULL);
}

// Installs the handler, which asks `take` for the bytes, returning 0 or the errno of what failed.
int nya_signals_watch(size_t (*take)(void)) {
    refused_bytes_take = take;
    if (channel[0] < 0 && pipe(channel) != 0) {
        return errno;
    }
    for (size_t end = 0; end < 2; end++) {
        if (fcntl(channel[end], F_SETFD, FD_CLOEXEC) != 0) {
            return errno;
        }
    }
    struct sigaction late = {0};
    late.sa_handler = report_give_up;
    late.sa_flags = SA_ONSTACK;
    if (sigaction(SIGALRM, &late, &previous_alarm) != 0) {
        return errno;
    }
    struct sigaction action = {0};
    action.sa_handler = signal_hand_over;
    action.sa_flags = SA_ONSTACK;
    sigemptyset(&action.sa_mask);
    for (size_t index = 0; index < FATAL_COUNT; index++) {
        if (sigaction(FATAL[index], &action, &previous[index]) != 0) {
            int error = errno;
            while (index-- > 0) {
                sigaction(FATAL[index], &previous[index], NULL);
            }
            return error;
        }
    }
    return 0;
}

// Waits for a stopped thread and returns its signal's number, 0 when the channel fails, and the bytes it was refused in
// `refused_bytes`. The calling thread blocks the signals for itself, so a fault while it reports ends the process at
// once.
int nya_signal_wait(size_t *refused_bytes) {
    sigset_t blocked;
    sigemptyset(&blocked);
    for (size_t index = 0; index < FATAL_COUNT; index++) {
        sigaddset(&blocked, FATAL[index]);
    }
    pthread_sigmask(SIG_BLOCK, &blocked, NULL);
    struct Stop stop = {0};
    ssize_t count;
    do {
        count = read(channel[0], &stop, sizeof(stop));
    } while (count < 0 && errno == EINTR);
    *refused_bytes = stop.refused_bytes;
    return count == sizeof(stop) ? stop.number : 0;
}

// The name of a signal the handler takes, NULL for any other.
const char *nya_signal_name(int number) {
    switch (number) {
    case SIGSEGV:
        return "SIGSEGV";
    case SIGBUS:
        return "SIGBUS";
    case SIGILL:
        return "SIGILL";
    case SIGFPE:
        return "SIGFPE";
    case SIGABRT:
        return "SIGABRT";
    case SIGTRAP:
        return "SIGTRAP";
    default:
        return NULL;
    }
}

// Ends the process with no exit handler run: a stopped thread may be inside what one would tear down.
_Noreturn void nya_process_exit(int code) {
    _exit(code);
}
