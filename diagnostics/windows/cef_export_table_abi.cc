// Windows x64 CEF 15800 declarations-only audit. All CEF names occur in
// unevaluated expressions; this translation unit has no objects or functions.
// It is not a loader, import library client, bootstrap or callable entry.
#if !defined(_WIN64) || !defined(_MSC_VER) || !defined(_M_X64) || \
    defined(_M_ARM64) || defined(_M_ARM64EC)
#error "Use the native x64 Windows MSVC ABI, not x86, ARM64 or ARM64EC."
#endif

#if !defined(CEF_API_VERSION) || CEF_API_VERSION != 15800
#error "Compile with /DCEF_API_VERSION=15800 against the pinned Windows SDK."
#endif

#if defined(__cplusplus) || !defined(__STDC_VERSION__) || \
    __STDC_VERSION__ < 201112L
#error "Use MSVC /TC /std:c11 for this C declarations witness."
#endif

// Keep genuine Win32 base declarations without including the optional COM,
// RPC and Shell headers. C mode selects CEF's genuine C interface instead
// of the C++ CefString wrappers and their standard-library link directives.
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif

#include <stddef.h>

#include "include/cef_api_hash.h"
#include "include/cef_version.h"
#include "include/capi/cef_app_capi.h"
#include "include/capi/cef_browser_capi.h"
#include "include/capi/cef_browser_process_handler_capi.h"
#include "include/capi/cef_client_capi.h"
#include "include/capi/cef_life_span_handler_capi.h"
#include "include/capi/cef_task_capi.h"
#include "include/capi/views/cef_browser_view_capi.h"
#include "include/capi/views/cef_browser_view_delegate_capi.h"
#include "include/capi/views/cef_button_delegate_capi.h"
#include "include/capi/views/cef_label_button_capi.h"
#include "include/capi/views/cef_panel_capi.h"
#include "include/capi/views/cef_window_capi.h"
#include "include/capi/views/cef_window_delegate_capi.h"
#include "include/internal/cef_string_types.h"

// The controlling expression of _Generic is unevaluated. These checks use
// the selected SDK declarations, not a cast or conversion of CEF code.
#define CHECK_TYPE(expr, type, description) \
  _Static_assert(_Generic((expr), type: 1, default: 0), description)
#define CHECK_LAYOUT(expr, type) _Static_assert((expr), #type " layout")

_Static_assert(CEF_VERSION_MAJOR == 158 && CEF_VERSION_MINOR == 0 &&
                   CEF_VERSION_PATCH == 6,
               "exact CEF version");
_Static_assert(CEF_API_VERSION_LAST == 15800 && CEF_API_VERSION == 15800,
               "exact stable CEF API");
_Static_assert(sizeof(void*) == 8 && sizeof(size_t) == 8 &&
                   sizeof(HINSTANCE) == 8 && sizeof(int) == 4,
               "native Windows x64 data model");

typedef cef_main_args_t Args;
typedef cef_settings_t Settings;
typedef cef_browser_settings_t BrowserSettings;
typedef cef_base_ref_counted_t RefCounted;
typedef cef_string_utf16_t Utf16;
typedef char16_t Utf16Unit;

#if defined(SYMUL_ABI_PROBE_ABSENT_AX_SETTING) && \
    defined(SYMUL_ABI_PROBE_ABSENT_AX_METHOD)
#error "Build the two expected-failure probes separately."
#endif
// Each separately compiled negative probe must fail specifically because
// its named member is absent in these same stable C headers.
#if defined(SYMUL_ABI_PROBE_ABSENT_AX_SETTING)
_Static_assert(sizeof(((BrowserSettings*)0)->ax_viewport_collapse) > 0,
               "negative probe: AX settings member");
#endif
#if defined(SYMUL_ABI_PROBE_ABSENT_AX_METHOD)
_Static_assert(sizeof(((cef_browser_host_t*)0)->set_ax_viewport_collapse) > 0,
               "negative probe: AX host method");
#endif

CHECK_TYPE((cef_string_t*)0, Utf16*, "CEF default string is UTF-16");
CHECK_TYPE(((Utf16*)0)->str, Utf16Unit*, "CEF string element type");
_Static_assert(sizeof(Utf16Unit) == 2, "CEF UTF-16 code-unit width");
CHECK_TYPE(((Args*)0)->instance, HINSTANCE, "CEF MainArgs instance type");
CHECK_LAYOUT(sizeof(Args) == 8 && _Alignof(Args) == 8 &&
                 offsetof(Args, instance) == 0,
             Args);
