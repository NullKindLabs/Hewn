#ifndef HEWN_FFI_H
#define HEWN_FFI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct HewnHandle HewnHandle;

typedef void (*HewnEventCallback)(void *ctx, const char *event_json);

/// Returns a newly allocated UTF-8 string with the Afterquill version. Free with hewn_free_string.
char *hewn_version(void);

/// Initialize a Afterquill runtime handle.
/// If data_dir is NULL or empty, uses the platform default (~/Library/Application Support/dev.nullkind.hewn).
/// worker_dir should point to the packaged Contents/Resources/worker directory.
HewnHandle *hewn_init(const char *data_dir, const char *worker_dir);

/// Destroy a handle and cancel any in-flight download/worker operations.
void hewn_destroy(HewnHandle *handle);

/// Register a callback receiving JSON event strings (e.g., download progress).
/// Pass NULL callback to clear.
void hewn_set_event_callback(HewnHandle *handle, void *ctx, HewnEventCallback cb);

/// Invoke a JSON command synchronously. Returns a newly allocated JSON string:
///   {"ok": true, "data": ...}  or  {"ok": false, "error": "..."}
/// Free the returned pointer with hewn_free_string.
char *hewn_call(HewnHandle *handle, const char *method, const char *args_json);

/// Signal cooperative cancellation for the active model download.
void hewn_cancel_download(HewnHandle *handle);

/// Signal cooperative cancellation for the active inference worker.
void hewn_cancel_worker(HewnHandle *handle);

/// Free a UTF-8 string returned by any hewn_* function.
void hewn_free_string(char *ptr);

#ifdef __cplusplus
}
#endif

#endif /* HEWN_FFI_H */
