// Thin os_log shim: the os_log macros build their argument buffers at compile time, so they
// cannot be called from Rust directly. One function per privacy mode keeps the format string
// a literal (required by os_log).
#include <os/log.h>
#include <stdint.h>

os_log_t ember_os_log_create(const char *subsystem, const char *category) {
    return os_log_create(subsystem, category);
}

void ember_os_log_public(os_log_t log, uint8_t type, const char *msg) {
    os_log_with_type(log, (os_log_type_t)type, "%{public}s", msg);
}

void ember_os_log_private(os_log_t log, uint8_t type, const char *msg) {
    os_log_with_type(log, (os_log_type_t)type, "%{private}s", msg);
}