CHECK_LAYOUT(sizeof(Settings) == 496 && _Alignof(Settings) == 8 &&
                 offsetof(Settings, size) == 0 &&
                 offsetof(Settings, no_sandbox) == 8 &&
                 offsetof(Settings, multi_threaded_message_loop) == 88 &&
                 offsetof(Settings, command_line_args_disabled) == 100 &&
                 offsetof(Settings, root_cache_path) == 128 &&
                 offsetof(Settings, resources_dir_path) == 288 &&
                 offsetof(Settings, locales_dir_path) == 312,
             Settings);
CHECK_LAYOUT(_Alignof(BrowserSettings) == 8 &&
                 offsetof(BrowserSettings, size) == 0 &&
                 offsetof(BrowserSettings, chrome_zoom_bubble) == 256,
             BrowserSettings);
CHECK_LAYOUT(sizeof(Utf16) == 24 && _Alignof(Utf16) == 8 &&
                 offsetof(Utf16, str) == 0 && offsetof(Utf16, length) == 8 &&
                 offsetof(Utf16, dtor) == 16,
             Utf16);
CHECK_LAYOUT(sizeof(RefCounted) == 40 && _Alignof(RefCounted) == 8 &&
                 offsetof(RefCounted, size) == 0 &&
                 offsetof(RefCounted, add_ref) == 8 &&
                 offsetof(RefCounted, release) == 16,
             RefCounted);

