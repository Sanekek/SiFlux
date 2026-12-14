// Private launcher on disconnected qualification hosts. Rust holds the
// write end of stdin until cancellation or exit, including abrupt death.
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wchar.h>

int wmain(int argc, wchar_t **argv) {
    if (argc < 2) return 125;
    HANDLE job = CreateJobObjectW(NULL, NULL);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {0};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // Join before starting the tool so descendants cannot race assignment.
    // The last handle closes at process exit, even after forced termination.
    if (!job || !SetInformationJobObject(job, JobObjectExtendedLimitInformation,
        &limits, sizeof limits) || !AssignProcessToJobObject(job, GetCurrentProcess()))
        return 125;
    HANDLE pipe = GetStdHandle(STD_INPUT_HANDLE);
    if (!SetHandleInformation(pipe, HANDLE_FLAG_INHERIT, 0)) return 125;
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    STARTUPINFOW si = {0};
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                               &sa, OPEN_EXISTING, 0, NULL);
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    // Preserve Rust's quoting of the child arguments. Strip only argv[0].
    wchar_t *line = GetCommandLineW();
    if (*line == L'"') {
        line = wcschr(line + 1, L'"');
        if (!line) return 125;
        line++;
    } else {
        line += wcscspn(line, L" \t");
    }
    line += wcsspn(line, L" \t");
    PROCESS_INFORMATION pi;
    if (si.hStdInput == INVALID_HANDLE_VALUE ||
        !CreateProcessW(argv[1], line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi))
        return 125;
    CloseHandle(pi.hThread);
    for (;;) {
        DWORD wait = WaitForSingleObject(pi.hProcess, 10);
        if (wait == WAIT_OBJECT_0) {
            DWORD code;
            return GetExitCodeProcess(pi.hProcess, &code) && !code ? 0 : 1;
        }
        if (wait != WAIT_TIMEOUT || !PeekNamedPipe(pipe, NULL, 0, NULL, NULL, NULL))
            return 125;
    }
}
#else
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc < 2) return 125;
    pid_t child = fork();
    if (child < 0) return 125;
    if (!child) {
        if (setpgid(0, 0) || dup2(open("/dev/null", O_RDONLY), 0) < 0) _exit(125);
        execv(argv[1], argv + 1);
        _exit(125);
    }
    setpgid(child, child); // Child also sets its group before exec.
    struct pollfd pipe = {STDIN_FILENO, POLLIN, 0};
    siginfo_t info = {0};
    while (!waitid(P_PID, child, &info, WEXITED | WNOHANG | WNOWAIT) && !info.si_pid) {
        if (poll(&pipe, 1, 10) != 0) break;
    }
    // The leader remains unreaped until after the group kill.
    kill(-child, SIGKILL);
    kill(child, SIGKILL);
    int status;
    return waitpid(child, &status, 0) == child && WIFEXITED(status) &&
           WEXITSTATUS(status) == 0 ? 0 : 1;
}
#endif