#define CHECK_EXPORT(symbol, result, ...) \
  CHECK_TYPE(&(symbol), result(__cdecl*)(__VA_ARGS__), #symbol)

// __cdecl and CEF_CALLBACK have the same Microsoft x64 calling convention.
// Asserting the declaration shape here does not mean the named export may be
// imported or called by the future adapter without an admitted runtime.
CHECK_EXPORT(cef_api_hash, const char*, int, int);
// Unlike generated C API entries, cef_api_hash.h declares this with an
// empty C parameter list. Match that declaration; this object never calls it.
CHECK_TYPE(&cef_api_version, int(__cdecl*)(), "cef_api_version");
CHECK_EXPORT(cef_execute_process, int, const Args*, cef_app_t*, void*);
CHECK_EXPORT(cef_initialize, int, const Args*, const Settings*, cef_app_t*,
             void*);
CHECK_EXPORT(cef_get_exit_code, int, void);
CHECK_EXPORT(cef_run_message_loop, void, void);
CHECK_EXPORT(cef_quit_message_loop, void, void);
CHECK_EXPORT(cef_shutdown, void, void);
CHECK_EXPORT(cef_currently_on, int, cef_thread_id_t);
CHECK_EXPORT(cef_post_task, int, cef_thread_id_t, cef_task_t*);
CHECK_EXPORT(cef_panel_create, cef_panel_t*, struct _cef_panel_delegate_t*);
CHECK_EXPORT(cef_label_button_create, cef_label_button_t*,
             struct _cef_button_delegate_t*, const cef_string_t*);
CHECK_EXPORT(cef_browser_view_create, cef_browser_view_t*, struct _cef_client_t*,
             const cef_string_t*, const BrowserSettings*,
             struct _cef_dictionary_value_t*, struct _cef_request_context_t*,
             struct _cef_browser_view_delegate_t*);
CHECK_EXPORT(cef_window_create_top_level, cef_window_t*, cef_window_delegate_t*);
CHECK_EXPORT(cef_string_utf8_to_utf16, int, const char*, size_t, Utf16*);
CHECK_EXPORT(cef_string_utf16_set, int, const Utf16Unit*, size_t, Utf16*, int);
CHECK_EXPORT(cef_string_utf16_clear, void, Utf16*);
#undef CHECK_EXPORT

#define CHECK_CALLBACK(owner, member, result, ...)                        \
  CHECK_TYPE(((owner*)0)->member, result(CEF_CALLBACK*)(owner*, __VA_ARGS__), \
             #owner "::" #member)
#define CHECK_SELF_CALLBACK(owner, member, result)                \
  CHECK_TYPE(((owner*)0)->member, result(CEF_CALLBACK*)(owner*), \
             #owner "::" #member)

typedef cef_app_t App;
typedef cef_browser_process_handler_t BrowserProcess;
typedef cef_window_delegate_t WindowDelegate;
typedef cef_browser_view_delegate_t TabViewDelegate;
typedef cef_button_delegate_t ChooseTabDelegate;
typedef cef_client_t TabClient;
typedef cef_life_span_handler_t LifeSpan;
typedef cef_task_t CloseTask;
typedef cef_browser_host_t BrowserHost;

// The eight client-allocated callback objects are different from DLL-owned
// BrowserHost. CEF requires their exact declared size, not a chosen prefix.
// These are stable-header cross-checks, not proof the existing Rust crate
// was generated in stable mode.
CHECK_LAYOUT(sizeof(App) == 80 && offsetof(App, base) == 0 &&
                 offsetof(App, get_browser_process_handler) == 64,
             App);
CHECK_LAYOUT(sizeof(BrowserProcess) == 96 &&
                 offsetof(BrowserProcess, base) == 0 &&
                 offsetof(BrowserProcess, on_context_initialized) == 48,
             BrowserProcess);
CHECK_LAYOUT(sizeof(TabViewDelegate) == 208 &&
                 offsetof(TabViewDelegate, base) == 0 &&
                 offsetof(TabViewDelegate, get_browser_runtime_style) == 184,
             TabViewDelegate);
CHECK_LAYOUT(sizeof(ChooseTabDelegate) == 144 &&
                 offsetof(ChooseTabDelegate, base) == 0 &&
                 offsetof(ChooseTabDelegate, on_button_pressed) == 128,
             ChooseTabDelegate);
CHECK_LAYOUT(sizeof(TabClient) == 200 && offsetof(TabClient, base) == 0 &&
                 offsetof(TabClient, get_life_span_handler) == 144 &&
                 offsetof(TabClient, get_input_handler) == 192,
             TabClient);
CHECK_LAYOUT(sizeof(CloseTask) == 48 && offsetof(CloseTask, base) == 0 &&
                 offsetof(CloseTask, execute) == 40,
             CloseTask);
CHECK_SELF_CALLBACK(App, get_browser_process_handler, BrowserProcess*);
CHECK_SELF_CALLBACK(BrowserProcess, on_context_initialized, void);
CHECK_SELF_CALLBACK(TabClient, get_life_span_handler, LifeSpan*);
CHECK_SELF_CALLBACK(CloseTask, execute, void);
CHECK_LAYOUT(sizeof(WindowDelegate) == 320 &&
                 offsetof(WindowDelegate, base) == 0 &&
                 offsetof(WindowDelegate, on_window_created) == 128 &&
                 offsetof(WindowDelegate, on_window_closing) == 136 &&
                 offsetof(WindowDelegate, on_window_destroyed) == 144 &&
                 offsetof(WindowDelegate, can_close) == 264,
             WindowDelegate);
CHECK_LAYOUT(sizeof(LifeSpan) == 88 && offsetof(LifeSpan, base) == 0 &&
                 offsetof(LifeSpan, on_after_created) == 64 &&
                 offsetof(LifeSpan, do_close) == 72 &&
                 offsetof(LifeSpan, on_before_close) == 80,
             LifeSpan);
// Only the used prefix is shared with cef-rs's experimental binding;
// do not assume its experimental tail is present at public API 15800.
CHECK_LAYOUT(offsetof(BrowserHost, try_close_browser) == 56 &&
                 offsetof(BrowserHost, is_ready_to_be_closed) == 64,
             BrowserHost);

CHECK_SELF_CALLBACK(TabViewDelegate, get_browser_runtime_style,
                    cef_runtime_style_t);
CHECK_CALLBACK(ChooseTabDelegate, on_button_pressed, void, struct _cef_button_t*);
CHECK_CALLBACK(WindowDelegate, on_window_created, void, cef_window_t*);
CHECK_CALLBACK(WindowDelegate, on_window_closing, void, cef_window_t*);
CHECK_CALLBACK(WindowDelegate, on_window_destroyed, void, cef_window_t*);
CHECK_CALLBACK(WindowDelegate, can_close, int, cef_window_t*);
CHECK_CALLBACK(LifeSpan, on_after_created, void, cef_browser_t*);
CHECK_CALLBACK(LifeSpan, do_close, int, cef_browser_t*);
CHECK_CALLBACK(LifeSpan, on_before_close, void, cef_browser_t*);
CHECK_SELF_CALLBACK(BrowserHost, try_close_browser, int);
CHECK_SELF_CALLBACK(BrowserHost, is_ready_to_be_closed, int);
#undef CHECK_SELF_CALLBACK
#undef CHECK_CALLBACK
#undef CHECK_LAYOUT
#undef CHECK_TYPE
